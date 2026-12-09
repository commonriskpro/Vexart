//! One overlay stack: Escape reaches only the top overlay (dialog, popover, menus, tooltip),
//! focus returns to the trigger, and the stack is empty once everything closed.

mod common;

use common::{app, click};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;
use vexart_rs::headless::inputs::SelectOption;
use vexart_rs::headless::overlays::{self as h, DialogOpts};
use vexart_rs::overlay;
use vexart_rs::reactive::{create_signal, Signal};
use vexart_rs::style::*;
use vexart_rs::styled::*;
use vexart_rs::{boxed, text, App, NodeId};

type Slot<T> = Rc<Cell<Option<Signal<T>>>>;

fn slot<T: Copy + 'static>() -> Slot<T> {
    Rc::new(Cell::new(None))
}

const ESC: &[u8] = b"\x1b";

fn settle(a: &mut App) {
    a.update();
    a.update();
}

fn find_text(a: &App, needle: &str) -> Option<NodeId> {
    let mut stack = vec![a.tree().root()?];
    while let Some(n) = stack.pop() {
        if a.tree().node(n)?.text == needle {
            return Some(n);
        }
        stack.extend(a.tree().children(n));
    }
    None
}

fn rect_center(a: &App, n: NodeId) -> (u32, u32) {
    let r = a.tree().abs_rect(n).expect("laid out");
    ((r[0] + r[2] / 2.0) as u32, (r[1] + r[3] / 2.0) as u32)
}

#[test]
fn test_escape_closes_a_popover_and_keeps_focus_on_its_trigger() {
    let open = slot::<bool>();
    let o2 = open.clone();
    let mut a = app(400, 300, move || {
        let s = create_signal(false);
        o2.set(Some(s));
        boxed().column().child(popover(s, button("Open"), || text("panel body")))
    });
    a.update();
    let o = open.get().unwrap();
    click(&mut a, 20, 18);
    settle(&mut a);
    assert!(o.get_untracked(), "the trigger press opens");
    assert_eq!(overlay::depth(), 1);
    let trigger = a.focused().expect("the press focused the trigger");
    a.feed(ESC);
    settle(&mut a);
    assert!(!o.get_untracked(), "Escape closes the popover");
    assert_eq!(a.focused(), Some(trigger), "focus stays on the trigger");
    assert_eq!(overlay::depth(), 0, "the stack released the popover");
}

#[test]
fn test_escape_with_nothing_open_still_blurs() {
    let mut a = app(200, 100, || boxed().column().child(button("A")));
    a.update();
    a.feed(b"\t");
    assert!(a.focused().is_some());
    a.feed(ESC);
    assert!(a.focused().is_none(), "no overlay: Escape blurs as before");
}

#[test]
fn test_escape_closes_only_the_top_overlay_popover_over_dialog() {
    let (dopen, popen) = (slot::<bool>(), slot::<bool>());
    let (d2, p2) = (dopen.clone(), popen.clone());
    let mut a = app(500, 400, move || {
        let (d, p) = (create_signal(false), create_signal(false));
        d2.set(Some(d));
        p2.set(Some(p));
        boxed().column().children((
            button("Behind"),
            dialog(d, move || boxed().column().gap(8.0).children((dialog_title("Title"), popover(p, button("Pop"), || text("pop body"))))),
        ))
    });
    a.update();
    let (d, p) = (dopen.get().unwrap(), popen.get().unwrap());
    a.feed(b"\t");
    let behind = a.focused().unwrap();
    d.set(true);
    settle(&mut a);
    let pop_btn = find_text(&a, "Pop").expect("popover trigger label");
    let (x, y) = rect_center(&a, pop_btn);
    click(&mut a, x, y);
    settle(&mut a);
    assert!(p.get_untracked(), "popover opened inside the dialog");
    assert_eq!(overlay::depth(), 2);
    a.feed(ESC);
    settle(&mut a);
    assert!(!p.get_untracked(), "first Escape closes the popover");
    assert!(d.get_untracked(), "the dialog beneath stays open");
    a.feed(ESC);
    settle(&mut a);
    assert!(!d.get_untracked(), "second Escape closes the dialog");
    assert_eq!(a.focused(), Some(behind), "focus returned to the dialog's trigger");
    assert_eq!(overlay::depth(), 0);
}

#[test]
fn test_a_dialog_that_ignores_escape_still_shields_the_overlay_below() {
    let (popen, dopen) = (slot::<bool>(), slot::<bool>());
    let (p2, d2) = (popen.clone(), dopen.clone());
    let mut a = app(500, 400, move || {
        let (p, d) = (create_signal(false), create_signal(false));
        p2.set(Some(p));
        d2.set(Some(d));
        boxed().column().children((
            popover(p, button("Pop"), || text("pop body")),
            h::dialog(
                d,
                DialogOpts { backdrop: Rc::new(|| rgba(0x000000b8)), blur: 0.0, close_on_backdrop: false, close_on_escape: false },
                || boxed().child(button("Modal")),
            ),
        ))
    });
    a.update();
    let (p, d) = (popen.get().unwrap(), dopen.get().unwrap());
    p.set(true);
    settle(&mut a);
    d.set(true);
    settle(&mut a);
    a.feed(ESC);
    settle(&mut a);
    assert!(d.get_untracked(), "close_on_escape(false) keeps the dialog");
    assert!(p.get_untracked(), "and nothing beneath the modal reacts to Escape");
    d.set(false);
    settle(&mut a);
    a.feed(ESC);
    settle(&mut a);
    assert!(!p.get_untracked(), "with the dialog gone the popover is the top overlay");
}

