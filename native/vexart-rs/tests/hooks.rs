//! Engine-level hooks (terminal dimensions, input subscription, keyboard/mouse state, focus,
//! selection), extmarks, code point offsets and the debug helpers.

mod common;

use common::{app, sgr};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use vexart_rs::extmarks::{Extmark, ExtmarkManager};
use vexart_rs::headless::editor::{next_code_point_offset, previous_code_point_offset};
use vexart_rs::hooks::{self, TerminalSize};
use vexart_rs::{boxed, px, text, Input, Key};

#[test]
fn test_terminal_dimensions_follow_resize() {
    let seen: Rc<RefCell<Option<vexart_rs::reactive::ReadSignal<TerminalSize>>>> = Rc::default();
    let s2 = seen.clone();
    let mut a = app(900, 360, move || {
        *s2.borrow_mut() = Some(hooks::use_terminal_dimensions());
        boxed()
    });
    a.set_cell_size(9.0, 18.0);
    let dims = seen.borrow().unwrap();
    assert_eq!(a.in_root(|| dims.get()), TerminalSize { cols: 100, rows: 20, width: 900, height: 360 });
    a.resize(450, 180).unwrap();
    assert_eq!(a.in_root(|| dims.get()), TerminalSize { cols: 50, rows: 10, width: 450, height: 180 });
}

#[test]
fn test_on_input_sees_events_first_and_can_consume() {
    let log = Rc::new(RefCell::new(Vec::new()));
    let (l2, pressed) = (log.clone(), Rc::new(Cell::new(0)));
    let p2 = pressed.clone();
    let mut a = app(100, 100, move || {
        let l = l2.clone();
        hooks::on_input(move |i| {
            if let Input::Key(k) = i {
                l.borrow_mut().push(k.key);
                return k.key == Key::Char('x');
            }
            false
        });
        let p = p2.clone();
        boxed().width(px(50.0)).height(px(50.0)).focusable().on_key(move |_| p.set(p.get() + 1))
    });
    a.update();
    a.feed(b"\t"); // focus the node
    a.feed(b"a");
    a.feed(b"x");
    assert_eq!(*log.borrow(), vec![Key::Tab, Key::Char('a'), Key::Char('x')]);
    assert_eq!(pressed.get(), 2, "Tab and a reached the node; the consumed x did not");
}

#[test]
fn test_keyboard_mouse_state_and_focus_signals() {
    let kb: Rc<RefCell<Option<hooks::Keyboard>>> = Rc::default();
    let mouse: Rc<RefCell<Option<vexart_rs::reactive::ReadSignal<hooks::Pointer>>>> = Rc::default();
    let foc: Rc<RefCell<Option<vexart_rs::reactive::ReadSignal<Option<vexart_rs::NodeId>>>>> = Rc::default();
    let (k2, m2, f2) = (kb.clone(), mouse.clone(), foc.clone());
    let handle: Rc<RefCell<Option<hooks::FocusHandle>>> = Rc::default();
    let h2 = handle.clone();
    let mut a = app(200, 100, move || {
        *k2.borrow_mut() = Some(hooks::use_keyboard());
        *m2.borrow_mut() = Some(hooks::use_mouse());
        *f2.borrow_mut() = Some(hooks::focused());
        let h = hooks::use_focus();
        *h2.borrow_mut() = Some(h.clone());
        h.attach(boxed().width(px(50.0)).height(px(50.0)))
    });
    a.update();
    let (kb, mouse, foc, handle) = (kb.borrow().unwrap(), mouse.borrow().unwrap(), foc.borrow().unwrap(), handle.borrow().clone().unwrap());
    a.feed(b"q");
    assert!(a.in_root(|| kb.pressed(Key::Char('q'))));
    a.feed(&sgr(35, 30, 40, true));
    let p = a.in_root(|| mouse.get());
    assert_eq!((p.x, p.y), (30.0, 40.0));
    assert!(a.in_root(|| foc.get()).is_none());
    a.in_root(|| handle.focus());
    a.update();
    assert!(a.in_root(|| foc.get()).is_some() && a.in_root(|| handle.focused.get()));
    a.in_root(hooks::clear_focus);
    a.update();
    assert!(a.in_root(|| foc.get()).is_none() && !a.in_root(|| handle.focused.get()));
}

