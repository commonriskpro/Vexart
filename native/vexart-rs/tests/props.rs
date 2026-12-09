//! Layout-affecting and hit-testing props that need no GPU: borders, margins, size limits,
//! z-order, overflow hit-testing, ellipsis, opacity.

mod common;

use common::{app, scene_root};
use vexart_rs::style::*;
use vexart_rs::{boxed, text, App, NodeId};

fn first_child(app: &App, parent: NodeId) -> NodeId {
    app.tree().children(parent).next().expect("child")
}

#[test]
fn test_border_takes_part_in_layout() {
    let mut a = app(300, 200, || {
        boxed().column().align_self(Align::Start).border(Border { width: 4.0, color: rgba(0xffffffff) }).padding(6.0).child(boxed().width(px(50.0)).height(px(20.0)))
    });
    a.update();
    let root = scene_root(&a);
    let child = first_child(&a, root);
    assert_eq!(a.tree().rect(child).unwrap()[..2], [10.0, 10.0], "border + padding inset the child");
    let r = a.tree().rect(root).unwrap();
    assert_eq!((r[2], r[3]), (70.0, 40.0), "the box grows by its border");
}

#[test]
fn test_per_side_borders_inset_only_their_side() {
    let mut a = app(300, 200, || {
        boxed()
            .column()
            .align_self(Align::Start)
            .border_left(5.0, rgba(0xff0000ff))
            .border_bottom(2.0, rgba(0xff0000ff))
            .child(boxed().width(px(40.0)).height(px(10.0)))
    });
    a.update();
    let root = scene_root(&a);
    let child = first_child(&a, root);
    assert_eq!(a.tree().rect(child).unwrap()[..2], [5.0, 0.0]);
    let r = a.tree().rect(root).unwrap();
    assert_eq!((r[2], r[3]), (45.0, 12.0));
}

#[test]
fn test_margin_min_max_and_align_self() {
    let mut a = app(300, 200, || {
        boxed().row().width(px(200.0)).height(px(100.0)).children((
            boxed().width(px(30.0)).height(px(10.0)).margin(7.0),
            boxed().grow(1.0).max_width(60.0).height(px(10.0)).align_self(Align::End),
            boxed().min_width(25.0).height(px(10.0)).align_self(Align::Center),
        ))
    });
    a.update();
    let kids: Vec<[f32; 4]> = a.tree().children(scene_root(&a)).map(|c| a.tree().rect(c).unwrap()).collect();
    assert_eq!(kids[0][..2], [7.0, 7.0]);
    assert_eq!(kids[1][0], 44.0, "after the first box and its margins");
    assert_eq!(kids[1][2], 60.0, "max width caps the growing box");
    assert_eq!(kids[1][1], 90.0, "align-self end");
    assert_eq!(kids[2][2], 25.0, "min width holds an empty box open");
    assert_eq!(kids[2][1], 45.0, "align-self center");
}

#[test]
fn test_overflowing_children_are_hit_but_clipped_ones_are_not() {
    let mut a = app(400, 300, || {
        boxed().width(px(400.0)).height(px(300.0)).children((
            // 50x50 box whose child sits far outside it.
            boxed().width(px(50.0)).height(px(50.0)).child(boxed().absolute(100.0, 100.0).width(30.0).height(30.0)),
            // The same with a clip: the child cannot be reached outside the box.
            boxed().absolute(200.0, 0.0).width(50.0).height(50.0).clip().child(boxed().absolute(60.0, 60.0).width(30.0).height(30.0)),
        ))
    });
    a.update();
    let hit = a.tree().hit_test(115.0, 115.0).expect("overflowing child is hit");
    assert_eq!(a.tree().rect(hit).unwrap()[2..], [30.0, 30.0]);
    let outside = a.tree().hit_test(275.0, 65.0).expect("only the scene is there");
    assert_eq!(outside, scene_root(&a));
}

