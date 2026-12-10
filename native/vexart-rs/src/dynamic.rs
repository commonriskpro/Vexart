//! Dynamic structure: `show` (one optional child) and `each` (a keyed list). Both return a
//! container `El` whose children are managed by an effect.
//!
//! The effect never touches the tree. It diffs against what it emitted last time and queues
//! structural `Op`s; the app applies them at the next frame, where each new child is built
//! *inside its own reactive scope* (a child of the scope the region was created in). Removing a
//! child removes its subtree from the tree and layout and disposes its scope, which drops every
//! effect and signal the child created, including nested regions.

use crate::reactive::{create_effect, push_op, untrack, use_current_scope, NodeHandle};
use crate::tree::{Change, NodeId, Tree};
use crate::ui::{boxed, El};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::rc::Rc;
use sycamore_reactive::create_child_scope;

thread_local! {
    static NEXT_TOKEN: Cell<u64> = const { Cell::new(1) };
}

fn token() -> u64 {
    NEXT_TOKEN.with(|t| {
        let v = t.get();
        t.set(v + 1);
        v
    })
}

/// One dynamic child of a region.
pub struct RegionItem {
    /// Identity of the item in its source list (key).
    pub token: u64,
    /// The mounted node.
    pub node: NodeId,
    /// Reactive scope owning the item, disposed on unmount.
    pub scope: NodeHandle,
}

/// The dynamic children of a container, in tree order.
#[derive(Default)]
pub struct Region {
    /// The items currently mounted.
    pub items: Vec<RegionItem>,
}

/// A structural operation queued by a region's effect.
pub enum Op {
    /// Build `build()` in a new scope under `owner` and append the node to `parent`.
    Mount {
        /// Container that receives the node.
        parent: NodeId,
        /// Scope the item scope is created under.
        owner: NodeHandle,
        /// Identity of the item.
        token: u64,
        /// Builds the element inside the item scope.
        build: Box<dyn FnOnce() -> El>,
    },
    /// Remove the item `token` from `parent` and dispose its scope.
    Unmount {
        /// Container the item lives in.
        parent: NodeId,
        /// Identity of the item to remove (its scope is disposed).
        token: u64,
    },
    /// Put the children of `parent` into the order of `tokens`.
    Reorder {
        /// Container whose children are reordered.
        parent: NodeId,
        /// Item identities in the wanted order.
        tokens: Vec<u64>,
    },
}

impl Tree {
    /// Apply one structural operation. Stale parents are ignored.
    pub fn apply_op(&mut self, op: Op) {
        match op {
            Op::Mount { parent, owner, token, build } => {
                if !self.live(parent) {
                    return;
                }
                let mut made = None;
                let scope = owner.run_in(|| {
                    create_child_scope(|| {
                        let el = build();
                        made = Some(self.mount(el));
                    })
                });
                let Some(node) = made else { return };
                self.append(parent, node);
                let region = self.node_mut(parent).map(|n| n.ext_mut().region.get_or_insert_with(Region::default));
                if let Some(region) = region {
                    region.items.push(RegionItem { token, node, scope });
                }
            }
            Op::Unmount { parent, token } => {
                let Some(region) = self.node_mut(parent).and_then(|n| n.ext_mut().region.as_mut()) else { return };
                let Some(at) = region.items.iter().position(|i| i.token == token) else { return };
                let item = region.items.remove(at);
                // Scope first: no effect of the subtree may run against a half-removed node.
                item.scope.dispose();
                self.remove(item.node);
            }
            Op::Reorder { parent, tokens } => {
                let Some(region) = self.node_mut(parent).and_then(|n| n.ext_mut().region.as_mut()) else { return };
                let mut items = std::mem::take(&mut region.items);
                let mut ordered = Vec::with_capacity(items.len());
                for t in &tokens {
                    if let Some(at) = items.iter().position(|i| i.token == *t) {
                        ordered.push(items.swap_remove(at));
                    }
                }
                // Anything not named keeps its place after the named ones.
                ordered.append(&mut items);
                let ids: Vec<NodeId> = ordered.iter().map(|i| i.node).collect();
                if let Some(region) = self.node_mut(parent).and_then(|n| n.ext_mut().region.as_mut()) {
                    region.items = ordered;
                }
                self.reorder(parent, &ids);
            }
        }
    }
}

/// `build` for an `Op::Mount`, guarded by the error boundary around the region (if any): a
/// panic in it is reported there and an empty box stands in until the boundary swaps its subtree.
fn guard_build(boundary: Option<crate::error::Boundary>, build: impl FnOnce() -> El + 'static) -> Box<dyn FnOnce() -> El> {
    match boundary {
        None => Box::new(build),
        Some(b) => Box::new(move || crate::error::guarded(&b, crate::error::Source::Update, build).unwrap_or_else(boxed)),
    }
}

