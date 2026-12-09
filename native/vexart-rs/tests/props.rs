//! Layout-affecting and hit-testing props that need no GPU: borders, margins, size limits,
//! z-order, overflow hit-testing, ellipsis, opacity.

mod common;

use common::{app, scene_root};
use vexart_rs::style::*;
use vexart_rs::{boxed, text, App, El, NodeId};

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

#[test]
fn test_dragging_across_selectable_text_selects_and_copies_via_osc52() {
    let mut app = app(240, 60, || text("hello selectable world").selectable());
    app.frame().expect("frame");
    app.in_root(vexart_rs::host::take);
    app.feed(&common::sgr(0, 2, 8, true));
    app.feed(&common::sgr(32, 60, 8, true));
    app.feed(&common::sgr(0, 60, 8, false));
    let picked = app.selected_text();
    assert!(!picked.is_empty() && "hello selectable world".starts_with(&picked) && picked.len() < 22, "selected {picked:?}");
    let sent = String::from_utf8(app.in_root(vexart_rs::host::take)).expect("ascii");
    assert!(sent.starts_with("\x1b]52;c;"), "copied through OSC 52: {sent:?}");
    app.frame().expect("frame");
}

#[test]
fn test_scroll_handle_moves_a_container_and_publishes_its_position() {
    use vexart_rs::scroll::ScrollHandle;
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let s2 = slot.clone();
    let mut app = app(100, 100, move || {
        let h = ScrollHandle::new();
        *s2.borrow_mut() = Some(h.clone());
        h.attach(boxed().column().scroll_y().height(px(100.0)).width(px(100.0)).children((0..10).map(|_| boxed().height(px(50.0)).width(px(100.0)).shrink(0.0)).collect::<Vec<_>>()))
    });
    app.frame().expect("frame");
    let handle = slot.borrow().clone().expect("built");
    assert_eq!(handle.max_y().get_clone_untracked(), 400.0);
    app.in_root(|| handle.scroll_to(0.0, 120.0));
    app.frame().expect("frame");
    assert_eq!(handle.y().get_clone_untracked(), 120.0);
    app.in_root(|| handle.scroll_by(0.0, 1000.0));
    app.frame().expect("frame");
    assert_eq!(handle.y().get_clone_untracked(), 400.0, "clamped to the content");
}

#[test]
fn test_textarea_custom_key_bindings_override_the_defaults() {
    use vexart_rs::events::Key;
    use vexart_rs::headless::editor::{KeyAction, KeyBinding};
    use vexart_rs::styled::inputs::textarea;
    let value = std::rc::Rc::new(std::cell::RefCell::new(String::new()));
    let seen = value.clone();
    let submitted = std::rc::Rc::new(std::cell::Cell::new(false));
    let flag = submitted.clone();
    let mut app = app(300, 200, move || {
        textarea(String::new())
            .on_change(move |v| *seen.borrow_mut() = v.clone())
            .key_bindings(vec![
                KeyBinding::new(Key::Char('k'), KeyAction::NewLine).ctrl(),
                KeyBinding::new(Key::Enter, KeyAction::Submit),
            ])
            .on_submit(move |_| flag.set(true))
            .build()
    });
    app.frame().expect("frame");
    common::click(&mut app, 20, 20);
    app.feed(b"ab");
    app.feed(&[11]); // ctrl+k (built in: kill line)
    app.feed(b"cd");
    app.frame().expect("frame");
    assert_eq!(&*value.borrow(), "ab\ncd", "ctrl+k inserts a line break");
    app.feed(b"\r");
    app.frame().expect("frame");
    assert!(submitted.get(), "Enter was rebound to submit");
    assert_eq!(&*value.borrow(), "ab\ncd", "and no longer inserts a line break");
}

