//! Router per-route loading, error and keep-alive.

mod common;

use common::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use vexart_rs::framework::router::{route, router, Router};
use vexart_rs::reactive::{create_signal, on_cleanup, Signal};
use vexart_rs::{boxed, button, tasks, text, App, NodeId};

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

fn mount(build: impl FnOnce() -> Router + 'static) -> (App, Router) {
    let slot: Rc<RefCell<Option<Router>>> = Rc::default();
    let s2 = slot.clone();
    let mut a = app(400, 300, move || {
        let r = build();
        *s2.borrow_mut() = Some(r.clone());
        boxed().column().width(vexart_rs::px(400.0)).height(vexart_rs::px(300.0)).child(r.outlet())
    });
    a.build_only();
    let r = slot.borrow().clone().unwrap();
    (a, r)
}

fn go(a: &mut App, r: &Router, path: &str) {
    let r = r.clone();
    a.in_root(|| r.push(path));
    a.build_only();
}

/// Run finished tasks and frames until `done` holds or three seconds pass.
fn pump(a: &mut App, mut done: impl FnMut(&App) -> bool) {
    let start = Instant::now();
    while !done(a) && start.elapsed() < Duration::from_secs(3) {
        a.in_root(|| {
            tasks::run_ready();
            vexart_rs::timers::run_due(Instant::now());
        });
        a.build_only();
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn has(a: &App, t: &str) -> bool {
    texts(a).iter().any(|x| x == t)
}

#[test]
fn test_a_loader_route_shows_loading_then_the_data() {
    let (tx, rx) = mpsc::channel::<()>();
    let gate = Arc::new(Mutex::new(rx));
    let (mut a, _r) = mount(move || {
        router([route("/")
            .load(
                move |_| {
                    gate.lock().unwrap().recv().ok();
                    Ok(7u32)
                },
                |_, data| text(format!("data {data}")),
            )
            .loading(|_| text("spinner"))])
        .build()
    });
    assert!(has(&a, "spinner"), "the loading view shows while the loader runs: {:?}", texts(&a));
    assert!(!has(&a, "data 7"));
    tx.send(()).unwrap();
    pump(&mut a, |a| has(a, "data 7"));
    assert!(has(&a, "data 7"), "the view got the loaded data");
    assert!(!has(&a, "spinner"), "the loading view is gone");
}

#[test]
fn test_a_failing_loader_shows_the_error_view_and_retry_runs_it_again() {
    let calls = Arc::new(AtomicUsize::new(0));
    let c2 = calls.clone();
    let (mut a, _r) = mount(move || {
        router([route("/")
            .load(
                move |_| if c2.fetch_add(1, Ordering::SeqCst) == 0 { Err("server down".to_owned()) } else { Ok("fine".to_owned()) },
                |_, d| text(format!("got {d}")),
            )
            .error(|_, info, retry| boxed().column().children((text(format!("failed: {}", info.message)), button("Try again", move || retry()))))])
        .build()
    });
    pump(&mut a, |a| has(a, "failed: server down"));
    assert!(has(&a, "failed: server down"), "{:?}", texts(&a));
    click_text(&mut a, "Try again");
    pump(&mut a, |a| has(a, "got fine"));
    assert!(has(&a, "got fine"), "retry ran the loader again: {:?}", texts(&a));
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[test]
fn test_a_result_that_arrives_after_the_params_changed_is_discarded() {
    let (mut a, r) = mount(|| {
        router([route("/item/:id").load(
            |p| {
                let id: u64 = p["id"].parse().unwrap();
                if id == 1 {
                    std::thread::sleep(Duration::from_millis(120));
                }
                Ok(id)
            },
            |_, id| text(format!("item {id}")),
        )])
        .initial("/item/1")
        .build()
    });
    go(&mut a, &r, "/item/2");
    pump(&mut a, |a| has(a, "item 2"));
    assert!(has(&a, "item 2"));
    std::thread::sleep(Duration::from_millis(200));
    a.in_root(tasks::run_ready);
    a.build_only();
    assert!(has(&a, "item 2") && !has(&a, "item 1"), "the slow, stale answer did not overwrite the newer one: {:?}", texts(&a));
}

#[test]
fn test_a_route_error_view_catches_a_view_that_returns_or_panics() {
    let (mut a, r) = mount(|| {
        router([
            route("/").view(|_| text("home")),
            route("/boom")
                .view(|_| -> vexart_rs::El { panic!("view exploded") })
                .error(|_, info, _| text(format!("route error: {}", info.message))),
        ])
        .build()
    });
    go(&mut a, &r, "/boom");
    a.build_only();
    if vexart_rs::error::CAN_CONTAIN_PANICS {
        assert!(has(&a, "route error: view exploded"), "{:?}", texts(&a));
    }
    go(&mut a, &r, "/");
    assert!(has(&a, "home"), "the app navigates on after a failed route");
}

struct Pages {
    alive: Rc<Cell<i64>>,
    counters: Rc<RefCell<Vec<Signal<i32>>>>,
}

fn page(p: &Pages, name: &'static str) -> vexart_rs::El {
    let n = create_signal(0);
    p.counters.borrow_mut().push(n);
    p.alive.set(p.alive.get() + 1);
    let a = p.alive.clone();
    on_cleanup(move || a.set(a.get() - 1));
    boxed().column().children((text(move || format!("{name} count {}", n.get())), button(format!("inc {name}").as_str(), move || n.set(n.get() + 1))))
}

fn keep_harness(keep: bool) -> (App, Router, Pages) {
    let pages = Pages { alive: Rc::default(), counters: Rc::default() };
    let (al, co) = (pages.alive.clone(), pages.counters.clone());
    let (a, r) = mount(move || {
        let p1 = Pages { alive: al.clone(), counters: co.clone() };
        let p2 = Pages { alive: al, counters: co };
        router([route("/a").view(move |_| page(&p1, "A")).keep_alive(keep), route("/b").view(move |_| page(&p2, "B"))]).initial("/a").build()
    });
    (a, r, pages)
}

#[test]
fn test_keep_alive_keeps_the_left_route_with_its_state_and_hides_it() {
    let (mut a, r, pages) = keep_harness(true);
    click_text(&mut a, "inc A");
    click_text(&mut a, "inc A");
    a.build_only();
    assert!(has(&a, "A count 2"));
    go(&mut a, &r, "/b");
    assert!(has(&a, "B count 0"));
    assert_eq!(pages.alive.get(), 2, "A is alive in the background and B is shown");
    // Hidden: A's text is in the tree but takes no space and is not hit.
    let n = find_text(&a, "A count 2").expect("kept in the tree");
    let r0 = a.tree().rect(n).unwrap_or([0.0; 4]);
    assert_eq!((r0[2], r0[3]), (0.0, 0.0), "a hidden route takes no space: {r0:?}");
    go(&mut a, &r, "/a");
    assert!(has(&a, "A count 2"), "the counter state survived the round trip");
    assert_eq!(pages.alive.get(), 1, "B (not kept) was disposed");
    click_text(&mut a, "inc A");
    a.build_only();
    assert!(has(&a, "A count 3"), "the kept route is interactive again");
}

#[test]
fn test_without_keep_alive_a_left_route_is_rebuilt_from_scratch() {
    let (mut a, r, pages) = keep_harness(false);
    click_text(&mut a, "inc A");
    a.build_only();
    assert!(has(&a, "A count 1"));
    go(&mut a, &r, "/b");
    assert_eq!(pages.alive.get(), 1, "A was disposed");
    go(&mut a, &r, "/a");
    assert!(has(&a, "A count 0"), "state is gone without keep_alive");
}
