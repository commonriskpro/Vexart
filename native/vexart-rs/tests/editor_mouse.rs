//! Mouse caret placement, drag selection and the caret blink of the text editor.

mod common;

use common::{app, click, sgr};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};
use vexart_rs::reactive::{create_signal, Signal};
use vexart_rs::style::*;
use vexart_rs::styled::{input, textarea};
use vexart_rs::{boxed, timers, App, NodeId};

fn value_cell() -> Rc<RefCell<Option<Signal<String>>>> {
    Rc::default()
}

fn text_rect(app: &App, label: &str) -> [f32; 4] {
    fn find(app: &App, id: NodeId, label: &str) -> Option<[f32; 4]> {
        if app.tree().node(id)?.text == label {
            return app.tree().abs_rect(id);
        }
        app.tree().children(id).find_map(|c| find(app, c, label))
    }
    find(app, app.frame_root(), label).unwrap_or_else(|| panic!("no text {label:?}"))
}

fn field(text: &str) -> (App, Signal<String>) {
    let cell = value_cell();
    let c2 = cell.clone();
    let init = text.to_owned();
    let mut a = app(400, 120, move || {
        let v = create_signal(init);
        *c2.borrow_mut() = Some(v);
        boxed().padding(10.0).child(input(v).width(px(300.0)))
    });
    a.update();
    let v = cell.borrow().unwrap();
    (a, v)
}

fn value(a: &App, v: Signal<String>) -> String {
    a.in_root(|| v.get_clone_untracked())
}

#[test]
fn test_click_places_the_caret_between_the_characters_under_the_pointer() {
    let (mut a, v) = field("hello world");
    let r = text_rect(&a, "hello world");
    // The left edge of the text: caret at 0.
    click(&mut a, r[0] as u32 + 1, (r[1] + r[3] / 2.0) as u32);
    a.feed(b"X");
    a.update();
    assert_eq!(value(&a, v), "Xhello world");
}

#[test]
fn test_click_in_the_middle_lands_near_the_middle() {
    let (mut a, v) = field("aaaaaaaaaa");
    let r = text_rect(&a, "aaaaaaaaaa");
    click(&mut a, (r[0] + r[2] / 2.0) as u32, (r[1] + r[3] / 2.0) as u32);
    a.feed(b"|");
    a.update();
    let got = value(&a, v);
    let at = got.find('|').unwrap();
    assert!((4..=6).contains(&at), "caret near index 5, got {at}: {got}");
}

#[test]
fn test_click_past_the_end_puts_the_caret_at_the_end() {
    let (mut a, v) = field("abc");
    let r = text_rect(&a, "abc");
    click(&mut a, (r[0] + r[2] + 40.0) as u32, (r[1] + r[3] / 2.0) as u32);
    a.feed(b"Z");
    a.update();
    assert_eq!(value(&a, v), "abcZ");
}

#[test]
fn test_drag_selects_a_range_that_typing_replaces() {
    let (mut a, v) = field("abcdefghij");
    let r = text_rect(&a, "abcdefghij");
    let (y, w) = ((r[1] + r[3] / 2.0) as u32, r[2]);
    a.feed(&sgr(0, r[0] as u32 + 1, y, true));
    a.feed(&sgr(32, (r[0] + w / 2.0) as u32, y, true));
    a.feed(&sgr(0, (r[0] + w / 2.0) as u32, y, false));
    a.update();
    a.feed(b"#");
    a.update();
    let got = value(&a, v);
    assert!(got.starts_with('#') && got.len() < 10 && got.ends_with("ij"), "the dragged-over prefix was replaced: {got}");
}

#[test]
fn test_multiline_click_picks_the_line_by_y() {
    let cell = value_cell();
    let c2 = cell.clone();
    let mut a = app(400, 200, move || {
        let v = create_signal("one\ntwo\nthree".to_owned());
        *c2.borrow_mut() = Some(v);
        boxed().padding(10.0).child(textarea(v).size(px(300.0), px(120.0)))
    });
    a.update();
    let v = cell.borrow().unwrap();
    let r = text_rect(&a, "two");
    // The unfocused caret line is the last; "two" is a single text node of its line.
    click(&mut a, r[0] as u32 + 1, (r[1] + r[3] / 2.0) as u32);
    a.feed(b"_");
    a.update();
    assert_eq!(value(&a, v), "one\n_two\nthree");
}

#[test]
fn test_caret_blinks_only_while_focused() {
    let (mut a, _v) = field("abc");
    let before = a.in_root(timers::timer_count);
    let r = text_rect(&a, "abc");
    click(&mut a, r[0] as u32 + 2, (r[1] + r[3] / 2.0) as u32);
    a.update();
    assert_eq!(a.in_root(timers::timer_count), before + 1, "focus starts the blink timer");
    let seen: Vec<_> = (0..2)
        .map(|k| {
            a.in_root(|| timers::run_due(Instant::now() + CARET_BLINK_X * (k + 1)));
            a.update();
            a.frame().unwrap();
            a.in_root(timers::timer_count)
        })
        .collect();
    assert!(seen.iter().all(|&n| n == before + 1), "the interval keeps running");
    a.feed(b"\x1b"); // Escape clears focus
    a.update();
    assert_eq!(a.in_root(timers::timer_count), before, "blur stops the timer");
}

const CARET_BLINK_X: Duration = Duration::from_millis(540);
