//! Behaviour of the input components (styled over headless), driven by scripted input bytes.

mod common;

use common::{app, click};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use vexart_rs::headless::editor::Doc;
use vexart_rs::headless::inputs::{ComboOption, RadioOption, SelectOption};
use vexart_rs::reactive::{create_signal, Signal};
use vexart_rs::style::*;
use vexart_rs::styled::{button, checkbox, combobox, input, radio_group, select, slider, switch, textarea, Variant};
use vexart_rs::{boxed, Key, KeyEvent, Mods};

fn slot<T: Copy + 'static>() -> Rc<Cell<Option<Signal<T>>>> {
    Rc::new(Cell::new(None))
}

fn key(k: Key) -> KeyEvent {
    KeyEvent { key: k, mods: Mods::NONE }
}

#[test]
fn test_button_press_by_click_and_keys_and_disabled() {
    let count = Rc::new(Cell::new(0));
    let (c1, c2) = (count.clone(), count.clone());
    let dis = slot::<bool>();
    let d2 = dis.clone();
    let mut a = app(300, 120, move || {
        let d = create_signal(false);
        d2.set(Some(d));
        boxed().column().gap(8.0).children((
            button("One").variant(Variant::Outline).on_press(move || c1.set(c1.get() + 1)),
            button("Two").disabled(d).on_press(move || c2.set(c2.get() + 100)),
        ))
    });
    a.update();
    click(&mut a, 20, 18);
    assert_eq!(count.get(), 1, "click presses");
    a.feed(b"\r");
    assert_eq!(count.get(), 2, "Enter on the focused button presses");
    a.feed(b" ");
    assert_eq!(count.get(), 3, "Space too");
    dis.get().unwrap().set(true);
    a.update();
    click(&mut a, 20, 60);
    assert_eq!(count.get(), 3, "a disabled button ignores presses");
}

#[test]
fn test_checkbox_and_switch_toggle_by_click_and_space() {
    let (cs, ss) = (slot::<bool>(), slot::<bool>());
    let (c2, s2) = (cs.clone(), ss.clone());
    let mut a = app(300, 120, move || {
        let (c, s) = (create_signal(false), create_signal(true));
        c2.set(Some(c));
        s2.set(Some(s));
        boxed().column().gap(8.0).children((checkbox(c).label("Accept"), switch(s).label("Wifi")))
    });
    a.update();
    let (c, s) = (cs.get().unwrap(), ss.get().unwrap());
    click(&mut a, 8, 8);
    assert!(c.get_untracked());
    a.feed(b" ");
    assert!(!c.get_untracked(), "Space toggles back");
    a.feed(b"\t");
    a.feed(b" ");
    assert!(!s.get_untracked(), "Tab moves to the switch, Space flips it");
}

#[test]
fn test_radio_group_arrows_select_and_skip_disabled() {
    let v = Rc::new(RefCell::new(None::<Signal<String>>));
    let v2 = v.clone();
    let mut a = app(300, 200, move || {
        let s = create_signal("a".to_owned());
        *v2.borrow_mut() = Some(s);
        let mut opts = vec![RadioOption::new("a", "Alpha"), RadioOption::new("b", "Beta"), RadioOption::new("c", "Gamma")];
        opts[1].disabled = true;
        boxed().column().child(radio_group(s, opts))
    });
    a.update();
    let s = v.borrow().unwrap();
    a.feed(b"\t");
    a.feed(b"\x1b[B");
    assert_eq!(s.get_clone_untracked(), "c", "Down skips the disabled option");
    a.feed(b"\x1b[B");
    assert_eq!(s.get_clone_untracked(), "a", "and wraps");
    a.feed(b"\x1b[D");
    assert_eq!(s.get_clone_untracked(), "c");
}

#[test]
fn test_slider_keys_clamp_and_drag_sets_value_from_pointer() {
    let v = slot::<f32>();
    let v2 = v.clone();
    let mut a = app(400, 80, move || {
        let s = create_signal(50.0f32);
        v2.set(Some(s));
        boxed().column().padding(0.0).child(slider(s).width(200.0).show_value(false).step(5.0))
    });
    a.update();
    let s = v.get().unwrap();
    a.feed(b"\t");
    a.feed(b"\x1b[C");
    assert_eq!(s.get_untracked(), 55.0);
    a.feed(b"\x1b[5~");
    assert_eq!(s.get_untracked(), 100.0, "PageUp moves ten steps and clamps");
    a.feed(b"\x1b[H");
    assert_eq!(s.get_untracked(), 0.0, "Home");
    // Press at the middle of the 200px track, drag to the right end.
    a.feed(&common::sgr(0, 100, 3, true));
    let mid = s.get_untracked();
    assert!((mid - 50.0).abs() <= 5.0, "pressing the middle sets about 50: {mid}");
    a.feed(&common::sgr(32, 260, 3, true));
    assert_eq!(s.get_untracked(), 100.0, "dragging beyond the end clamps");
    a.feed(&common::sgr(0, 260, 3, false));
}

