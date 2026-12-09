//! Portals: overlay content placed against an anchor, above the scene, owned by its placeholder.

mod common;

use common::{app, click, scene_root};
use std::cell::Cell;
use std::rc::Rc;
use vexart_rs::style::*;
use vexart_rs::{boxed, Alignment, Anchor, NodeId, Placement};

fn menu(h: f32) -> vexart_rs::El {
    boxed().width(px(50.0)).height(px(h)).bg(rgba(0x222222ff))
}

#[test]
fn test_portal_sits_below_its_anchor_and_flips_above_at_the_frame_edge() {
    let cell = Anchor::cell();
    let c2 = cell.clone();
    let mut a = app(200, 100, move || {
        let c3 = c2.clone();
        boxed().column().children((
            boxed().width(px(60.0)).height(px(20.0)).margin_xy(10.0, 10.0).on_mount(move |id| c3.set(Some(id))),
            menu(30.0).portal(Anchor::Ref(c2.clone()), Placement::Below, Alignment::Start, 4.0),
        ))
    });
    a.update();
    let content = a.tree().children(a.tree().root().unwrap()).last().expect("overlay");
    let menu_id = a.tree().children(content).last().expect("portal content");
    let r = a.tree().abs_rect(menu_id).unwrap();
    assert_eq!([r[0], r[1]], [10.0, 34.0], "below the anchor with the gap");
    // Move the anchor to the bottom: the content no longer fits below and goes above.
    let anchor: NodeId = cell.get().unwrap();
    a.tree_mut().apply(anchor, vexart_rs::Change::Margin([70.0, 10.0, 10.0, 10.0]));
    a.update();
    let r = a.tree().abs_rect(menu_id).unwrap();
    let ar = a.tree().abs_rect(anchor).unwrap();
    assert!(r[1] + r[3] <= ar[1], "flipped above the anchor: menu {r:?} anchor {ar:?}");
}

#[test]
fn test_portal_content_is_hit_above_the_scene_and_leaves_with_its_placeholder() {
    let pressed = Rc::new(Cell::new(0));
    let p = pressed.clone();
    let mut a = app(200, 100, move || {
        let p2 = p.clone();
        boxed().column().width(px(200.0)).height(px(100.0)).children((
            boxed().width(px(200.0)).height(px(100.0)).on_press(|_| {}),
            menu(40.0).on_press(move |_| p2.set(p2.get() + 1)).portal(Anchor::Point(20.0, 20.0), Placement::Below, Alignment::Start, 0.0),
        ))
    });
    a.update();
    click(&mut a, 30, 30);
    assert_eq!(pressed.get(), 1, "the overlay content is above the scene");
    let holder = a.tree().children(scene_root(&a)).last().unwrap();
    let overlay = a.tree().children(a.tree().root().unwrap()).last().unwrap();
    assert_eq!(a.tree().children(overlay).count(), 2, "spacer and content");
    a.tree_mut().remove(holder);
    a.update();
    assert_eq!(a.tree().children(overlay).count(), 1, "content removed with its placeholder");
}
