//! More than one `App` on a thread: each has its own context (signals, overlays, timers, focus,
//! fonts, tasks, theme, host requests, error reporter), the entry points install it and restore the
//! previous one (nesting included), apps can be dropped in any order, and what outlives an app
//! fails in a defined way.

mod common;

use common::*;
use std::cell::{Cell, RefCell};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::rc::Rc;
use std::time::Duration;
use vexart_rs::fonts::{self, FontDescriptor};
use vexart_rs::reactive::{create_signal, Signal};
use vexart_rs::theme::{self, Theme};
use vexart_rs::{boxed, button, error, hooks, host, overlay, tasks, text, timers, App};

/// An app with a counter: "n = k" and an "Add" button.
fn counter(w: u32, h: u32) -> (App, Signal<u32>) {
    let mut slot = None;
    let a = app(w, h, || {
        let count = create_signal(0u32);
        slot = Some(count);
        boxed().column().gap(8.0).padding(10.0).child(text(move || format!("n = {}", count.get()))).child(button("Add", move || count.set(count.get_untracked() + 1)))
    });
    (a, slot.unwrap())
}

fn message(payload: Box<dyn std::any::Any + Send>) -> String {
    payload.downcast_ref::<String>().cloned().or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_owned())).unwrap_or_default()
}

fn mono(size: f32) -> FontDescriptor {
    FontDescriptor { family: "monospace".into(), size, weight: None, italic: false }
}

#[test]
fn two_apps_interleaved_keep_independent_state() {
    let (mut a, ca) = counter(400, 200);
    let (mut b, cb) = counter(300, 100);
    a.update();
    b.update();

    // Signals and input: clicks reach the app they are fed to.
    click_text(&mut a, "Add");
    click_text(&mut b, "Add");
    click_text(&mut b, "Add");
    a.update();
    b.update();
    assert_eq!((ca.get_clone_untracked(), cb.get_clone_untracked()), (1, 2));
    assert!(find_text(&a, "n = 1").is_some() && find_text(&b, "n = 2").is_some());
    assert!(find_text(&a, "n = 2").is_none(), "no change leaked from the other app");

    // Focus.
    assert!(a.focused().is_some() && b.focused().is_some(), "each app focused its own button");
    a.set_focus(None);
    assert!(a.focused().is_none() && b.focused().is_some());
    assert_eq!(a.in_root(|| hooks::focused().get_untracked()), None);
    assert_eq!(b.in_root(|| hooks::focused().get_untracked()), b.focused());

    // Timers.
    a.in_root(|| {
        timers::set_timeout(Duration::from_secs(3600), || {});
        timers::set_interval(Duration::from_secs(3600), || {});
    });
    assert_eq!((a.in_root(timers::timer_count), b.in_root(timers::timer_count)), (2, 0));
    assert!(a.next_timer_in(std::time::Instant::now()).is_some() && b.next_timer_in(std::time::Instant::now()).is_none());

    // Overlays (the Escape stack).
    let closed = Rc::new(Cell::new(0));
    let c = closed.clone();
    a.in_root(|| overlay::register(true, move || c.set(c.get() + 1)));
    assert_eq!((a.in_root(overlay::depth), b.in_root(overlay::depth)), (1, 0));
    b.feed(b"\x1b");
    assert_eq!(closed.get(), 0, "Escape in B does not close A's overlay");

    // Fonts.
    a.in_root(|| fonts::register_font(7, mono(20.0)));
    assert_eq!(a.in_root(|| fonts::get_font(7).family), "monospace");
    assert_eq!(b.in_root(|| fonts::get_font(7).family), "sans-serif", "B still has the default font for id 7");

    // Terminal dimensions.
    a.set_cell_size(8.0, 16.0);
    b.set_cell_size(10.0, 10.0);
    let dims = |x: &App| x.in_root(|| hooks::use_terminal_dimensions().get_untracked());
    assert_eq!((dims(&a).cols, dims(&a).rows), (50, 12));
    assert_eq!((dims(&b).cols, dims(&b).rows), (30, 10));

    // Background tasks: the result is delivered to the app that spawned it.
    a.in_root(|| tasks::spawn(|| 5u32, move |v| ca.set(ca.get_untracked() + v)));
    assert_eq!((a.in_root(tasks::active), b.in_root(tasks::active)), (1, 0));
    assert!(a.in_root(|| tasks::wait_idle(5000)));
    assert_eq!((ca.get_clone_untracked(), cb.get_clone_untracked()), (6, 2));
    assert!(a.tasks_wake_fd() >= 0 && b.tasks_wake_fd() < 0, "each app has its own wake pipe, made on its first task");

    // Host requests (clipboard, title) and quit.
    a.in_root(|| host::copy_to_clipboard("from a"));
    assert!(b.in_root(host::take).is_empty());
    assert!(!a.in_root(host::take).is_empty(), "A's own request is still queued");
    a.in_root(host::request_quit);
    assert!(a.quit_requested() && !b.quit_requested());

    // Theme.
    let dark = b.in_root(|| theme::now().background);
    a.in_root(|| theme::set_theme(Theme::light()));
    assert_ne!(a.in_root(|| theme::now().background), dark);
    assert_eq!(b.in_root(|| theme::now().background), dark, "B kept its theme");

    // Error reporters.
    let reports = Rc::new(Cell::new(0));
    let r = reports.clone();
    a.in_root(|| error::set_reporter(move |_| r.set(r.get() + 1)));
    let _b2 = app(200, 100, || error::error_boundary(|| Err::<vexart_rs::El, _>("fails"), |_, _| text("fallback")));
    assert_eq!(reports.get(), 0, "an error in another app does not reach A's reporter");
}