/// A container showing `then()` while `when()` is true. The child is built when the condition
/// turns true and destroyed (layout node, subtree, reactive scope) when it turns false; while
/// hidden the container takes no space.
pub fn show(when: impl Fn() -> bool + 'static, then: impl Fn() -> El + 'static) -> El {
    let then: Rc<dyn Fn() -> El> = Rc::new(then);
    let mut el = boxed();
    el.style.hidden = true;
    el.binds.push(Box::new(move |parent| {
        let owner = use_current_scope();
        let boundary = crate::error::guard_for_new_closure();
        let shown = Cell::new(None::<u64>);
        create_effect(move || {
            let on = when();
            match (on, shown.get()) {
                (true, None) => {
                    let t = token();
                    shown.set(Some(t));
                    let (then, boundary) = (then.clone(), boundary.clone());
                    crate::reactive::push_change(parent, Change::Hidden(false));
                    push_op(Op::Mount { parent, owner, token: t, build: guard_build(boundary, move || untrack(|| then())) });
                }
                (false, Some(t)) => {
                    shown.set(None);
                    crate::reactive::push_change(parent, Change::Hidden(true));
                    push_op(Op::Unmount { parent, token: t });
                }
                // The first run with a false condition: the container starts hidden.
                _ => {}
            }
        });
    }));
    el
}

/// A container with one child per item of `items()`, identified by `key`. Children are built
/// once per key, in their own reactive scope, and moved (not rebuilt) when the order changes;
/// a key that disappears destroys its child. Per-item changing state belongs in signals the
/// view closes over: a same-key item is not rebuilt when its value changes.
///
/// # A `<Switch>`
///
/// A list of one item keyed by the state is Solid's `Switch`/`Match`: the arm is rebuilt (and the
/// old one destroyed) whenever the key changes.
///
/// ```
/// use vexart_rs::reactive::create_signal;
/// use vexart_rs::{boxed, each, text, App, AppConfig};
///
/// #[derive(Clone, Copy, PartialEq, Eq, Hash)]
/// enum Page {
///     Home,
///     About,
/// }
///
/// let mut shown = None;
/// let mut app = App::new(AppConfig::headless(200, 80), || {
///     let page = create_signal(Page::Home);
///     shown = Some(page);
///     boxed().child(each(
///         move || vec![page.get()],
///         |p| *p,
///         |p| match p {
///             Page::Home => text("home"),
///             Page::About => text("about"),
///         },
///     ))
/// })
/// .unwrap();
/// let labels = |app: &App| {
///     let mut stack = vec![app.frame_root()];
///     let mut out = Vec::new();
///     while let Some(n) = stack.pop() {
///         stack.extend(app.tree().children(n));
///         out.extend(app.tree().node(n).map(|n| n.text.clone()).filter(|t| !t.is_empty()));
///     }
///     out
/// };
/// app.frame().unwrap();
/// assert_eq!(labels(&app), ["home"]);
/// app.in_root(|| shown.unwrap().set(Page::About));
/// app.frame().unwrap();
/// assert_eq!(labels(&app), ["about"]);
/// ```
pub fn each<T, K>(items: impl Fn() -> Vec<T> + 'static, key: impl Fn(&T) -> K + 'static, view: impl Fn(T) -> El + 'static) -> El
where
    T: 'static,
    K: Hash + Eq + Clone + 'static,
{
    let view = Rc::new(view);
    let mut el = boxed();
    el.binds.push(Box::new(move |parent| {
        let owner = use_current_scope();
        let boundary = crate::error::guard_for_new_closure();
        // What the last run emitted: the key and token of each child, in order.
        let mut current: Vec<(K, u64)> = Vec::new();
        create_effect(move || {
            let list = items();
            untrack(|| {
                let keys: Vec<K> = list.iter().map(&key).collect();
                let wanted: HashSet<&K> = keys.iter().collect();
                // Removals first.
                for (k, t) in &current {
                    if !wanted.contains(k) {
                        push_op(Op::Unmount { parent, token: *t });
                    }
                }
                let old: HashMap<K, u64> = current.iter().map(|(k, t)| (k.clone(), *t)).collect();
                let old_tokens: HashSet<u64> = old.values().copied().collect();
                let mut next: Vec<(K, u64)> = Vec::with_capacity(keys.len());
                let mut seen: HashSet<K> = HashSet::with_capacity(keys.len());
                for (item, k) in list.into_iter().zip(keys) {
                    // A duplicate key is a bug in the caller: keep the first occurrence.
                    if !seen.insert(k.clone()) {
                        debug_assert!(false, "duplicate key in each()");
                        continue;
                    }
                    if let Some(t) = old.get(&k) {
                        next.push((k, *t));
                        continue;
                    }
                    let t = token();
                    let view = view.clone();
                    push_op(Op::Mount { parent, owner, token: t, build: guard_build(boundary.clone(), move || untrack(|| view(item))) });
                    next.push((k, t));
                }
                // Mounts append; reorder only when the desired order differs from
                // "survivors in their old order, then the new ones".
                let natural = current
                    .iter()
                    .filter(|(k, _)| seen.contains(k))
                    .map(|(_, t)| *t)
                    .chain(next.iter().map(|(_, t)| *t).filter(|t| !old_tokens.contains(t)));
                let wanted_order = next.iter().map(|(_, t)| *t);
                if !natural.eq(wanted_order) {
                    push_op(Op::Reorder { parent, tokens: next.iter().map(|(_, t)| *t).collect() });
                }
                current = next;
            });
        });
    }));
    el
}
