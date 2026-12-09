//! Nested router: path patterns with params, history, reactive current route, layouts with
//! outlets, redirects, guards, not-found and lazy construction (only the matched chain of
//! routes has a tree; leaving a route drops its nodes and its reactive scope).
//!
//! The TypeScript router (`packages/app/src/router/router.tsx`) keeps a flat route list where
//! every route names its layout components. Here routes nest instead: a [`Route`] may carry a
//! layout and child routes, and the layout receives an *outlet* element where the matched
//! child appears. Switching between siblings rebuilds only the outlet, so the layout (a sidebar,
//! say) and its state survive, which is what the TypeScript router gets from its "shared layout
//! depth" bookkeeping.
//!
//! Path syntax (same as the TypeScript matcher): static segments, `:name` (also `[name]`) for
//! one segment, and `*name` (also `[...name]`) for the rest; static beats dynamic beats
//! catch-all among siblings. A query string is ignored, like the TypeScript `normalizePath`.
//!
//! # Per-route loading, error and keep-alive
//!
//! * [`Route::load`] gives a route a *loader* that runs on a worker thread (see
//!   [`crate::tasks`]) each time the route is entered or its params change. While it runs the
//!   route's [`loading`](Route::loading) view is shown; when it returns `Ok(data)` the view gets
//!   the data; an `Err` shows the [`error`](Route::error) view. A result that arrives after the
//!   params changed again is discarded.
//! * [`Route::error`] is the route's error boundary (see [`crate::error`]): it also catches a
//!   view that returns an error or panics (where panics can be contained) and gets a `retry`
//!   callback that rebuilds the route, running the loader again.
//! * [`Route::keep_alive`] keeps the route's built tree, hidden, when the route is left, so its
//!   state (scroll, input text, signals created in the view) is still there when you come back.
//!   Without it a left route is disposed, as before.

use crate::reactive::{batch, create_selector, create_signal, push_focus, FocusOp, ReadSignal, Signal};
use crate::dynamic::each;
use crate::style::grow;
use crate::ui::{boxed, El};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

/// Parameters captured by a matched path (`/users/:id` against `/users/7` gives `id = "7"`).
pub type Params = HashMap<String, String>;

/// What a route guard decides.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Guard {
    /// Navigate normally.
    Allow,
    /// Navigate to this path instead (a login page, say).
    Redirect(String),
    /// Stay where we are.
    Deny,
}

/// Options of one navigation.
#[derive(Clone, Debug, Default)]
pub struct Navigation {
    /// Replace the current history entry instead of pushing a new one.
    pub replace: bool,
    /// Keep keyboard focus where it is instead of moving it into the new route.
    pub keep_focus: bool,
}

/// One history entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Normalised path (leading `/`, no trailing `/`, no query).
    pub path: String,
}

/// The reactive handle a route view receives.
#[derive(Clone)]
pub struct RouteProps {
    /// The router, for navigation from inside a view.
    pub router: Router,
}

impl RouteProps {
    /// A path parameter (empty when absent). Tracks the current route, so a view that stays
    /// mounted while only its params change (`/item/1` to `/item/2`) updates reactively.
    pub fn param(&self, name: &str) -> String {
        self.router.param(name)
    }
    /// All parameters (tracked).
    pub fn params(&self) -> Params {
        self.router.params()
    }
}

type View = Rc<dyn Fn(RouteProps) -> El>;
type Layout = Rc<dyn Fn(RouteProps, El) -> El>;
type GuardFn = Rc<dyn Fn(&Router, &Params) -> Guard>;

/// A route definition. Build with [`route`] and the chained methods.
pub struct Route {
    pattern: String,
    view: Option<View>,
    layout: Option<Layout>,
    children: Vec<Route>,
    redirect: Option<String>,
    guard: Option<GuardFn>,
    focus: bool,
    keep_alive: bool,
    loading: Option<View>,
    error: Option<ErrorView>,
    load: Option<Loader>,
}

