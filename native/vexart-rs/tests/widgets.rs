//! The widgets built on the public API: focus ring and the text field's caret following.

mod common;

use common::{app, scene_root};
use vexart_rs::reactive::create_signal;
use vexart_rs::style::*;
use vexart_rs::{boxed, button, text_input, App, NodeId};

fn first_child(app: &App, parent: NodeId) -> NodeId {
    app.tree().children(parent).next().expect("child")
}

#[test]
fn test_text_input_follows_the_caret_in_a_long_value() {
    let sig = std::rc::Rc::new(std::cell::Cell::new(None));
    let slot = sig.clone();
    let mut a = app(300, 100, move || {
        let v = create_signal(String::new());
        slot.set(Some(v));
        boxed().column().child(text_input(v, "").width(px(100.0)).align_self(Align::Start))
    });
    let value = sig.get().unwrap();
    let field = first_child(&a, scene_root(&a));
    a.update();
    common::click(&mut a, 20, 10);
    a.feed(b"the quick brown fox jumps over the lazy dog");
    a.update();
    assert_eq!(value.get_clone_untracked(), "the quick brown fox jumps over the lazy dog");
    let view = a.tree().abs_rect(field).unwrap();
    let caret = a.tree().children(field).nth(1).unwrap();
    let c = a.tree().abs_rect(caret).unwrap();
    assert!(a.tree().scroll_offset(field)[0] > 0.0, "the field scrolled");
    assert!(c[0] >= view[0] && c[0] + c[2] <= view[0] + view[2], "caret {c:?} inside the field {view:?}");
    // Back to the start: the field scrolls back.
    a.feed(b"\x1b[H");
    a.update();
    assert_eq!(a.tree().scroll_offset(field)[0], 0.0);
}

#[test]
fn test_focus_ring_follows_focus_and_wraps_the_widget() {
    let mut a = app(200, 100, || boxed().column().child(button("ok", || {}).align_self(Align::Start)));
    a.update();
    let b = first_child(&a, scene_root(&a));
    assert!(a.tree().node(b).unwrap().ring().is_none());
    a.feed(b"\t");
    let ring = a.tree().node(b).unwrap().ring().expect("focused button has a ring");
    assert!(ring.width > 0.0 && ring.offset >= 0.0);
    a.feed(b"\x1b");
    assert!(a.tree().node(b).unwrap().ring().is_none());
}