#[test]
fn test_trap_focus_popover_cycles_tab_inside_and_returns_focus_to_the_trigger() {
    let open = slot::<bool>();
    let o2 = open.clone();
    let mut a = app(500, 300, move || {
        let s = create_signal(false);
        o2.set(Some(s));
        boxed()
            .column()
            .children((button("Before"), popover(s, button("Trigger"), || boxed().column().children((button("One"), button("Two")))).trap_focus()))
    });
    a.update();
    let o = open.get().unwrap();
    let trigger_label = find_text(&a, "Trigger").unwrap();
    let (x, y) = rect_center(&a, trigger_label);
    click(&mut a, x, y);
    let trigger = a.focused().expect("the press focused the trigger");
    settle(&mut a);
    assert!(o.get_untracked());
    // The trap pushed focus into the panel.
    let first = a.focused().expect("focus moved into the panel");
    assert_ne!(first, trigger, "focus is inside the panel");
    let mut seen = vec![first];
    for _ in 0..4 {
        a.feed(b"\t");
        seen.push(a.focused().unwrap());
    }
    assert!(!seen.contains(&trigger), "Tab never leaves the panel: {seen:?}");
    assert!(seen.iter().collect::<std::collections::HashSet<_>>().len() == 2, "it cycles between the two buttons");
    a.feed(ESC);
    settle(&mut a);
    assert!(!o.get_untracked());
    assert_eq!(a.focused(), Some(trigger), "closing releases the trap back to the trigger");
}

#[test]
fn test_focus_inside_a_menu_panel_returns_to_the_trigger_when_it_closes() {
    let open = slot::<bool>();
    let o2 = open.clone();
    let mut a = app(500, 300, move || {
        let s = create_signal(false);
        o2.set(Some(s));
        boxed().column().child(popover(s, button("Trigger"), || boxed().child(button("Inside"))))
    });
    a.update();
    let o = open.get().unwrap();
    let t = find_text(&a, "Trigger").unwrap();
    let (x, y) = rect_center(&a, t);
    click(&mut a, x, y);
    settle(&mut a);
    let trigger = a.focused().unwrap();
    let inside = find_text(&a, "Inside").unwrap();
    let (ix, iy) = rect_center(&a, inside);
    click(&mut a, ix, iy);
    settle(&mut a);
    assert_ne!(a.focused(), Some(trigger), "clicking inside moved focus into the panel");
    a.feed(ESC);
    settle(&mut a);
    assert!(!o.get_untracked());
    assert_eq!(a.focused(), Some(trigger), "the destroyed panel handed focus back to the trigger");
}

#[test]
fn test_select_inside_a_dialog_closes_before_the_dialog() {
    let (dopen, val) = (slot::<bool>(), Rc::new(RefCell::new(None::<Signal<String>>)));
    let (d2, v2) = (dopen.clone(), val.clone());
    let mut a = app(500, 400, move || {
        let (d, v) = (create_signal(false), create_signal("a".to_owned()));
        d2.set(Some(d));
        *v2.borrow_mut() = Some(v);
        let opts = vec![SelectOption { value: "a".into(), label: "Alpha".into(), disabled: false }, SelectOption { value: "b".into(), label: "Beta".into(), disabled: false }];
        boxed().column().child(dialog(d, move || boxed().column().child(select(v, opts.clone()).build())))
    });
    a.update();
    let d = dopen.get().unwrap();
    d.set(true);
    settle(&mut a);
    assert_eq!(overlay::depth(), 1);
    // Focus is on the select trigger (first focusable of the dialog scope); Enter opens it.
    a.feed(b"\r");
    settle(&mut a);
    assert_eq!(overlay::depth(), 2, "dialog + select list");
    a.feed(ESC);
    settle(&mut a);
    assert_eq!(overlay::depth(), 1, "Escape closed the select only");
    assert!(d.get_untracked());
    a.feed(ESC);
    settle(&mut a);
    assert!(!d.get_untracked());
    assert_eq!(overlay::depth(), 0);
}

#[test]
fn test_escape_hides_a_shown_tooltip_before_anything_else() {
    let dopen = slot::<bool>();
    let d2 = dopen.clone();
    let mut a = app(500, 400, move || {
        let d = create_signal(true);
        d2.set(Some(d));
        boxed().column().child(dialog(d, || boxed().column().child(tooltip(button("Hover me"), "tip").delay(Duration::ZERO).build())))
    });
    settle(&mut a);
    let d = dopen.get().unwrap();
    let b = find_text(&a, "Hover me").unwrap();
    let (x, y) = rect_center(&a, b);
    a.feed(&common::sgr(35, x, y, true)); // motion without a button
    for _ in 0..40 {
        a.in_root(|| vexart_rs::timers::run_due(std::time::Instant::now()));
        settle(&mut a);
        if overlay::depth() == 2 {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(overlay::depth(), 2, "dialog + tooltip");
    a.feed(ESC);
    settle(&mut a);
    assert_eq!(overlay::depth(), 1, "the tooltip went first");
    assert!(d.get_untracked(), "the dialog stays");
}