type LoadFn<T> = Arc<dyn Fn(&Params) -> Result<T, String> + Send + Sync>;
type Ready<T> = Rc<dyn Fn(RouteProps, Rc<T>) -> El>;
type ErrorView = Rc<dyn Fn(RouteProps, &crate::error::ErrorInfo, crate::error::Retry) -> El>;
/// A loader waiting for the route's loading view, to become the route's view.
type Loader = Box<dyn FnOnce(Option<View>) -> View>;

/// A route at `path` (relative to its parent; a leading `/` is allowed and ignored). `""` is
/// the index route of its parent.
pub fn route(path: &str) -> Route {
    Route {
        pattern: path.to_owned(),
        view: None,
        layout: None,
        children: Vec::new(),
        redirect: None,
        guard: None,
        focus: true,
        keep_alive: false,
        loading: None,
        error: None,
        load: None,
    }
}

impl Route {
    /// The view shown when this route is the last one matched. Built lazily, in its own
    /// reactive scope, and dropped when the route is left.
    pub fn view(mut self, f: impl Fn(RouteProps) -> El + 'static) -> Self {
        self.view = Some(Rc::new(f));
        self
    }
    /// A layout around the matched child route: `f(props, outlet)` returns the element tree
    /// containing `outlet` where the child should appear.
    pub fn layout(mut self, f: impl Fn(RouteProps, El) -> El + 'static) -> Self {
        self.layout = Some(Rc::new(f));
        self
    }
    /// Nested routes.
    pub fn children(mut self, c: impl IntoIterator<Item = Route>) -> Self {
        self.children.extend(c);
        self
    }
    /// Navigating here lands on `to` instead (replacing, so back does not loop).
    pub fn redirect(mut self, to: &str) -> Self {
        self.redirect = Some(to.to_owned());
        self
    }
    /// Decide at navigation time whether this route may be entered.
    pub fn guard(mut self, f: impl Fn(&Router, &Params) -> Guard + 'static) -> Self {
        self.guard = Some(Rc::new(f));
        self
    }
    /// Load the route's data before showing its view. `loader` runs on a worker thread with the
    /// matched params, on entry and whenever the params change; `view` builds the route once the
    /// data is there. Use [`loading`](Self::loading) and [`error`](Self::error) for the other two
    /// states. Replaces any [`view`](Self::view).
    pub fn load<T: Send + 'static>(
        mut self,
        loader: impl Fn(&Params) -> Result<T, String> + Send + Sync + 'static,
        view: impl Fn(RouteProps, Rc<T>) -> El + 'static,
    ) -> Self {
        let loader = Arc::new(loader);
        let view = Rc::new(view);
        self.view = None;
        self.load = Some(Box::new(move |loading| loaded_view(loader, view, loading)));
        self
    }
    /// What to show while a [`load`](Self::load)er runs (default: the text `Loading...`).
    pub fn loading(mut self, f: impl Fn(RouteProps) -> El + 'static) -> Self {
        self.loading = Some(Rc::new(f));
        self
    }
    /// What to show when the route fails: its loader returned `Err`, or its view returned an
    /// error or panicked inside it. `retry` rebuilds the route (and runs the loader again).
    /// A route with a loader but no `error` view shows the message as plain text.
    pub fn error(mut self, f: impl Fn(RouteProps, &crate::error::ErrorInfo, crate::error::Retry) -> El + 'static) -> Self {
        self.error = Some(Rc::new(f));
        self
    }
    /// Keep this route's tree, hidden, after it is left, instead of disposing it. Coming back
    /// shows the same nodes with their state. Kept until the router's outlet is destroyed.
    pub fn keep_alive(mut self, on: bool) -> Self {
        self.keep_alive = on;
        self
    }
    /// Whether entering this route moves keyboard focus to its first focusable node (default
    /// true; the TypeScript router focuses `ROUTE_FOCUS_ID`).
    pub fn focus(mut self, on: bool) -> Self {
        self.focus = on;
        self
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Seg {
    Static,
    Param,
    Rest,
}

struct Flat {
    segs: Vec<(Seg, String)>,
    view: Option<View>,
    layout: Option<Layout>,
    children: Vec<usize>,
    redirect: Option<String>,
    guard: Option<GuardFn>,
    focus: bool,
    keep_alive: bool,
}

struct Table {
    nodes: Vec<Flat>,
    top: Vec<usize>,
    not_found: Option<View>,
}

fn segments(path: &str) -> Vec<&str> {
    path.split('?').next().unwrap_or("").split('/').filter(|s| !s.is_empty()).collect()
}

/// `/a//b/?q=1` becomes `/a/b`; the root is `/`. Same rules as the TypeScript `normalizePath`.
pub fn normalize_path(path: &str) -> String {
    let segs = segments(path);
    if segs.is_empty() {
        return "/".to_owned();
    }
    let mut out = String::with_capacity(path.len());
    for s in segs {
        out.push('/');
        out.push_str(s);
    }
    out
}

fn compile_segs(pattern: &str) -> Vec<(Seg, String)> {
    segments(pattern)
        .into_iter()
        .map(|s| {
            if let Some(n) = s.strip_prefix("[...").and_then(|x| x.strip_suffix(']')) {
                (Seg::Rest, n.to_owned())
            } else if let Some(n) = s.strip_prefix('*') {
                (Seg::Rest, n.to_owned())
            } else if let Some(n) = s.strip_prefix(':') {
                (Seg::Param, n.to_owned())
            } else if let Some(n) = s.strip_prefix('[').and_then(|x| x.strip_suffix(']')) {
                (Seg::Param, n.to_owned())
            } else {
                (Seg::Static, s.to_owned())
            }
        })
        .collect()
}

/// The view of a loader route: the loading view until the worker thread answers, then `ready`.
fn loaded_view<T: Send + 'static>(
    loader: LoadFn<T>,
    ready: Ready<T>,
    loading: Option<View>,
) -> View {
    Rc::new(move |props: RouteProps| {
        let data: Signal<Option<Rc<T>>> = create_signal(None);
        let generation = Rc::new(Cell::new(0u64));
        let handle = crate::error::error_handle();
        {
            let (loader, generation, props) = (loader.clone(), generation.clone(), props.clone());
            crate::reactive::create_effect(move || {
                // Tracked: the loader runs again when the params change under a mounted view.
                let params = props.params();
                let mine = generation.get() + 1;
                generation.set(mine);
                data.set(None);
                let (loader, generation, handle) = (loader.clone(), generation.clone(), handle.clone());
                crate::tasks::spawn_result(move || loader(&params), move |result| {
                    if generation.get() != mine {
                        return;
                    }
                    match result.and_then(|r| r) {
                        Ok(v) => data.set(Some(Rc::new(v))),
                        Err(message) => {
                            if let Some(h) = &handle {
                                h.fail(message);
                            }
                        }
                    }
                });
            });
        }
        let (loading, ready, p1, p2) = (loading.clone(), ready.clone(), props.clone(), props);
        boxed().column().width(grow()).height(grow()).children((
            crate::dynamic::show(
                move || data.with(Option::is_none),
                move || match &loading {
                    Some(v) => v(p1.clone()),
                    None => crate::ui::text("Loading..."),
                },
            ),
            crate::dynamic::show(move || data.with(Option::is_some), move || ready(p2.clone(), data.get_clone_untracked().expect("shown only with data"))),
        ))
    })
}

