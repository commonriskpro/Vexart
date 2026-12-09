//! The layout rules that make the Rust frontend lay a scene out like the TypeScript engine
//! (Flexily). Every expectation here was measured on the TypeScript side with the same tree.
mod common;
use common::{app, scene_root};
use vexart_rs::style::*;
use vexart_rs::{boxed, grow, text, App, NodeId};

fn rect(a: &App, id: NodeId) -> [f32; 4] {
    a.tree().rect(id).unwrap()
}

fn kids(a: &App, id: NodeId) -> Vec<NodeId> {
    a.tree().children(id).collect()
}

#[test]
fn test_column_boxes_fill_a_column_but_rows_text_and_grow_follow_their_content() {
    let mut a = app(600, 300, || {
        boxed().column().width(px(600.0)).height(px(300.0)).children((
            boxed().column().children(text("col child").size(14.0)),
            boxed().children(text("row child").size(14.0)),
            text("plain text").size(14.0),
            boxed().column().width(grow()).children(text("grow col").size(14.0)),
        ))
    });
    a.update();
    let k = kids(&a, scene_root(&a));
    assert_eq!(rect(&a, k[0])[2], 600.0, "a column box with an automatic width fills its parent");
    assert!(rect(&a, k[1])[2] < 100.0, "a row box shrinks to its content");
    assert!(rect(&a, k[2])[2] < 100.0, "text keeps to its content");
    assert_eq!(rect(&a, k[3])[2], 600.0, "grow() stretches across a column");
}

#[test]
fn test_rows_that_spread_their_children_fill_a_column() {
    let mut a = app(300, 100, || {
        boxed().column().width(px(300.0)).height(px(100.0)).children((
            boxed().row().justify(Justify::End).gap(8.0).children((boxed().width(px(40.0)).height(px(10.0)), boxed().width(px(40.0)).height(px(10.0)))),
            boxed().row().children(boxed().width(px(40.0)).height(px(10.0))),
        ))
    });
    a.update();
    let k = kids(&a, scene_root(&a));
    assert_eq!(rect(&a, k[0])[2], 300.0, "end-aligned row fills");
    let last = a.tree().children(k[0]).last().unwrap();
    assert_eq!(rect(&a, last)[0], 260.0, "its last child sits at the right edge");
    assert_eq!(rect(&a, k[1])[2], 40.0, "a plain row does not");
}

#[test]
fn test_grow_along_the_main_axis_takes_the_free_space() {
    let mut a = app(300, 100, || {
        boxed().row().width(px(300.0)).height(px(100.0)).children((boxed().width(px(50.0)), boxed().width(grow()), boxed().width(px(50.0))))
    });
    a.update();
    let k = kids(&a, scene_root(&a));
    assert_eq!(rect(&a, k[1])[2], 200.0);
}

#[test]
fn test_a_label_centred_in_an_odd_box_is_floored_like_yoga_and_the_border_is_reserved() {
    let mut a = app(200, 100, || {
        boxed().column().width(px(200.0)).height(px(100.0)).children(
            boxed().row().align(Align::Center).height(px(36.0)).padding_xy(16.0, 0.0).border_reserve(2.0).children(text("Default").size(13.0)),
        )
    });
    a.update();
    let btn = kids(&a, scene_root(&a))[0];
    let label = kids(&a, btn)[0];
    let r = rect(&a, label);
    assert_eq!(r[0], 18.0, "16 px padding plus the 2 px reserved border");
    assert_eq!(r[1], (36.0 - 15.0f32 - 4.0).div_euclid(2.0) + 2.0, "(36 - 15) / 2 = 10.5 floors to 10: {r:?}");
}