#[test]
fn test_z_orders_paint_and_hit() {
    let mut a = app(200, 200, || {
        boxed().width(px(200.0)).height(px(200.0)).children((
            boxed().absolute(0.0, 0.0).width(100.0).height(100.0).bg(rgba(0xff0000ff)).z(5),
            boxed().absolute(50.0, 50.0).width(100.0).height(100.0).bg(rgba(0x0000ffff)),
        ))
    });
    a.build_only();
    // The higher z paints last although it comes first in tree order.
    let cmds: Vec<u32> = a.paint().segments().iter().flat_map(|s| s.commands.commands().map(|c| c.count)).collect();
    assert_eq!(cmds, [2], "one coalesced batch of two shapes");
    let hit = a.tree().hit_test(75.0, 75.0).unwrap();
    assert_eq!(a.tree().rect(hit).unwrap()[..2], [0.0, 0.0], "the red box (z 5) is on top where they overlap");
    let hit2 = a.tree().hit_test(140.0, 140.0).unwrap();
    assert_eq!(a.tree().rect(hit2).unwrap()[..2], [50.0, 50.0]);
}

#[test]
fn test_ellipsis_truncates_only_text_that_does_not_fit() {
    let mut a = app(400, 100, || {
        boxed().column().children((
            boxed().width(px(80.0)).child(text("a considerably long label").ellipsis(true)),
            boxed().width(px(300.0)).child(text("short").ellipsis(true)),
        ))
    });
    a.update();
    let rows: Vec<NodeId> = a.tree().children(scene_root(&a)).collect();
    let long = first_child(&a, rows[0]);
    let short = first_child(&a, rows[1]);
    let cut = a.tree().node(long).unwrap().ext().and_then(|e| e.ellipsized.clone()).expect("truncated");
    assert!(cut.ends_with('\u{2026}') && cut.len() < "a considerably long label".len(), "{cut:?}");
    assert!(a.tree().rect(long).unwrap()[2] <= 80.0, "the text box never exceeds its parent");
    assert!(a.tree().node(short).unwrap().ext().is_none_or(|e| e.ellipsized.is_none()));
}

#[test]
fn test_opacity_scales_alpha_of_the_whole_subtree() {
    let mut a = app(100, 100, || {
        boxed().width(px(100.0)).height(px(100.0)).opacity(0.5).bg(rgba(0xff0000ff)).child(boxed().width(px(40.0)).height(px(40.0)).bg(rgba(0x00ff00ff)))
    });
    // The subtree is a group: painted opaque on a surface, composited back at half strength, so
    // the child shows 50% green (not green over a 50% red parent).
    let px = a.render_rgba().unwrap();
    let at = |x: usize, y: usize| &px[(y * 100 + x) * 4..(y * 100 + x) * 4 + 4];
    let (child, parent) = (at(20, 20), at(80, 80));
    assert!(child[0] < 8 && (child[1] as i32 - 128).abs() <= 4, "child {child:?}");
    assert!(parent[1] < 8 && (parent[0] as i32 - 128).abs() <= 4, "parent {parent:?}");
}

mod grid {
    use super::*;
    use vexart_rs::grid::{fr, track_auto, track_px, Line};

    fn rect(a: &vexart_rs::App, n: vexart_rs::NodeId) -> [f32; 4] {
        a.tree().rect(n).unwrap()
    }

    #[test]
    fn test_grid_tracks_gap_span_and_flow() {
        let mut a = common::app(300, 200, || {
            boxed()
                .width(px(300.0))
                .height(px(200.0))
                .grid_columns(vec![track_px(100.0), fr(1.0), fr(2.0)])
                .grid_rows(vec![track_px(50.0), track_auto()])
                .grid_gap(10.0, 5.0)
                .children((
                    boxed(),
                    boxed(),
                    boxed(),
                    boxed().col_span(2).height(px(30.0)).align_self(Align::Start),
                ))
        });
        a.update();
        let kids: Vec<_> = a.tree().children(common::scene_root(&a)).collect();
        // columns: 100 | (300-100-20)/3=60 | 120, gaps 10
        assert_eq!(rect(&a, kids[0]), [0.0, 0.0, 100.0, 50.0]);
        assert_eq!(rect(&a, kids[1]), [110.0, 0.0, 60.0, 50.0]);
        assert_eq!(rect(&a, kids[2]), [180.0, 0.0, 120.0, 50.0]);
        assert_eq!([rect(&a, kids[3])[0], rect(&a, kids[3])[1], rect(&a, kids[3])[2]], [0.0, 55.0, 170.0]);
    }