/// Wrap a route view in its error boundary.
fn bounded_view(inner: View, error: Option<ErrorView>) -> View {
    Rc::new(move |props: RouteProps| {
        let (inner, error, p1) = (inner.clone(), error.clone(), props.clone());
        let built = props.clone();
        crate::error::error_boundary(
            move || Ok::<_, std::convert::Infallible>(inner(built.clone())),
            move |info, retry| match &error {
                Some(f) => f(p1.clone(), info, retry),
                None => crate::ui::text(format!("Error: {}", info.message)),
            },
        )
        .width(grow())
        .height(grow())
    })
}

fn flatten(r: Route, nodes: &mut Vec<Flat>) -> usize {
    let at = nodes.len();
    let has_loader = r.load.is_some();
    let view = match r.load {
        Some(load) => Some(load(r.loading.clone())),
        None => r.view,
    };
    // A route that can fail by itself (a loader) or asked for an error view is its own boundary.
    let view = match (view, has_loader || r.error.is_some()) {
        (Some(inner), true) => Some(bounded_view(inner, r.error)),
        (view, _) => view,
    };
    nodes.push(Flat {
        segs: compile_segs(&r.pattern),
        view,
        layout: r.layout,
        children: Vec::new(),
        redirect: r.redirect,
        guard: r.guard,
        focus: r.focus,
        keep_alive: r.keep_alive,
    });
    let kids: Vec<usize> = r.children.into_iter().map(|c| flatten(c, nodes)).collect();
    nodes[at].children = kids;
    at
}

