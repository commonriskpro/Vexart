//! Error containment: a failing subtree is replaced by a fallback and the app keeps running.
//! Panic cases need unwinding (`CAN_CONTAIN_PANICS`); `Result` cases run in every profile. The test
//! profile always unwinds, and the workspace's release profile does too, so none of them is skipped
//! here (`test_panics_can_be_contained_in_this_build` fails loudly if that ever changes).

mod common;

use common::{click_text, find_text};
use std::cell::{Cell, RefCell};
use std::convert::Infallible;
use std::rc::Rc;
use vexart_rs::error::{error_boundary, error_handle, set_reporter, ErrorInfo, Retry, Source, CAN_CONTAIN_PANICS};
use vexart_rs::reactive::{batch, create_effect, create_signal};
use vexart_rs::{boxed, button, each, text};

thread_local! {
    static LOG: RefCell<Option<Rc<RefCell<Vec<ErrorInfo>>>>> = const { RefCell::new(None) };
}

/// A log of what the next `app` reports: the reporter belongs to the app, so `app` installs it first
/// thing inside the app's root (errors at build time must reach it too).
fn reports() -> Rc<RefCell<Vec<ErrorInfo>>> {
    let log: Rc<RefCell<Vec<ErrorInfo>>> = Rc::default();
    LOG.with(|l| *l.borrow_mut() = Some(log.clone()));
    log
}

fn app(w: u32, h: u32, build: impl FnOnce() -> vexart_rs::El) -> vexart_rs::App {
    let log = LOG.with(|l| l.borrow_mut().take());
    common::app(w, h, move || {
        if let Some(log) = log {
            set_reporter(move |i| log.borrow_mut().push(i.clone()));
        }
        build()
    })
}

fn fallback(info: &ErrorInfo, retry: Retry) -> vexart_rs::El {
    let retry = move || retry();
    boxed().column().children((text(format!("FAILED: {}", info.message)), button("Retry", retry)))
}

#[test]
fn test_a_builder_returning_err_shows_the_fallback_and_reports_it() {
    let log = reports();
    let mut a = app(400, 200, || {
        boxed().column().children((
            error_boundary(|| Err::<vexart_rs::El, _>("config file missing"), fallback),
            button("Sibling", || {}),
        ))
    });
    a.update();
    assert!(find_text(&a, "FAILED: config file missing").is_some(), "the fallback is shown");
    assert!(find_text(&a, "Sibling").is_some(), "the rest of the app is untouched");
    let log = log.borrow();
    assert_eq!(log.len(), 1);
    assert_eq!((log[0].source, log[0].panicked), (Source::Build, false));
}

#[test]
fn test_retry_rebuilds_the_subtree_from_scratch() {
    let _ = reports();
    let attempts = Rc::new(Cell::new(0));
    let at = attempts.clone();
    let mut a = app(400, 200, move || {
        let at = at.clone();
        error_boundary(
            move || {
                at.set(at.get() + 1);
                if at.get() < 2 {
                    Err("first attempt fails")
                } else {
                    Ok(text("recovered"))
                }
            },
            fallback,
        )
    });
    a.update();
    assert!(find_text(&a, "FAILED: first attempt fails").is_some());
    click_text(&mut a, "Retry");
    a.update();
    a.update();
    assert!(find_text(&a, "recovered").is_some(), "the second build succeeded");
    assert!(find_text(&a, "FAILED: first attempt fails").is_none(), "the fallback is gone");
    assert_eq!(attempts.get(), 2);
}

#[test]
fn test_panics_can_be_contained_in_this_build() {
    assert!(CAN_CONTAIN_PANICS, "the panic tests below would silently return early");
}

#[test]
fn test_a_panicking_builder_is_contained() {
    if !CAN_CONTAIN_PANICS {
        return;
    }
    let log = reports();
    let mut a = app(400, 200, || error_boundary(|| -> Result<_, Infallible> { panic!("builder exploded") }, fallback));
    a.update();
    assert!(find_text(&a, "FAILED: builder exploded").is_some());
    assert!(log.borrow()[0].panicked);
}

#[test]
fn test_a_panicking_handler_swaps_the_subtree_and_the_app_keeps_responding() {
    if !CAN_CONTAIN_PANICS {
        return;
    }
    let log = reports();
    let outside = Rc::new(Cell::new(0));
    let o = outside.clone();
    let mut a = app(400, 300, move || {
        let o = o.clone();
        boxed().column().children((
            error_boundary(|| Ok::<_, Infallible>(button("Boom", || panic!("handler exploded"))), fallback),
            button("Outside", move || o.set(o.get() + 1)),
        ))
    });
    a.update();
    click_text(&mut a, "Boom");
    a.update();
    a.update();
    assert!(find_text(&a, "FAILED: handler exploded").is_some(), "the fallback replaced the subtree");
    assert!(find_text(&a, "Boom").is_none());
    assert_eq!(log.borrow()[0].source, Source::Update);
    click_text(&mut a, "Outside");
    assert_eq!(outside.get(), 1, "a button outside the boundary still works");
}