#[test]
fn test_editor_document_selection_words_undo_keys() {
    let mut d = Doc::new("hello world");
    d.key(KeyEvent { key: Key::Left, mods: Mods { shift: true, ..Mods::NONE } }, false);
    d.key(KeyEvent { key: Key::Left, mods: Mods { shift: true, ..Mods::NONE } }, false);
    assert_eq!(d.selected_text(), "ld");
    d.key(key(Key::Backspace), false);
    assert_eq!(d.text, "hello wor");
    d.key(KeyEvent { key: Key::Backspace, mods: Mods { alt: true, ..Mods::NONE } }, false);
    assert_eq!(d.text, "hello ", "alt+backspace deletes a word");
    let mut m = Doc::new("ab\ncde\nf");
    m.cursor = 5; // after "cd" ... line 1 col 2
    m.key(key(Key::Up), true);
    assert_eq!(m.line_col(m.cursor), (0, 2));
    m.key(key(Key::Down), true);
    m.key(key(Key::Down), true);
    assert_eq!(m.line_col(m.cursor), (2, 1), "column clamps to the shorter line");
    assert!(!m.key(key(Key::Down), true).handled, "Down on the last line bubbles");
}

#[test]
fn test_input_types_edits_selects_undoes_and_submits() {
    let v = Rc::new(RefCell::new(None::<Signal<String>>));
    let sub = Rc::new(RefCell::new(String::new()));
    let (v2, s2) = (v.clone(), sub.clone());
    let mut a = app(300, 100, move || {
        let s = create_signal(String::new());
        *v2.borrow_mut() = Some(s);
        let s3 = s2.clone();
        boxed().column().child(input(s).placeholder("Type").on_submit(move |t| *s3.borrow_mut() = t).width(px(200.0)))
    });
    a.update();
    let s = v.borrow().unwrap();
    click(&mut a, 30, 15);
    a.feed(b"hello world");
    assert_eq!(s.get_clone_untracked(), "hello world");
    a.feed(b"\x1b[1;2D\x1b[1;2D\x1b[1;2D\x1b[1;2D\x1b[1;2D");
    a.feed(b"\x7f");
    assert_eq!(s.get_clone_untracked(), "hello ", "shift+left x5 selects 'world', backspace removes it");
    a.feed(b"\x1a");
    assert_eq!(s.get_clone_untracked(), "hello world", "Ctrl+Z undoes the deletion");
    a.feed(b"\x1a");
    assert_eq!(s.get_clone_untracked(), "", "and the typing run is one undo step");
    a.feed(b"\x19");
    assert_eq!(s.get_clone_untracked(), "hello world", "Ctrl+Y redoes");
    a.feed(b"\r");
    assert_eq!(*sub.borrow(), "hello world", "Enter submits");
}

#[test]
fn test_input_copy_goes_to_the_clipboard_sequence() {
    let mut a = app(300, 100, || boxed().column().child(input("abc").width(px(200.0))));
    a.update();
    a.in_root(vexart_rs::host::take);
    click(&mut a, 30, 15);
    a.feed(b"\x1b[97;9u"); // meta+a: select all
    a.feed(b"\x03"); // ctrl+c
    let out = String::from_utf8(a.in_root(vexart_rs::host::take)).unwrap();
    assert!(out.contains("]52;c;YWJj"), "OSC 52 with base64('abc'): {out:?}");
}

#[test]
fn test_textarea_newlines_vertical_movement_and_paste() {
    let v = Rc::new(RefCell::new(None::<Signal<String>>));
    let v2 = v.clone();
    let mut a = app(300, 200, move || {
        let s = create_signal(String::new());
        *v2.borrow_mut() = Some(s);
        boxed().column().child(textarea(s).size(px(250.0), px(100.0)))
    });
    a.update();
    let s = v.borrow().unwrap();
    click(&mut a, 30, 30);
    a.feed(b"one\rtwo\rthree");
    assert_eq!(s.get_clone_untracked(), "one\ntwo\nthree");
    a.feed(b"\x1b[A\x1b[A");
    a.feed(b"X");
    assert_eq!(s.get_clone_untracked(), "oneX
two
three", "Up twice, the column clamps to the end of the first line");
}

#[test]
fn test_select_opens_with_keys_picks_and_closes() {
    let v = Rc::new(RefCell::new(None::<Signal<String>>));
    let v2 = v.clone();
    let mut a = app(400, 300, move || {
        let s = create_signal("a".to_owned());
        *v2.borrow_mut() = Some(s);
        boxed().column().child(select(s, vec![SelectOption::new("a", "Alpha"), SelectOption::new("b", "Beta"), SelectOption::new("c", "Gamma")]))
    });
    a.update();
    let s = v.borrow().unwrap();
    a.feed(b"\t");
    a.feed(b"\x1b[B"); // opens, highlight on the current value
    a.update();
    a.feed(b"\x1b[B");
    a.feed(b"\r");
    a.update();
    assert_eq!(s.get_clone_untracked(), "b");
    // Escape closes without changing.
    a.feed(b"\x1b[B");
    a.feed(b"\x1b[B");
    a.feed(b"\x1b");
    a.update();
    assert_eq!(s.get_clone_untracked(), "b");
}

#[test]
fn test_combobox_filters_by_query_and_picks_the_highlight() {
    let v = Rc::new(RefCell::new(None::<Signal<String>>));
    let v2 = v.clone();
    let mut a = app(400, 300, move || {
        let s = create_signal(String::new());
        *v2.borrow_mut() = Some(s);
        boxed().column().child(combobox(s, vec![ComboOption::new("apple", "Apple"), ComboOption::new("banana", "Banana"), ComboOption::new("blueberry", "Blueberry")]))
    });
    a.update();
    let s = v.borrow().unwrap();
    a.feed(b"\t");
    a.feed(b"bl");
    a.update();
    a.feed(b"\r");
    a.update();
    assert_eq!(s.get_clone_untracked(), "blueberry", "'bl' matches only Blueberry, Enter picks it");
}