/// Specificity of a node among siblings: more static segments first, catch-alls last.
fn score(f: &Flat) -> i32 {
    f.segs.iter().map(|(k, _)| match k {
        Seg::Static => 4,
        Seg::Param => 1,
        Seg::Rest => -100,
    }).sum()
}

/// The result of matching a path: the chain of route nodes from the outermost layout to the
/// leaf, and the captured params.
#[derive(Clone, PartialEq, Debug)]
pub struct Matched {
    chain: Vec<usize>,
    /// Params captured along the chain.
    pub params: Params,
}

impl Table {
    fn match_in(&self, candidates: &[usize], rest: &[&str], chain: &mut Vec<usize>, params: &mut Params) -> bool {
        // Most specific first, stable among equals (definition order).
        let mut order: Vec<usize> = candidates.to_vec();
        order.sort_by_key(|&i| std::cmp::Reverse(score(&self.nodes[i])));
        for i in order {
            let node = &self.nodes[i];
            let mark = (chain.len(), params.len());
            let before: Vec<String> = params.keys().cloned().collect();
            let mut at = 0;
            let mut ok = true;
            for (kind, name) in &node.segs {
                match kind {
                    Seg::Static => {
                        if rest.get(at) != Some(&name.as_str()) {
                            ok = false;
                            break;
                        }
                        at += 1;
                    }
                    Seg::Param => {
                        let Some(v) = rest.get(at) else {
                            ok = false;
                            break;
                        };
                        params.insert(name.clone(), decode(v));
                        at += 1;
                    }
                    Seg::Rest => {
                        let joined = rest[at.min(rest.len())..].iter().map(|s| decode(s)).collect::<Vec<_>>().join("/");
                        params.insert(name.clone(), joined);
                        at = rest.len();
                    }
                }
            }
            if ok {
                chain.push(i);
                let left = &rest[at..];
                if node.children.is_empty() {
                    if left.is_empty() && (node.view.is_some() || node.redirect.is_some()) {
                        return true;
                    }
                } else if self.match_in(&node.children, left, chain, params) {
                    return true;
                } else if left.is_empty() && (node.view.is_some() || node.redirect.is_some()) {
                    // A parent with its own view and no matching index child.
                    return true;
                }
            }
            chain.truncate(mark.0);
            params.retain(|k, _| before.contains(k));
        }
        false
    }

    fn resolve(&self, path: &str) -> Option<Matched> {
        let segs = segments(path);
        let mut chain = Vec::new();
        let mut params = Params::new();
        self.match_in(&self.top, &segs, &mut chain, &mut params).then_some(Matched { chain, params })
    }
}

