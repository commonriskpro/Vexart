//! White-space and word-break control of wrapping text.

mod common;

use common::{app, scene_root};
use vexart_rs::style::*;
use vexart_rs::{boxed, text, App};

fn heights(a: &App) -> Vec<f32> {
    a.tree().children(scene_root(a)).map(|n| a.tree().rect(n).unwrap()[3]).collect()
}

fn cut(a: &App, i: usize) -> String {
    let n = a.tree().children(scene_root(a)).nth(i).unwrap();
    a.tree().node(n).unwrap().ext().and_then(|e| e.ellipsized.clone()).expect("clamped to one line")
}

#[test]
fn test_keep_all_lets_a_long_word_overflow_while_normal_breaks_it() {
    let word = "Superlongwordwithoutanyspaces";
    let mut a = app(300, 300, move || {
        boxed().column().width(px(60.0)).children((
            text(word),
            text(word).word_break(WordBreak::KeepAll),
            text(word).word_break(WordBreak::BreakAll),
        ))
    });
    a.build_only();
    let h = heights(&a);
    assert!(h[0] > 17.0, "the default breaks an overlong word between characters: {h:?}");
    assert_eq!(h[1], 17.0, "keep-all never breaks inside a word: {h:?}");
    assert!(h[2] > 17.0, "break-all breaks it too: {h:?}");
}

#[test]
fn test_break_all_breaks_inside_a_word_that_would_fit_on_the_next_line() {
    let mut a = app(400, 300, || boxed());
    let (w, _) = a.measure_text("abcd ef", &["sans-serif"], 14.0, 400, false);
    let mut a = app(400, 300, move || {
        boxed().column().width(px(w + 1.0)).children((
            text("abcd efgh ijkl mnop").max_lines(1),
            text("abcd efgh ijkl mnop").max_lines(1).word_break(WordBreak::BreakAll),
        ))
    });
    a.build_only();
    let (normal, all) = (cut(&a, 0), cut(&a, 1));
    assert!(all.chars().count() > normal.chars().count(), "break-all fills the first line with part of the next word: {normal:?} vs {all:?}");
}

#[test]
fn test_pre_wrap_counts_runs_of_spaces_that_normal_collapses() {
    let spaced = format!("aaaa{}bbbb", " ".repeat(24));
    let mut a = app(600, 300, || boxed());
    let (w, _) = a.measure_text("aaaa bbbb", &["sans-serif"], 14.0, 400, false);
    let s2 = spaced.clone();
    let mut a = app(600, 300, move || {
        boxed().column().width(px(w + 2.0)).children((text(s2.clone()), text(s2.clone()).white_space(WhiteSpace::PreWrap)))
    });
    a.build_only();
    let h = heights(&a);
    assert_eq!(h[0], 17.0, "normal wrapping counts the run as one space and fits one line: {h:?}");
    assert!(h[1] > 17.0, "pre-wrap keeps the spaces, so the line is full and wraps: {h:?}");
}

#[test]
fn test_pre_is_no_wrap_and_nowrap_false_returns_to_wrapping() {
    assert_eq!(WhiteSpace::PRE, WhiteSpace::NoWrap);
    let long = "a sentence that is much wider than eighty pixels";
    let mut a = app(300, 300, move || {
        boxed().column().width(px(80.0)).children((
            text(long).white_space(WhiteSpace::PRE),
            text(long).nowrap(true).nowrap(false),
            text("one\ntwo").white_space(WhiteSpace::PRE),
        ))
    });
    a.build_only();
    let h = heights(&a);
    assert_eq!(h[0], 17.0, "pre never wraps at the box width");
    assert!(h[1] > 17.0, "nowrap(false) wraps again");
    assert_eq!(h[2], 34.0, "pre keeps explicit newlines");
}

#[test]
fn test_wrap_properties_follow_a_signal() {
    use vexart_rs::reactive::create_signal;
    let sig = std::rc::Rc::new(std::cell::Cell::new(None));
    let s2 = sig.clone();
    let mut a = app(300, 300, move || {
        let ws = create_signal(WhiteSpace::Normal);
        s2.set(Some(ws));
        boxed().column().width(px(80.0)).child(text("a sentence that is much wider than eighty pixels").white_space(move || ws.get()))
    });
    a.build_only();
    assert!(heights(&a)[0] > 17.0);
    let ws = sig.get().unwrap();
    a.in_root(|| ws.set(WhiteSpace::NoWrap));
    a.build_only();
    assert_eq!(heights(&a)[0], 17.0, "the reactive white-space re-laid the text out");
}