/// Build two apps, change state in both, drop them in `order`, and check the survivor still works and
/// that a new app starts from a clean slate.
fn drop_in_order(first_a: bool) {
    let (mut a, ca) = counter(400, 200);
    let (mut b, cb) = counter(300, 100);
    a.update();
    b.update();
    a.in_root(|| {
        timers::set_interval(Duration::from_secs(3600), || {});
        overlay::register(true, || {});
        fonts::register_font(3, mono(11.0));
        theme::set_theme(Theme::light());
        host::copy_to_clipboard("x");
    });
    b.in_root(|| timers::set_interval(Duration::from_secs(3600), || {}));
    click_text(&mut a, "Add");
    click_text(&mut b, "Add");
    a.in_root(|| tasks::spawn(|| 1u32, |_| {}));
    assert!(a.in_root(|| tasks::wait_idle(5000)));

    let survivor = if first_a {
        drop(a);
        assert!(!ca.is_alive(), "A's signals went with it");
        b
    } else {
        drop(b);
        assert!(!cb.is_alive());
        a
    };
    let mut survivor = survivor;
    click_text(&mut survivor, "Add");
    survivor.update();
    assert!(find_text(&survivor, "n = 2").is_some(), "the survivor keeps working");
    assert_eq!(survivor.in_root(timers::timer_count), 1, "the survivor still has its own timer");

    // A new app after both are gone (or one): nothing is inherited.
    let (mut c, cc) = counter(200, 100);
    c.update();
    assert_eq!((c.in_root(timers::timer_count), c.in_root(overlay::depth)), (0, 0));
    assert_eq!(c.in_root(|| fonts::get_font(3).family), "sans-serif");
    assert_eq!(c.in_root(|| theme::now().background), Theme::dark().background);
    assert!(c.in_root(host::take).is_empty() && !c.quit_requested());
    click_text(&mut c, "Add");
    assert_eq!(cc.get_clone_untracked(), 1);
}

#[test]
fn apps_can_be_dropped_in_either_order() {
    drop_in_order(true);
    drop_in_order(false);
}

#[test]
fn entry_points_nest_and_restore_the_previous_context() {
    let (b, cb) = counter(300, 100);
    let b = Rc::new(RefCell::new(b));
    let (b2, seen) = (b.clone(), Rc::new(Cell::new(0usize)));
    let seen2 = seen.clone();
    let mut a = app(400, 200, move || {
        boxed().child(button("Cross", move || {
            // Inside A's handler: drive B (a nested entry point), then use A's own API again.
            click_text(&mut b2.borrow_mut(), "Add");
            b2.borrow().in_root(|| timers::set_timeout(Duration::from_secs(3600), || {}));
            timers::set_timeout(Duration::from_secs(3600), || {});
            seen2.set(timers::timer_count());
        }))
    });
    a.update();
    b.borrow_mut().update();
    click_text(&mut a, "Cross");
    assert_eq!(cb.get_clone_untracked(), 1, "B was driven from A's handler");
    assert_eq!(seen.get(), 1, "back in A, the API reads A's context again (one timer, not B's)");
    assert_eq!((a.in_root(timers::timer_count), b.borrow().in_root(timers::timer_count)), (1, 1));
}

#[test]
fn what_outlives_an_app_fails_in_a_defined_way() {
    let (a, ca) = counter(400, 200);
    let id = a.in_root(|| timers::set_timeout(Duration::from_secs(3600), || {}));
    drop(a);

    // A signal of a dropped app is disposed: reading or writing it panics with the runtime's message.
    assert!(!ca.is_alive());
    let err = catch_unwind(AssertUnwindSafe(|| ca.get_untracked())).unwrap_err();
    assert!(message(err).contains("signal was disposed"));
    let err = catch_unwind(AssertUnwindSafe(|| ca.set(1))).unwrap_err();
    assert!(message(err).contains("signal was disposed"));

    // The component API outside any app entry point panics with a message that says what to do.
    let err = catch_unwind(|| timers::set_timeout(Duration::from_secs(1), || {})).unwrap_err();
    let text = message(err);
    assert!(text.contains("no App is current") && text.contains("App::in_root"), "{text}");
    assert!(catch_unwind(host::take).is_err());
    assert!(catch_unwind(theme::now).is_err());

    // A timer id of the dropped app is plain data: cancelling it in another app is a no-op.
    let (b, _) = counter(100, 100);
    b.in_root(|| timers::clear_timer(id));
    assert_eq!(b.in_root(timers::timer_count), 0);
}

#[test]
fn a_panic_inside_an_entry_point_restores_the_context() {
    let (mut a, _) = counter(400, 200);
    let (b, _) = counter(300, 100);
    let err = catch_unwind(AssertUnwindSafe(|| a.in_root(|| panic!("boom")))).unwrap_err();
    assert_eq!(message(err), "boom");
    // No context is left installed by the unwound entry point...
    assert!(catch_unwind(timers::timer_count).is_err());
    // ...and both apps work.
    click_text(&mut a, "Add");
    assert_eq!((a.in_root(timers::timer_count), b.in_root(timers::timer_count)), (0, 0));
}
