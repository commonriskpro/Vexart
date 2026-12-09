//! Router: matching, params, nested layouts and outlets, lazy construction, scope cleanup,
//! history, redirects, guards, not-found and focus.

mod common;

use common::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use vexart_rs::framework::router::{normalize_path, route, router, Guard, Router};
use vexart_rs::reactive::{create_signal, on_cleanup, Signal};
use vexart_rs::{boxed, text, App, El, NodeId};

fn texts(app: &App) -> Vec<String> {
    fn walk(app: &App, id: NodeId, out: &mut Vec<String>) {
        let t = &app.tree().node(id).unwrap().text;
        if !t.is_empty() {
            out.push(t.clone());
        }
        for c in app.tree().children(id) {
            walk(app, c, out);
        }
    }
    let mut out = Vec::new();
    walk(app, app.frame_root(), &mut out);
    out
}

#[derive(Default, Clone)]
struct Live {
    built: Rc<RefCell<Vec<String>>>,
    alive: Rc<Cell<i64>>,
}

impl Live {
    fn page(&self, name: &str, body: El) -> El {
        self.built.borrow_mut().push(name.to_owned());
        self.alive.set(self.alive.get() + 1);
        let a = self.alive.clone();
        on_cleanup(move || a.set(a.get() - 1));
        body
    }
}

struct H {
    app: App,
    router: Router,
    live: Live,
    guard_open: Signal<bool>,
}

fn harness(initial: &str) -> H {
    let live = Live::default();
    let l = live.clone();
    let slot: Rc<RefCell<Option<Router>>> = Rc::default();
    let gate: Rc<RefCell<Option<Signal<bool>>>> = Rc::default();
    let (slot2, gate2) = (slot.clone(), gate.clone());
    let init = initial.to_owned();
    let mut app = app(400, 300, move || {
        let open = create_signal(true);
        *gate2.borrow_mut() = Some(open);
        let (home, users, user, settings, secret) = (l.clone(), l.clone(), l.clone(), l.clone(), l.clone());
        let layout_live = l.clone();
        let r = router([
            route("/").view(move |_| home.page("home", text("Home"))),
            route("users")
                .layout(move |_, outlet| {
                    layout_live.built.borrow_mut().push("users-layout".into());
                    boxed().column().child(text("Users layout")).child(outlet)
                })
                .children([
                    route("").view(move |_| users.page("users-index", text("User list"))),
                    route(":id").view(move |p| user.page("user", text(move || format!("User {}", p.param("id"))))),
                ]),
            route("settings/*rest").view(move |p| settings.page("settings", text(move || format!("Settings {}", p.param("rest"))))),
            route("old").redirect("/users/9"),
            route("secret")
                .guard(move |_, _| if open.get_untracked() { Guard::Allow } else { Guard::Redirect("/".into()) })
                .view(move |_| secret.page("secret", text("Secret"))),
        ])
        .initial(&init)
        .not_found(|_| text("Nothing here"))
        .build();
        *slot2.borrow_mut() = Some(r.clone());
        boxed().column().width(vexart_rs::px(400.0)).height(vexart_rs::px(300.0)).child(r.outlet())
    });
    app.build_only();
    let (router, guard_open) = (slot.borrow().clone().unwrap(), gate.borrow().unwrap());
    H { app, router, live, guard_open }
}

impl H {
    fn go(&mut self, path: &str) -> bool {
        let r = self.router.clone();
        let ok = self.app.in_root(|| r.push(path));
        self.app.build_only();
        ok
    }
    fn texts(&self) -> Vec<String> {
        texts(&self.app)
    }
}

#[test]
fn test_normalize_path() {
    assert_eq!(normalize_path("/a//b/?x=1"), "/a/b");
    assert_eq!(normalize_path(""), "/");
    assert_eq!(normalize_path("//"), "/");
}

#[test]
fn test_initial_route_builds_only_the_active_route() {
    let h = harness("/");
    assert_eq!(h.texts(), vec!["Home"]);
    assert_eq!(*h.live.built.borrow(), vec!["home"]);
    assert_eq!(h.live.alive.get(), 1);
}

#[test]
fn test_navigation_swaps_routes_and_disposes_the_old_scope() {
    let mut h = harness("/");
    h.go("/settings/a/b");
    assert_eq!(h.texts(), vec!["Settings a/b"]);
    assert_eq!(h.live.alive.get(), 1, "home's scope was disposed, settings' is alive");
    h.go("/");
    assert_eq!(h.texts(), vec!["Home"]);
    assert_eq!(h.live.alive.get(), 1);
}

