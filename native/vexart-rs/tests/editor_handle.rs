//! `EditorHandle` (the `TextareaHandle`): programmatic text, caret, selection and focus.

mod common;

use common::{app, click};
use vexart_rs::headless::inputs::EditorHandle;
use vexart_rs::reactive::create_signal;
use vexart_rs::style::*;
use vexart_rs::styled::{input, textarea};
use vexart_rs::{boxed, App};

fn with_textarea() -> (App, EditorHandle, vexart_rs::reactive::Signal<String>) {
    let h = EditorHandle::new();
    let slot = std::rc::Rc::new(std::cell::Cell::new(None));
    let (h2, s2) = (h.clone(), slot.clone());
    let mut a = app(300, 200, move || {
        let s = create_signal(String::new());
        s2.set(Some(s));
        boxed().column().child(textarea(s).size(px(250.0), px(100.0)).handle(&h2))
    });
    a.update();
    (a, h, slot.get().unwrap())
}

#[test]
fn test_set_text_insert_clear_and_ranges() {
    let (mut a, h, s) = with_textarea();
    assert!((a.in_root(|| h.set_text("one\ntwo"))));
    a.update();
    assert_eq!((s.get_clone_untracked(), a.in_root(|| h.text())), ("one\ntwo".to_owned(), "one\ntwo".to_owned()));
    assert_eq!((a.in_root(|| h.cursor()), a.in_root(|| h.cursor_row_col())), (7, (1, 3)), "set_text puts the caret at the end");
    a.in_root(|| h.set_cursor(1));
    a.in_root(|| h.insert_text("X"));
    assert_eq!(a.in_root(|| h.text()), "oXne\ntwo");
    assert_eq!(a.in_root(|| h.text_range(1, 4)), "Xne");
    assert_eq!(a.in_root(|| h.text_range(5, 100)), "two", "ranges clamp");
    a.in_root(|| h.goto_line_end());
    assert_eq!(a.in_root(|| h.cursor_row_col()), (0, 4));
    a.in_root(|| h.goto_buffer_end());
    assert_eq!(a.in_root(|| h.cursor()), 8);
    assert!((a.in_root(|| h.clear())));
    a.update();
    assert_eq!((s.get_clone_untracked(), a.in_root(|| h.cursor())), (String::new(), 0));
}

#[test]
fn test_selection_replaces_on_insert_and_typed_input_continues_from_the_caret() {
    let (mut a, h, _s) = with_textarea();
    a.in_root(|| h.set_text("hello world"));
    a.in_root(|| h.select(0, 5));
    assert_eq!((a.in_root(|| h.selection()), a.in_root(|| h.selected_text()).as_str()), (Some((0, 5)), "hello"));
    a.in_root(|| h.insert_text("bye"));
    assert_eq!((a.in_root(|| h.text()).as_str(), a.in_root(|| h.selection())), ("bye world", None));
    a.in_root(|| h.select_all());
    assert_eq!(a.in_root(|| h.selected_text()), "bye world");
    // Typing goes where the handle left the caret.
    a.in_root(|| h.set_cursor(3));
    click(&mut a, 30, 30); // focus (the click also moves the caret; set it again)
    a.in_root(|| h.set_cursor(3));
    a.feed(b"!");
    assert_eq!(a.in_root(|| h.text()), "bye! world");
}

#[test]
fn test_focus_and_blur_through_the_handle() {
    let (mut a, h, _s) = with_textarea();
    assert!(!a.in_root(|| h.focused()));
    a.in_root(|| h.focus());
    a.update();
    assert!(a.in_root(|| h.focused()), "focus() takes effect at the next frame");
    a.in_root(|| h.blur());
    a.update();
    assert!(!a.in_root(|| h.focused()));
}

#[test]
fn test_an_unbuilt_handle_is_inert_and_attaches_to_an_input() {
    let h = EditorHandle::new();
    assert!(!h.set_text("x") && h.text().is_empty() && h.cursor() == 0 && h.selection().is_none());
    let h2 = h.clone();
    let mut a = app(300, 100, move || boxed().child(input(create_signal(String::new())).handle(&h2)));
    a.update();
    assert!((a.in_root(|| h.set_text("short"))));
    assert_eq!(a.in_root(|| h.text()), "short");
}

#[test]
fn test_handle_goes_inert_when_the_editor_is_removed() {
    let h = EditorHandle::new();
    let h2 = h.clone();
    let show = std::rc::Rc::new(std::cell::Cell::new(None));
    let s2 = show.clone();
    let mut a = app(300, 200, move || {
        let on = create_signal(true);
        s2.set(Some(on));
        boxed().child(vexart_rs::show(move || on.get(), {
            let h2 = h2.clone();
            move || textarea(create_signal("keep".to_owned())).handle(&h2).build()
        }))
    });
    a.update();
    assert_eq!(a.in_root(|| h.text()), "keep");
    show.get().unwrap().set(false);
    a.update();
    assert_eq!(a.in_root(|| h.text()), "", "the editor is gone");
}