    #[test]
    fn test_grid_named_areas_and_explicit_lines() {
        let mut a = common::app(200, 100, || {
            boxed()
                .width(px(200.0))
                .height(px(100.0))
                .grid_columns(vec![track_px(50.0), fr(1.0)])
                .grid_rows(vec![track_px(20.0), fr(1.0)])
                .grid_areas(&["head head", "nav main"])
                .children((
                    boxed().grid_area("main"),
                    boxed().grid_area("head"),
                    boxed().grid_col(Line::At(1), Line::At(2)).grid_row(Line::At(2), Line::At(3)),
                ))
        });
        a.update();
        let kids: Vec<_> = a.tree().children(common::scene_root(&a)).collect();
        assert_eq!(rect(&a, kids[0]), [50.0, 20.0, 150.0, 80.0], "main");
        assert_eq!(rect(&a, kids[1]), [0.0, 0.0, 200.0, 20.0], "head spans both columns");
        assert_eq!(rect(&a, kids[2]), [0.0, 20.0, 50.0, 80.0], "nav by lines");
    }
}

#[test]
fn test_hit_testing_follows_the_transform() {
    use vexart_rs::Transform;
    let mut a = app(100, 100, || {
        boxed().width(px(100.0)).height(px(100.0)).child(
            boxed()
                .absolute(20.0, 40.0)
                .width(px(60.0))
                .height(px(20.0))
                .transform(Some(Transform { rotate: 90.0, ..Transform::default() })),
        )
    });
    a.update();
    let target = a.tree().children(scene_root(&a)).next().unwrap();
    // 60x20 about (50, 50), turned 90 degrees: 20 wide, 60 tall.
    assert_eq!(a.tree().hit_test(50.0, 25.0), Some(target), "inside the rotated extent");
    assert_ne!(a.tree().hit_test(25.0, 50.0), Some(target), "the unrotated extent no longer hits");
    // Scaled and translated.
    a.tree_mut().apply(target, vexart_rs::Change::Transform(Some(Transform { scale: [0.5, 0.5], translate: [30.0, 0.0], ..Transform::default() })));
    a.update();
    assert_eq!(a.tree().hit_test(80.0, 50.0), Some(target), "translated box");
    assert_ne!(a.tree().hit_test(25.0, 50.0), Some(target), "where it used to be");
    assert_ne!(a.tree().hit_test(98.0, 50.0), Some(target), "shrunk by the scale");
}

#[test]
fn test_hit_testing_follows_a_skew() {
    use vexart_rs::Transform;
    let mut a = app(200, 100, || {
        boxed().width(px(200.0)).height(px(100.0)).child(
            boxed()
                .absolute(70.0, 40.0)
                .width(px(60.0))
                .height(px(20.0))
                // tan(45) = 1: x moves by the distance from the centre line (y - 50).
                .transform(Some(Transform { skew: [45.0, 0.0], ..Transform::default() })),
        )
    });
    a.update();
    let target = a.tree().children(scene_root(&a)).next().unwrap();
    // Above the centre line the box leans left, below it right.
    assert_eq!(a.tree().hit_test(75.0, 41.0), Some(target), "inside, leaning left at the top");
    assert_ne!(a.tree().hit_test(127.0, 41.0), Some(target), "the unskewed top right corner is gone");
    assert_eq!(a.tree().hit_test(127.0, 59.0), Some(target), "leaning right at the bottom");
    assert_ne!(a.tree().hit_test(73.0, 59.0), Some(target), "the unskewed bottom left corner is gone");
}

#[test]
fn test_max_lines_clamps_the_height_and_ends_the_last_line_in_an_ellipsis() {
    let long = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigma tau";
    let mut a = app(100, 300, move || boxed().column().width(px(100.0)).children((text(long).max_lines(2), text(long))));
    a.update();
    let kids: Vec<_> = a.tree().children(scene_root(&a)).collect();
    let (clamped, free) = (kids[0], kids[1]);
    let lh = 17.0; // 14 px * 1.2 rounded up
    let h = a.tree().rect(clamped).unwrap()[3];
    assert_eq!(h, 2.0 * lh, "two lines");
    assert!(a.tree().rect(free).unwrap()[3] > 3.0 * lh, "the unclamped text is taller");
    let cut = a.tree().node(clamped).unwrap().ext().and_then(|e| e.ellipsized.clone()).expect("truncated text");
    assert!(cut.ends_with('\u{2026}') && cut.len() < long.len() && long.starts_with(cut.trim_end_matches('\u{2026}')), "{cut:?}");
    assert!(a.tree().node(free).unwrap().ext().and_then(|e| e.ellipsized.as_ref()).is_none());
}