fn decode(s: &str) -> String {
    // Percent-decoding of the bytes that matter in paths; invalid sequences stay as they are.
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = ((b[i + 1] as char).to_digit(16), (b[i + 2] as char).to_digit(16)) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Builder for the router: the route list, the initial path and the not-found view.
pub struct RouterBuilder {
    routes: Vec<Route>,
    initial: String,
    not_found: Option<View>,
}

/// Start building a router over `routes`.
///
/// ```
/// use vexart_core::{Gpu, TransportMode};
/// use vexart_rs::framework::router::{route, router};
/// use vexart_rs::{text, App, AppConfig, Presentation};
///
/// let config = AppConfig { width: 120, height: 40, gpu: Gpu::Lazy, transport: TransportMode::Direct, presentation: Presentation::Discard, ..AppConfig::default() };
/// let mut shown = None;
/// let _app = App::new(config, || {
///     let r = router([
///         route("/").view(|_| text("home").into()),
///         route("/users/:id").view(|p| text(format!("user {}", p.param("id"))).into()),
///     ])
///     .not_found(|_| text("nothing here").into())
///     .build();
///     assert_eq!(r.path(), "/");
///     assert!(r.push("/users/7"));
///     assert_eq!(r.param("id"), "7");
///     assert!(r.back());
///     assert_eq!(r.path(), "/");
///     r.push("/missing");
///     assert!(!r.is_found());
///     shown = Some(r.outlet());
///     shown.take().unwrap()
/// })
/// .expect("lazy context");
/// ```
pub fn router(routes: impl IntoIterator<Item = Route>) -> RouterBuilder {
    RouterBuilder { routes: routes.into_iter().collect(), initial: "/".to_owned(), not_found: None }
}

impl RouterBuilder {
    /// The path the app starts at (default `/`).
    pub fn initial(mut self, path: &str) -> Self {
        self.initial = path.to_owned();
        self
    }
    /// The view shown when no route matches.
    pub fn not_found(mut self, f: impl Fn(RouteProps) -> El + 'static) -> Self {
        self.not_found = Some(Rc::new(f));
        self
    }
    /// Create the router. Call inside the app's reactive root (the `App::new` build closure).
    pub fn build(self) -> Router {
        let mut nodes = Vec::new();
        let top: Vec<usize> = self.routes.into_iter().map(|r| flatten(r, &mut nodes)).collect();
        let table = Rc::new(Table { nodes, top, not_found: self.not_found });
        let history = create_signal(Vec::<Entry>::new());
        let cursor = create_signal(0usize);
        let r = Router {
            table: table.clone(),
            history,
            cursor,
            focus_pending: Rc::new(Cell::new(false)),
            matched: Rc::new(RefCell::new(None)),
            current: create_signal(Matched { chain: Vec::new(), params: Params::new() }),
            found: create_signal(true),
            params: create_signal(Params::new()),
            path: create_signal("/".to_owned()),
        };
        let start = r.settle(&normalize_path(&self.initial), 0).unwrap_or_else(|| normalize_path(&self.initial));
        batch(|| {
            history.set(vec![Entry { path: start.clone() }]);
            r.apply(&start, false);
        });
        r
    }
}

/// The router handle: cheap to clone, usable from any handler or view.
#[derive(Clone)]
pub struct Router {
    table: Rc<Table>,
    history: Signal<Vec<Entry>>,
    cursor: Signal<usize>,
    focus_pending: Rc<Cell<bool>>,
    matched: Rc<RefCell<Option<Matched>>>,
    /// The matched chain (what the outlets read).
    current: Signal<Matched>,
    found: Signal<bool>,
    params: Signal<Params>,
    path: Signal<String>,
}

/// Longest redirect / guard chain followed before giving up (a loop is a bug in the routes).
const MAX_HOPS: usize = 8;

impl Router {
    /// Follow redirects and guards from `path`. `None` when a guard denied.
    fn settle(&self, path: &str, depth: usize) -> Option<String> {
        if depth > MAX_HOPS {
            return None;
        }
        let Some(m) = self.table.resolve(path) else { return Some(path.to_owned()) };
        for &i in &m.chain {
            let node = &self.table.nodes[i];
            if let Some(to) = &node.redirect {
                return self.settle(&normalize_path(to), depth + 1);
            }
            if let Some(g) = &node.guard {
                match g(self, &m.params) {
                    Guard::Allow => {}
                    Guard::Deny => return None,
                    Guard::Redirect(to) => return self.settle(&normalize_path(&to), depth + 1),
                }
            }
        }
        // A leaf without a view but with a redirect is covered above; an index redirect lives on
        // the leaf itself.
        Some(path.to_owned())
    }

    fn apply(&self, path: &str, focus: bool) {
        let m = self.table.resolve(path);
        batch(|| {
            self.path.set(path.to_owned());
            self.found.set(m.is_some());
            self.params.set(m.as_ref().map(|m| m.params.clone()).unwrap_or_default());
            self.current.set(m.clone().unwrap_or(Matched { chain: Vec::new(), params: Params::new() }));
        });
        let changed = self.matched.borrow().as_ref().and_then(|m| m.chain.last()) != m.as_ref().and_then(|m| m.chain.last());
        *self.matched.borrow_mut() = m;
        if focus && changed {
            self.focus_pending.set(true);
        }
    }

    /// Go to `path` (pushing a history entry). Returns false when a guard denied.
    pub fn push(&self, path: &str) -> bool {
        self.navigate(path, Navigation::default())
    }
    /// Go to `path` replacing the current entry.
    pub fn replace(&self, path: &str) -> bool {
        self.navigate(path, Navigation { replace: true, ..Navigation::default() })
    }
    /// Go to `path` with explicit options. Returns false when a guard denied.
    pub fn navigate(&self, path: &str, opts: Navigation) -> bool {
        let Some(path) = self.settle(&normalize_path(path), 0) else { return false };
        let replace = opts.replace;
        batch(|| {
            let at = self.cursor.get_untracked();
            self.history.update(|h| {
                if replace {
                    h[at] = Entry { path: path.clone() };
                } else {
                    h.truncate(at + 1);
                    h.push(Entry { path: path.clone() });
                }
            });
            if !replace {
                self.cursor.set(at + 1);
            }
            self.apply(&path, !opts.keep_focus);
        });
        true
    }
    /// Step back in history; false at the first entry.
    pub fn back(&self) -> bool {
        let at = self.cursor.get_untracked();
        if at == 0 {
            return false;
        }
        self.go(at - 1);
        true
    }
    /// Step forward in history; false at the last entry.
    pub fn forward(&self) -> bool {
        let at = self.cursor.get_untracked();
        if at + 1 >= self.history.with_untracked(|h| h.len()) {
            return false;
        }
        self.go(at + 1);
        true
    }
    fn go(&self, at: usize) {
        let path = self.history.with_untracked(|h| h[at].path.clone());
        batch(|| {
            self.cursor.set(at);
            self.apply(&path, true);
        });
    }
    /// The current path (tracked).
    pub fn path(&self) -> String {
        self.path.get_clone()
    }
    /// The current path as a signal, for effects and `text(...)`.
    pub fn path_signal(&self) -> ReadSignal<String> {
        *self.path
    }
    /// A path parameter of the current route (tracked; empty when absent).
    pub fn param(&self, name: &str) -> String {
        self.params.with(|p| p.get(name).cloned().unwrap_or_default())
    }
    /// All params of the current route (tracked).
    pub fn params(&self) -> Params {
        self.params.get_clone()
    }
    /// The history entries (tracked).
    pub fn history(&self) -> Vec<Entry> {
        self.history.get_clone()
    }
    /// Index of the current entry in [`history`](Self::history) (tracked).
    pub fn cursor(&self) -> usize {
        self.cursor.get()
    }
    /// Whether the current path matches a route (tracked).
    pub fn is_found(&self) -> bool {
        self.found.get()
    }
    /// Whether `prefix` is the current path or one of its ancestors (tracked); for navigation
    /// highlighting. `/` is active only on `/`.
    pub fn is_active(&self, prefix: &str) -> bool {
        let p = normalize_path(prefix);
        self.path.with(|cur| p == "/" && cur == "/" || p != "/" && (cur == &p || cur.starts_with(&format!("{p}/"))))
    }
    /// Whether the last navigation asked for focus to move into the route (taken once).
    pub(crate) fn take_focus_request(&self) -> bool {
        self.focus_pending.replace(false)
    }
    /// The current path without tracking (outside effects: tests, handlers).
    pub fn path_untracked(&self) -> String {
        self.path.get_clone_untracked()
    }
    /// [`is_found`](Self::is_found) without tracking.
    pub fn is_found_untracked(&self) -> bool {
        self.found.get_untracked()
    }
    /// [`history`](Self::history) without tracking.
    pub fn history_untracked(&self) -> Vec<Entry> {
        self.history.get_clone_untracked()
    }
    /// Number of route nodes in the current chain (outermost layout to leaf); 0 when nothing
    /// matches. Not tracked: for tests and diagnostics.
    pub fn depth(&self) -> usize {
        self.matched.borrow().as_ref().map_or(0, |m| m.chain.len())
    }

    /// The outermost outlet: place it where the app's routed content goes. Nested outlets are
    /// created for the layouts, which receive them.
    pub fn outlet(&self) -> El {
        self.outlet_at(0)
    }

    fn outlet_at(&self, depth: usize) -> El {
        let me = self.clone();
        // What this level shows: the matched node at this depth (and whether it is the leaf), or
        // the not-found view at depth 0 when nothing matched. A params-only change keeps the
        // built view, which reads the params reactively.
        let current = {
            let me = self.clone();
            create_selector(move || {
                let cur = me.current.get_clone();
                match cur.chain.get(depth) {
                    Some(&i) => Some(i << 1 | usize::from(cur.chain.len() == depth + 1)),
                    None if depth == 0 && !me.found.get() => Some(usize::MAX),
                    None => None,
                }
            })
        };
        // Keys of `keep_alive` routes shown at this level so far, in the order first shown: they
        // stay in the list (hidden) after being left, which is what keeps their rows alive.
        let kept: Rc<RefCell<Vec<usize>>> = Rc::default();
        let items = {
            let (me, kept) = (self.clone(), kept.clone());
            move || {
                let shown = current.get();
                let mut list = kept.borrow().clone();
                if let Some(k) = shown {
                    if k != usize::MAX && me.table.nodes[k >> 1].keep_alive {
                        if !list.contains(&k) {
                            kept.borrow_mut().push(k);
                            list.push(k);
                        }
                    } else if !list.contains(&k) {
                        list.push(k);
                    }
                }
                list
            }
        };
        each(items, |k| *k, move |k| {
            let row = me.build_level(depth, k);
            if k != usize::MAX && me.table.nodes[k >> 1].keep_alive {
                // Hidden while another route is current; focus follows when it comes back.
                let first = Rc::new(Cell::new(true));
                let (cell, request) = (Rc::new(Cell::new(None)), me.clone());
                let (c2, node_focus) = (cell.clone(), me.table.nodes[k >> 1].focus);
                crate::reactive::create_effect(move || {
                    let on = current.get() == Some(k);
                    if on && !first.replace(false) && request.take_focus_request() && node_focus {
                        push_focus(FocusOp::FirstIn(c2.clone()));
                    }
                    first.set(false);
                });
                return row.hidden(move || current.get() != Some(k)).on_mount(move |id| cell.set(Some(id)));
            }
            row
        })
        .column()
        .flex(1.0)
        .width(grow())
        .height(grow())
    }

    fn build_level(&self, depth: usize, key: usize) -> El {
        let props = RouteProps { router: self.clone() };
        if key == usize::MAX {
            let el = match self.table.not_found.clone() {
                Some(v) => v(props),
                None => boxed(),
            };
            return self.focus_into(el, true);
        }
        let node = &self.table.nodes[key >> 1];
        let is_leaf = key & 1 == 1;
        if !is_leaf {
            let inner = self.outlet_at(depth + 1);
            return match &node.layout {
                Some(l) => l(props, inner),
                None => inner,
            };
        }
        let view = match &node.view {
            Some(v) => v(props.clone()),
            None => boxed(),
        };
        let view = self.focus_into(view, node.focus);
        match &node.layout {
            Some(l) => l(props, view),
            None => view,
        }
    }

    /// When this build follows a navigation that asked for it, move focus to the first focusable
    /// node of `el` once it is mounted. Always consumes the request.
    fn focus_into(&self, el: El, want: bool) -> El {
        if !(self.take_focus_request() && want) {
            return el;
        }
        el.on_mount(move |id| push_focus(FocusOp::FirstIn(Rc::new(Cell::new(Some(id))))))
    }
}
