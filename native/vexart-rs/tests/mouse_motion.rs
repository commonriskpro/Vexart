//! Pointer motion without a drag: `on_mouse_move`, `on_mouse_over`, `on_mouse_out`, next to the
//! path-based `on_enter` / `on_leave`.

mod common;

use common::{app, sgr};
use std::cell::RefCell;
use std::rc::Rc;
use vexart_rs::style::*;
use vexart_rs::{boxed, EventKind};

type Log = Rc<RefCell<Vec<String>>>;

fn note(log: &Log, name: &'static str) -> impl Fn(&mut vexart_rs::Event<'_>) + 'static {
    let log = log.clone();
    move |e| {
        let at = match e.kind {
            EventKind::Move { x, y } => format!("{name}@{x},{y}"),
            _ => name.to_owned(),
        };
        log.borrow_mut().push(at);
    }
}

/// Two 100x100 boxes side by side inside a parent, 200x100 frame.
fn two_boxes(log: &Log) -> vexart_rs::App {
    let l = log.clone();
    app(200, 100, move || {
        let (lp, la, lb) = (l.clone(), l.clone(), l.clone());
        boxed()
            .row()
            .width(px(200.0))
            .height(px(100.0))
            .on_mouse_move(note(&lp, "parent.move"))
            .on_mouse_over(note(&lp, "parent.over"))
            .on_mouse_out(note(&lp, "parent.out"))
            .on_enter(note(&lp, "parent.enter"))
            .on_leave(note(&lp, "parent.leave"))
            .children((
                boxed().width(px(100.0)).height(px(100.0)).on_mouse_move(note(&la, "a.move")).on_mouse_over(note(&la, "a.over")).on_mouse_out(note(&la, "a.out")),
                boxed().width(px(100.0)).height(px(100.0)).on_mouse_over(note(&lb, "b.over")).on_mouse_out(note(&lb, "b.out")),
            ))
    })
}

fn motion(a: &mut vexart_rs::App, x: u32, y: u32) {
    a.feed(&sgr(35, x, y, true));
}

#[test]
fn test_move_fires_for_every_motion_on_the_deepest_node_and_bubbles() {
    let log: Log = Rc::default();
    let mut a = two_boxes(&log);
    a.update();
    motion(&mut a, 10, 10);
    motion(&mut a, 20, 12);
    let got = log.borrow().clone();
    assert_eq!(
        got,
        ["a.over", "parent.over", "parent.enter", "a.move@10,10", "parent.move@10,10", "a.move@20,12", "parent.move@20,12"],
        "over bubbles from the box, enter fires on the parent once, then one move per report: {got:?}"
    );
}

#[test]
fn test_crossing_between_children_fires_out_and_over_but_not_leave_or_enter() {
    let log: Log = Rc::default();
    let mut a = two_boxes(&log);
    a.update();
    motion(&mut a, 10, 10);
    log.borrow_mut().clear();
    motion(&mut a, 150, 10);
    let got = log.borrow().clone();
    assert_eq!(got, ["a.out", "parent.out", "b.over", "parent.over", "parent.move@150,10"], "DOM order, then the move; no parent enter/leave: {got:?}");
}

#[test]
fn test_leaving_the_frame_content_fires_out_then_leave() {
    let log: Log = Rc::default();
    let l = log.clone();
    let mut a = app(200, 100, move || {
        let (a, b) = (l.clone(), l.clone());
        boxed().column().child(boxed().width(px(50.0)).height(px(50.0)).on_mouse_out(note(&a, "box.out")).on_leave(note(&b, "box.leave")))
    });
    a.update();
    motion(&mut a, 10, 10);
    motion(&mut a, 150, 90);
    assert_eq!(*log.borrow(), ["box.out", "box.leave"]);
}

#[test]
fn test_stop_propagation_keeps_the_parent_from_seeing_the_move() {
    let log: Log = Rc::default();
    let l = log.clone();
    let mut a = app(200, 100, move || {
        let (p, c) = (l.clone(), l.clone());
        boxed()
            .width(px(200.0))
            .height(px(100.0))
            .on_mouse_move(note(&p, "parent.move"))
            .child(boxed().width(px(100.0)).height(px(100.0)).on_mouse_move(move |e| {
                note(&c, "child.move")(e);
                e.stop_propagation();
            }))
    });
    a.update();
    motion(&mut a, 10, 10);
    assert_eq!(*log.borrow(), ["child.move@10,10"]);
}

#[test]
fn test_a_held_button_still_reports_motion_but_a_captured_pointer_reports_drag() {
    let log: Log = Rc::default();
    let l = log.clone();
    let mut a = app(200, 100, move || {
        let (m, d) = (l.clone(), l.clone());
        boxed()
            .width(px(200.0))
            .height(px(100.0))
            .on_mouse_move(note(&m, "move"))
            .child(boxed().width(px(100.0)).height(px(100.0)).on_drag(note(&d, "drag")).on_mouse_down(|e| {
                // Capture only for the right button, so the left press below is a plain hold.
                if let EventKind::MouseDown { button: vexart_rs::events::Button::Right, .. } = e.kind {
                    e.capture_pointer();
                }
            }))
    });
    a.update();
    a.feed(&sgr(0, 10, 10, true)); // left button down
    a.feed(&sgr(32, 20, 20, true)); // motion with the left button held
    assert_eq!(*log.borrow(), ["move@20,20"], "motion with a button held and no capture is a move");
    a.feed(&sgr(0, 20, 20, false));
    log.borrow_mut().clear();
    a.feed(&sgr(2, 30, 30, true)); // right button down: captures
    a.feed(&sgr(34, 40, 40, true));
    assert_eq!(*log.borrow(), ["drag"], "under capture the node gets drag, not move");
}

#[test]
fn test_a_removed_node_stops_receiving_motion() {
    let log: Log = Rc::default();
    let l = log.clone();
    let mut a = app(200, 100, move || {
        let c = l.clone();
        boxed().width(px(200.0)).height(px(100.0)).child(boxed().width(px(100.0)).height(px(100.0)).on_mouse_move(note(&c, "move")))
    });
    a.update();
    let child = a.tree().children(common::scene_root(&a)).next().unwrap();
    motion(&mut a, 10, 10);
    assert_eq!(log.borrow().len(), 1);
    a.tree_mut().remove(child);
    a.update();
    motion(&mut a, 11, 11);
    motion(&mut a, 12, 12);
    assert_eq!(log.borrow().len(), 1, "no handler runs for a removed node");
}