#[test]
fn test_release_pointer_ends_the_capture_before_the_button_goes_up() {
    let drags = std::rc::Rc::new(std::cell::Cell::new(0));
    let ups = std::rc::Rc::new(std::cell::Cell::new(0));
    let (d, u) = (drags.clone(), ups.clone());
    let mut app = app(100, 100, move || {
        let (d2, u2) = (d.clone(), u.clone());
        boxed()
            .width(px(50.0))
            .height(px(50.0))
            .on_mouse_down(|e| e.capture_pointer())
            .on_drag(move |e| {
                d2.set(d2.get() + 1);
                if d2.get() == 2 {
                    e.release_pointer();
                }
            })
            .on_mouse_up(move |_| u2.set(u2.get() + 1))
    });
    app.frame().expect("frame");
    app.feed(&common::sgr(0, 10, 10, true));
    for x in [20, 30, 40, 45] {
        app.feed(&common::sgr(32, x, 10, true));
    }
    assert_eq!(drags.get(), 2, "the third move is no longer routed as a drag");
    app.feed(&common::sgr(0, 45, 10, false));
}

/// Every node rectangle of the scene, in tree order.
fn rects(app: &App) -> Vec<[f32; 4]> {
    let mut out = Vec::new();
    let mut stack = vec![app.frame_root()];
    while let Some(id) = stack.pop() {
        out.push(app.tree().rect(id).expect("live"));
        let kids: Vec<NodeId> = app.tree().children(id).collect();
        stack.extend(kids.into_iter().rev());
    }
    out
}

#[test]
fn test_incremental_rounding_matches_a_fresh_layout_after_every_change() {
    use vexart_rs::reactive::{create_signal, Signal};
    // Fractional widths make the rounding of the nodes after the changed one depend on the sum.
    let widths = [33.3f32, 41.7, 12.2, 90.9, 25.5, 7.7];
    let scene = move |w: [Box<dyn Fn() -> f32>; 6], t: [Box<dyn Fn() -> String>; 6]| {
        let rows: Vec<El> = w
            .into_iter()
            .zip(t)
            .map(|(w, t)| boxed().row().width(move || px(w())).height(px(40.0)).child(text(t)).child(boxed().column().child(text("tail")).child(boxed().height(px(3.4)))))
            .collect();
        boxed().column().width(px(300.0)).children(rows)
    };
    type Sigs = ([Signal<f32>; 6], [Signal<usize>; 6]);
    let sigs: std::rc::Rc<std::cell::RefCell<Option<Sigs>>> = Default::default();
    let held = sigs.clone();
    let mut inc = app(300, 300, move || {
        let s: [Signal<f32>; 6] = std::array::from_fn(|i| create_signal(widths[i]));
        let n: [Signal<usize>; 6] = std::array::from_fn(|i| create_signal(i + 1));
        *held.borrow_mut() = Some((s, n));
        scene(std::array::from_fn(|i| Box::new(move || s[i].get()) as _), std::array::from_fn(|i| Box::new(move || "ab ".repeat(n[i].get())) as _))
    });
    inc.frame().expect("frame");
    let (s, n) = sigs.borrow().expect("signals");
    let mut cur_w = widths;
    let mut cur_n = [1usize, 2, 3, 4, 5, 6];
    let steps: [(usize, f32, usize); 8] = [(2, 55.3, 3), (0, 10.1, 9), (5, 80.8, 1), (3, 3.3, 2), (1, 41.7, 7), (4, 120.4, 4), (2, 12.2, 3), (0, 33.3, 1)];
    for (i, w, k) in steps {
        s[i].set(w);
        n[i].set(k);
        cur_w[i] = w;
        cur_n[i] = k;
        inc.frame().expect("frame");
        let (cw, cn) = (cur_w, cur_n);
        let mut fresh = app(300, 300, move || {
            scene(std::array::from_fn(|i| Box::new(move || cw[i]) as _), std::array::from_fn(|i| Box::new(move || "ab ".repeat(cn[i])) as _))
        });
        fresh.frame().expect("frame");
        assert_eq!(rects(&inc), rects(&fresh), "after changing row {i}");
    }
}