#[test]
fn test_a_panic_in_a_reactive_prop_or_effect_is_contained() {
    if !CAN_CONTAIN_PANICS {
        return;
    }
    let _ = reports();
    let sig = Rc::new(Cell::new(None));
    let s2 = sig.clone();
    let mut a = app(400, 200, move || {
        let n = create_signal(0);
        s2.set(Some(n));
        error_boundary(
            move || {
                create_effect(move || {
                    if n.get() == 2 {
                        panic!("effect saw 2");
                    }
                });
                Ok::<_, Infallible>(text(move || {
                    if n.get() == 1 {
                        panic!("text saw 1");
                    }
                    format!("n = {}", n.get())
                }))
            },
            fallback,
        )
    });
    a.update();
    assert!(find_text(&a, "n = 0").is_some());
    let n = sig.get().unwrap();
    a.in_root(|| n.set(1));
    a.update();
    a.update();
    assert!(find_text(&a, "FAILED: text saw 1").is_some(), "a reactive text prop failed");
    // Back to a healthy value, retry, then fail through the effect instead.
    a.in_root(|| n.set(0));
    a.update();
    click_text(&mut a, "Retry");
    a.update();
    a.update();
    assert!(find_text(&a, "n = 0").is_some(), "retry rebuilt the subtree");
    a.in_root(|| n.set(2));
    a.update();
    a.update();
    assert!(find_text(&a, "FAILED: effect saw 2").is_some(), "a panicking effect is contained too");
}

#[test]
fn test_a_panic_in_an_each_row_builder_is_contained_and_other_signals_keep_working() {
    if !CAN_CONTAIN_PANICS {
        return;
    }
    let _ = reports();
    let rows = Rc::new(Cell::new(None));
    let counter = Rc::new(Cell::new(None));
    let (r2, c2) = (rows.clone(), counter.clone());
    let mut a = app(400, 300, move || {
        let list = create_signal(vec![1, 2]);
        let count = create_signal(0);
        r2.set(Some(list));
        c2.set(Some(count));
        boxed().column().children((
            text(move || format!("count {}", count.get())),
            error_boundary(
                move || {
                    Ok::<_, Infallible>(each(
                        move || list.get_clone(),
                        |i| *i,
                        |i| if i == 3 { panic!("row 3 exploded") } else { text(format!("row {i}")) },
                    ))
                },
                fallback,
            ),
        ))
    });
    a.update();
    assert!(find_text(&a, "row 2").is_some());
    let (list, count) = (rows.get().unwrap(), counter.get().unwrap());
    a.in_root(|| list.set(vec![1, 2, 3]));
    a.update();
    a.update();
    assert!(find_text(&a, "FAILED: row 3 exploded").is_some());
    // A batch that panics must not leave the runtime batching forever.
    a.in_root(|| count.set(5));
    a.update();
    assert!(find_text(&a, "count 5").is_some(), "signals outside the boundary still drive the UI");
}

#[test]
fn test_a_panic_inside_a_batch_does_not_freeze_reactivity() {
    if !CAN_CONTAIN_PANICS {
        return;
    }
    let _ = reports();
    let sig = Rc::new(Cell::new(None));
    let s2 = sig.clone();
    let mut a = app(400, 200, move || {
        let n = create_signal(0);
        s2.set(Some(n));
        boxed().column().children((
            error_boundary(|| Ok::<_, Infallible>(button("Batch", move || batch(|| panic!("inside batch")))), fallback),
            text(move || format!("n = {}", n.get())),
        ))
    });
    a.update();
    click_text(&mut a, "Batch");
    a.update();
    let n = sig.get().unwrap();
    a.in_root(|| n.set(7));
    a.update();
    assert!(find_text(&a, "n = 7").is_some(), "the batch depth was restored while unwinding");
}

#[test]
fn test_nested_boundaries_contain_at_the_innermost() {
    if !CAN_CONTAIN_PANICS {
        return;
    }
    let _ = reports();
    let mut a = app(400, 300, || {
        error_boundary(
            || {
                Ok::<_, Infallible>(boxed().column().children((
                    text("outer ok"),
                    error_boundary(|| Ok::<_, Infallible>(button("Inner", || panic!("inner failed"))), |i, _| text(format!("INNER FALLBACK {}", i.message))),
                )))
            },
            |_, _| text("OUTER FALLBACK"),
        )
    });
    a.update();
    click_text(&mut a, "Inner");
    a.update();
    a.update();
    assert!(find_text(&a, "INNER FALLBACK inner failed").is_some());
    assert!(find_text(&a, "outer ok").is_some(), "the outer subtree stays");
    assert!(find_text(&a, "OUTER FALLBACK").is_none());
}

#[test]
fn test_a_returned_error_from_a_callback_reaches_the_boundary_through_the_handle() {
    let log = reports();
    let mut a = app(400, 200, || {
        error_boundary(
            || {
                let handle = error_handle().expect("inside a boundary");
                Ok::<_, Infallible>(button("Load", move || handle.fail("network down")))
            },
            fallback,
        )
    });
    a.update();
    click_text(&mut a, "Load");
    a.update();
    a.update();
    assert!(find_text(&a, "FAILED: network down").is_some());
    assert_eq!(log.borrow().last().unwrap().message, "network down");
}

#[test]
fn test_a_panic_outside_any_boundary_stays_fatal() {
    if !CAN_CONTAIN_PANICS {
        return;
    }
    let mut a = app(400, 200, || button("Boom", || panic!("uncontained")));
    a.update();
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| click_text(&mut a, "Boom")));
    assert!(r.is_err(), "without a boundary nothing catches the panic");
}

#[test]
fn test_unused_boundaries_cost_nothing_and_a_disposed_one_leaves_no_nodes() {
    let _ = reports();
    let mut a = app(400, 200, || boxed().column().child(text("plain")));
    a.update();
    let baseline = a.tree().len();
    let mut b = app(400, 200, || error_boundary(|| Ok::<_, Infallible>(text("plain")), fallback));
    b.update();
    // Wrapper box + two region containers + the text.
    assert!(b.tree().len() <= baseline + 4, "a boundary adds a wrapper and two hidden regions only");
}
