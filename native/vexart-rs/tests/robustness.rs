//! Degenerate input must not panic or produce non-finite layout: zero-size nodes, NaN and
//! negative style values, very long text, wide and combining characters, a 1x1 viewport.

mod common;

use common::app;
use vexart_rs::style::*;
use vexart_rs::{boxed, text, App};

fn finite(app: &App) {
    let mut stack = vec![app.frame_root()];
    while let Some(id) = stack.pop() {
        if let Some(r) = app.tree().abs_rect(id) {
            assert!(r.iter().all(|v| v.is_finite()), "non-finite rect {r:?}");
        }
        stack.extend(app.tree().children(id));
    }
}

#[test]
fn test_zero_size_nodes_lay_out() {
    let mut a = app(100, 100, || boxed().width(px(0.0)).height(px(0.0)).child(text("x")).child(boxed().width(px(0.0))));
    a.update();
    finite(&a);
}

#[test]
fn test_nan_and_negative_values_stay_finite() {
    let mut a = app(200, 100, || {
        boxed()
            .width(px(f32::NAN))
            .height(px(-50.0))
            .padding(-10.0)
            .gap(f32::NAN)
            .radius(f32::INFINITY)
            .opacity(f32::NAN)
            .child(text("hi").size(f32::NAN))
            .child(text("neg").size(-4.0))
    });
    a.update();
    a.frame().unwrap();
    finite(&a);
}

#[test]
fn test_extremely_long_text_lays_out() {
    let long = "word ".repeat(50_000);
    let mut a = app(300, 200, move || boxed().width(px(280.0)).child(text(long.clone()).size(14.0)));
    a.update();
    finite(&a);
}

#[test]
fn test_wide_combining_and_emoji_text_lays_out() {
    let s = "漢字かな 👩‍👩‍👧‍👦 e\u{301}e\u{301}e\u{301} 🇪🇸 \u{200d}\u{fe0f}";
    let mut a = app(300, 100, move || boxed().child(text(s).size(14.0)));
    a.update();
    a.frame().unwrap();
    finite(&a);
}

#[test]
fn test_one_by_one_viewport() {
    let mut a = app(1, 1, || boxed().child(text("hello")));
    a.update();
    a.frame().unwrap();
    finite(&a);
}