#[test]
fn test_selection_state_gives_selected_text() {
    let mut a = app(200, 100, || boxed().child(text("hello world")));
    a.update();
    let node = a.tree().children(common::scene_root(&a)).next().unwrap();
    a.in_root(|| hooks::set_selection(node, 6, 2));
    assert_eq!(a.selected_text(), "llo ");
    a.in_root(hooks::clear_selection);
    assert_eq!(a.selected_text(), "");
}

#[test]
fn test_extmarks_follow_edits() {
    let mut m = ExtmarkManager::new();
    let ty = m.register_type("error");
    assert_eq!(m.register_type("error"), ty);
    assert_eq!(m.type_id("nope"), 0);
    let a = m.create(Extmark { start: 2, end: 6, type_id: ty, ..Extmark::default() });
    let b = m.create(Extmark { start: 10, end: 14, type_id: ty, ..Extmark::default() });
    let ghost = m.create(Extmark { start: 8, end: 8, ghost: true, ..Extmark::default() });
    assert_eq!(m.in_range(0, 7).len(), 1);
    assert_eq!(m.ghost_texts().len(), 1);
    // Insert 3 chars at 8: marks after shift, marks before stay.
    m.adjust_for_edit(8, 8, 11);
    assert_eq!((m.get(a).unwrap().start, m.get(a).unwrap().end), (2, 6));
    assert_eq!((m.get(b).unwrap().start, m.get(b).unwrap().end), (13, 17));
    // Delete 12..18 swallows b entirely: it collapses and is dropped; the ghost survives.
    m.adjust_for_edit(12, 18, 12);
    assert!(m.get(b).is_none());
    assert!(m.get(ghost).is_some());
    assert_eq!(m.all_for_type(ty).len(), 1);
    // An edit overlapping the end of `a` trims it.
    m.adjust_for_edit(4, 8, 4);
    assert_eq!((m.get(a).unwrap().start, m.get(a).unwrap().end), (2, 4));
    assert!(m.remove(a) && !m.remove(a));
    m.clear_type(ty);
    m.clear();
    assert_eq!(m.count(), 0);
}

#[test]
fn test_code_point_offsets() {
    let s = "a\u{e9}\u{1f600}b"; // a, é (2 bytes), emoji (4 bytes), b
    assert_eq!(next_code_point_offset(s, 0), 1);
    assert_eq!(next_code_point_offset(s, 1), 3);
    assert_eq!(next_code_point_offset(s, 3), 7);
    assert_eq!(next_code_point_offset(s, 8), 8);
    assert_eq!(previous_code_point_offset(s, 7), 3);
    assert_eq!(previous_code_point_offset(s, 3), 1);
    assert_eq!(previous_code_point_offset(s, 0), 0);
    // A position inside a code point is moved to its start first.
    assert_eq!(previous_code_point_offset(s, 5), 1);
}

#[test]
fn test_debug_dump_and_flags() {
    let mut a = app(100, 100, || boxed().width(px(40.0)).height(px(20.0)).child(text("hi")));
    a.update();
    let dump = a.debug_dump_tree();
    assert!(dump.contains("\"hi\""), "{dump}");
    assert!(!vexart_rs::debug::is_debug_enabled());
    assert!(vexart_rs::debug::toggle_debug());
    vexart_rs::debug::set_debug(false);
    assert!(!vexart_rs::debug::is_debug_enabled());
    assert_eq!(a.image_cache_stats(), vexart_rs::debug::ImageCacheStats::default());
}