#[test]
fn test_nested_layout_persists_between_sibling_routes() {
    let mut h = harness("/users");
    assert_eq!(h.texts(), vec!["Users layout", "User list"]);
    h.go("/users/42");
    assert_eq!(h.texts(), vec!["Users layout", "User 42"]);
    h.go("/users/7");
    assert_eq!(h.texts(), vec!["Users layout", "User 7"]);
    let built = h.live.built.borrow();
    assert_eq!(built.iter().filter(|b| *b == "users-layout").count(), 1, "the layout is built once");
    assert_eq!(built.iter().filter(|b| *b == "user").count(), 1, "a params-only change keeps the view");
    drop(built);
    h.go("/");
    assert_eq!(h.texts(), vec!["Home"]);
    assert_eq!(h.live.alive.get(), 1);
}

#[test]
fn test_not_found_redirect_and_guard() {
    let mut h = harness("/");
    h.go("/nope/at/all");
    assert_eq!(h.texts(), vec!["Nothing here"]);
    assert!(!h.router.is_found_untracked());
    h.go("/old");
    assert_eq!(h.router.path_untracked(), "/users/9");
    assert_eq!(h.texts(), vec!["Users layout", "User 9"]);
    let open = h.guard_open;
    h.app.in_root(|| open.set(false));
    h.go("/secret");
    assert_eq!(h.router.path_untracked(), "/");
    assert_eq!(h.texts(), vec!["Home"]);
    h.app.in_root(|| open.set(true));
    h.go("/secret");
    assert_eq!(h.texts(), vec!["Secret"]);
}

#[test]
fn test_history_push_replace_back_forward() {
    let mut h = harness("/");
    h.go("/users");
    h.go("/users/1");
    let r = h.router.clone();
    assert!(h.app.in_root(|| r.replace("/users/2")));
    h.app.build_only();
    assert_eq!(h.router.history_untracked().iter().map(|e| e.path.as_str()).collect::<Vec<_>>(), vec!["/", "/users", "/users/2"]);
    assert!(h.app.in_root(|| r.back()));
    h.app.build_only();
    assert_eq!(h.texts(), vec!["Users layout", "User list"]);
    assert!(h.app.in_root(|| r.forward()));
    h.app.build_only();
    assert_eq!(h.texts(), vec!["Users layout", "User 2"]);
    assert!(!h.app.in_root(|| r.forward()), "at the end");
    // Pushing after going back drops the forward entries.
    h.app.in_root(|| r.back());
    h.go("/settings/x");
    assert_eq!(h.router.history_untracked().len(), 3);
    assert!(!h.router.history_untracked().iter().any(|e| e.path == "/users/2"));
}

#[test]
fn test_static_beats_param_beats_catch_all() {
    let mut h = harness("/users");
    h.go("/users/new");
    // `:id` matches "new" (there is no static sibling named "new").
    assert_eq!(h.texts(), vec!["Users layout", "User new"]);
    h.go("/settings");
    assert_eq!(h.texts(), vec!["Settings "], "a catch-all matches an empty rest");
}

#[test]
fn test_leaving_a_route_releases_nodes() {
    let mut h = harness("/");
    let base = h.app.tree().len();
    for _ in 0..5 {
        h.go("/users/1");
        h.go("/");
    }
    assert_eq!(h.app.tree().len(), base, "no node leaks across navigations");
    assert_eq!(h.live.alive.get(), 1);
}

#[test]
fn test_route_entry_moves_focus_to_its_first_focusable() {
    let live = Live::default();
    let slot: Rc<RefCell<Option<Router>>> = Rc::default();
    let slot2 = slot.clone();
    let l = live.clone();
    let mut app = app(300, 200, move || {
        let r = router([
            route("/").view(|_| boxed().column().child(text("home"))),
            route("form").view(move |_| l.page("form", boxed().column().child(text("title")).child(boxed().height(20.0).width(vexart_rs::px(100.0)).focusable()))),
        ])
        .build();
        *slot2.borrow_mut() = Some(r.clone());
        boxed().column().width(vexart_rs::px(300.0)).height(vexart_rs::px(200.0)).child(r.outlet())
    });
    app.build_only();
    let r = slot.borrow().clone().unwrap();
    assert!(app.focused().is_none());
    app.in_root(|| r.push("/form"));
    app.build_only();
    assert!(app.focused().is_some(), "entering a route with a focusable node focuses it");
    app.in_root(|| r.push("/"));
    app.build_only();
    assert!(app.focused().is_none(), "the focused node left with its route");
}
