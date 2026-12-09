//! Pointer capture, scrollbar thumb drag and track click.

mod common;

use common::{app, scene_root, sgr};
use std::cell::RefCell;
use std::rc::Rc;
use vexart_rs::style::*;
use vexart_rs::{boxed, EventKind};

#[test]
fn test_captured_pointer_gets_drag_events_outside_the_node_and_the_release() {
    let log: Rc<RefCell<Vec<String>>> = Rc::default();
    let l = log.clone();
    let mut a = app(200, 100, move || {
        let (d, u) = (l.clone(), l.clone());
        boxed().row().children((
            boxed()
                .width(px(50.0))
                .height(px(50.0))
                .on_mouse_down(|e| e.capture_pointer())
                .on_drag(move |e| {
                    if let EventKind::Drag { x, y } = e.kind {
                        d.borrow_mut().push(format!("drag {x} {y}"));
                    }
                })
                .on_mouse_up(move |_| u.borrow_mut().push("up".into())),
            boxed().grow(1.0),
        ))
    });
    a.update();
    a.feed(&sgr(0, 10, 10, true));
    a.feed(&sgr(32, 120, 80, true));
    a.feed(&sgr(32, 150, 90, true));
    a.feed(&sgr(0, 150, 90, false));
    a.feed(&sgr(32, 160, 95, true));
    assert_eq!(*log.borrow(), ["drag 120 80", "drag 150 90", "up"], "after the release moves are plain hovers");
}

#[test]
fn test_scrollbar_thumb_drag_and_track_click_scroll_the_box() {
    let mut a = app(100, 100, || {
        boxed().column().width(px(100.0)).height(px(100.0)).scroll_y().scrollbar(rgba(0xffffff80)).child(boxed().height(px(400.0)).shrink(0.0).stretch())
    });
    a.update();
    let sc = scene_root(&a);
    // Thumb: view 100, max 300 -> thumb 25px at the top of the right edge.
    a.feed(&sgr(0, 97, 10, true));
    a.feed(&sgr(32, 97, 40, true));
    a.feed(&sgr(0, 97, 40, false));
    let moved = a.tree().scroll_offset(sc)[1];
    assert!(moved > 100.0, "dragging the thumb 30px of a 75px track scrolls ~120px: {moved}");
    // Track click below the thumb pages down.
    let before = a.tree().scroll_offset(sc)[1];
    a.feed(&sgr(0, 97, 95, true));
    a.feed(&sgr(0, 97, 95, false));
    assert!(a.tree().scroll_offset(sc)[1] > before, "track click pages toward the click");
}
