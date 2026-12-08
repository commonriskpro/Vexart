//! Frontend behaviour that needs layout (the real font system) but no GPU: draw segments,
//! text measurement, clipping and scrolling, input dispatch, focus, dynamic structure.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use vexart_core::{Gpu, TransportMode};
use vexart_rs::events::{Button, EventKind, Key};
use vexart_rs::reactive::{batch, create_signal, on_cleanup};
use vexart_rs::{boxed, each, px, rgba, show, text, App, AppConfig, El, NodeId, Overflow, Presentation, TextAlign};

pub fn app(w: u32, h: u32, build: impl FnOnce() -> El) -> App {
    App::new(
        AppConfig {
            width: w,
            height: h,
            gpu: Gpu::Lazy,
            transport: TransportMode::Direct,
            presentation: Presentation::Discard,
            ..AppConfig::default()
        },
        build,
    )
    .expect("a lazy context needs no adapter")
}

fn scene_root(app: &App) -> NodeId {
    app.tree().children(app.frame_root()).next().expect("scene root")
}

// ---- z-order ----------------------------------------------------------------------------

#[test]
fn test_ordinary_layout_is_one_segment() {
    let mut a = app(400, 300, || {
        boxed().column().width(px(400.0)).height(px(300.0)).bg(rgba(0x101010ff)).gap(4.0).children(
            (0..8).map(|i| boxed().row().padding(6.0).bg(rgba(0x222222ff)).radius(4.0).child(text(format!("row {i}")))).collect::<Vec<_>>(),
        )
    });
    a.build_only();
    let segs = a.paint().segments();
    assert_eq!(segs.len(), 1, "backgrounds then text: no reorder needed");
    assert_eq!(segs[0].texts.len(), 8);
    assert_eq!(segs[0].commands.commands().map(|c| c.count).sum::<u32>(), 9);
}

#[test]
fn test_shape_after_overlapping_text_opens_a_segment() {
    let mut a = app(400, 300, || {
        boxed().width(px(400.0)).height(px(300.0)).children((
            text("Covered text"),
            // Out of flow, painted after the text, over it.
            boxed().absolute(0.0, 0.0).width(60.0).height(30.0).bg(rgba(0xff0000ff)),
        ))
    });
    a.build_only();
    let segs = a.paint().segments();
    assert_eq!(segs.len(), 2);
    assert_eq!((segs[0].texts.len(), segs[1].texts.len()), (1, 0));
    assert_eq!(segs[1].commands.commands().map(|c| c.count).sum::<u32>(), 1, "the red box is in the second segment");
}

#[test]
fn test_shape_after_text_elsewhere_stays_in_the_segment() {
    let mut a = app(400, 300, || {
        boxed().width(px(400.0)).height(px(300.0)).children((
            text("Not covered"),
            boxed().absolute(200.0, 200.0).width(60.0).height(30.0).bg(rgba(0xff0000ff)),
        ))
    });
    a.build_only();
    assert_eq!(a.paint().segments().len(), 1);
}

#[test]
fn test_shape_touching_a_text_edge_does_not_split() {
    // Tightly stacked rows: each row's background starts exactly where the previous text box
    // ends. The grid cell is shared but the rectangles are disjoint.
    let mut a = app(400, 300, || {
        boxed().column().width(px(400.0)).children((0..10).map(|i| boxed().height(20.0).bg(rgba(0x222222ff + i)).child(text("x").size(10.0))).collect::<Vec<_>>())
    });
    a.build_only();
    assert_eq!(a.paint().segments().len(), 1);
}

// ---- text ---------------------------------------------------------------------------------

#[test]
fn test_text_wraps_within_the_available_width_and_measures_its_lines() {
    let sentence = "the quick brown fox jumps over the lazy dog and keeps running";
    let mut a = app(300, 300, move || boxed().column().width(px(120.0)).child(text(sentence)));
    a.build_only();
    let node = a.tree().children(scene_root(&a)).next().unwrap();
    let r = a.tree().rect(node).unwrap();
    assert!(r[2] <= 120.0, "wrapped to the box: {r:?}");
    let lines = r[3] / 17.0;
    assert!(lines >= 3.0 && lines.fract() == 0.0, "several whole lines, got height {}", r[3]);
    // Wider box: one line.
    let mut b = app(600, 300, move || boxed().column().width(px(560.0)).child(text(sentence)));
    b.build_only();
    let node = b.tree().children(scene_root(&b)).next().unwrap();
    assert_eq!(b.tree().rect(node).unwrap()[3], 17.0);
}

#[test]
fn test_row_text_shrinks_and_wraps_next_to_a_fixed_sibling() {
    let mut a = app(300, 300, || {
        boxed().row().width(px(200.0)).children((
            boxed().width(100.0).height(10.0),
            text("a sentence that does not fit in the remaining space of the row"),
        ))
    });
    a.build_only();
    let kids: Vec<_> = a.tree().children(scene_root(&a)).collect();
    let t = a.tree().rect(kids[1]).unwrap();
    assert!(t[0] + t[2] <= 200.0 + 0.5, "stays inside the row: {t:?}");
    assert!(t[3] > 17.0, "wrapped onto several lines: {t:?}");
}

#[test]
fn test_nowrap_keeps_one_line_and_explicit_newlines_break() {
    let mut a = app(300, 300, || {
        boxed().column().width(px(80.0)).children((
            text("a sentence that is much wider than eighty pixels").nowrap(true),
            text("one\ntwo\nthree"),
        ))
    });
    a.build_only();
    let kids: Vec<_> = a.tree().children(scene_root(&a)).collect();
    assert_eq!(a.tree().rect(kids[0]).unwrap()[3], 17.0);
    assert_eq!(a.tree().rect(kids[1]).unwrap()[3], 51.0);
}

#[test]
fn test_text_styles_change_measurement() {
    let mut a = app(400, 100, || {
        boxed().row().gap(4.0).align(vexart_rs::Align::Start).children((
            text("Weight").weight(400),
            text("Weight").weight(700),
            text("Weight").italic(true),
            text("Weight").size(28.0),
            text("Weight").line_height(30.0),
        ))
    });
    a.build_only();
    let w: Vec<[f32; 4]> = a.tree().children(scene_root(&a)).map(|n| a.tree().rect(n).unwrap()).collect();
    assert!(w[1][2] > w[0][2], "bold is wider: {} vs {}", w[1][2], w[0][2]);
    assert!(w[3][2] > w[0][2] * 1.8, "double size is about twice as wide");
    assert_eq!(w[4][3], 30.0, "explicit line height");
    assert_eq!(w[0][3], 17.0);
}

// ---- clipping and scrolling ----------------------------------------------------------------

fn list(n: usize) -> El {
    boxed()
        .column()
        .width(px(200.0))
        .height(px(100.0))
        .scroll_y()
        .children((0..n).map(|i| boxed().height(20.0).bg(rgba(0x333333ff)).child(text(format!("item {i}")))).collect::<Vec<_>>())
}

#[test]
fn test_overflow_boxes_open_scissored_segments() {
    let mut a = app(300, 300, || boxed().column().width(px(300.0)).height(px(300.0)).children((boxed().height(10.0).bg(rgba(0x111111ff)), list(20), boxed().height(10.0).bg(rgba(0x222222ff)))));
    a.build_only();
    let segs = a.paint().segments();
    let scissors: Vec<_> = segs.iter().map(|s| s.scissor).collect();
    assert!(scissors.contains(&Some([0, 10, 200, 100])), "the list's clip: {scissors:?}");
    assert_eq!(scissors[0], None);
    assert_eq!(*scissors.last().unwrap(), None, "the clip closes");
    // Only the visible rows were emitted: 100px / 20px = 5 (+1 partially visible none here).
    let visible_texts: usize = segs.iter().filter(|s| s.scissor.is_some()).map(|s| s.texts.len()).sum();
    assert_eq!(visible_texts, 5);
}

#[test]
fn test_scrolling_moves_content_and_clamps() {
    let mut a = app(300, 300, || boxed().column().width(px(300.0)).height(px(300.0)).child(list(20)));
    a.build_only();
    let list_id = scene_root(&a);
    let list_id = a.tree().children(list_id).next().unwrap();
    assert_eq!(a.tree().scroll_offset(list_id), [0.0, 0.0]);
    a.tree_mut().scroll_by(list_id, 0.0, 30.0);
    a.build_only();
    assert_eq!(a.tree().scroll_offset(list_id), [0.0, 30.0]);
    let first_visible = a.paint().segments().iter().flat_map(|s| s.texts.iter()).map(|t| t.y).fold(f32::MAX, f32::min);
    assert_eq!(first_visible, -10.0, "row 0 is culled; row 1 is partially above the viewport");
    // 20 rows * 20px = 400 content, 100 viewport: max 300.
    a.tree_mut().scroll_by(list_id, 0.0, 10_000.0);
    assert_eq!(a.tree().scroll_offset(list_id), [0.0, 300.0]);
    a.tree_mut().scroll_by(list_id, 0.0, -10_000.0);
    assert_eq!(a.tree().scroll_offset(list_id), [0.0, 0.0]);
}

#[test]
fn test_a_long_list_costs_the_visible_rows() {
    let mut a = app(300, 300, || boxed().column().width(px(300.0)).height(px(300.0)).child(list(50_000)));
    a.build_only();
    let id = a.tree().children(scene_root(&a)).next().unwrap();
    let emitted = |a: &App| a.paint().segments().iter().map(|s| s.texts.len()).sum::<usize>();
    assert_eq!(emitted(&a), 5);
    a.tree_mut().scroll_by(id, 0.0, 400_000.0);
    a.build_only();
    // Row 20_000: 5 whole rows visible exactly (100px viewport / 20px rows).
    assert_eq!(emitted(&a), 5);
    let texts: Vec<usize> = a.paint().segments().iter().flat_map(|s| s.texts.iter().map(|t| t.node as usize)).collect();
    assert_eq!(texts.len(), 5);
    // Hit-testing in the middle of the list finds the row under the pointer.
    let hit = a.tree().hit_test(50.0, 50.0).expect("hit");
    let rect = a.tree().abs_rect(hit).unwrap();
    assert!(rect[1] <= 50.0 && 50.0 < rect[1] + rect[3]);
}

#[test]
fn test_scroll_into_view_and_bound_scroll_offset() {
    let y = Rc::new(Cell::new(None));
    let y2 = y.clone();
    let mut a = app(300, 300, move || {
        let sy = create_signal(0.0f32);
        y2.set(Some(sy));
        boxed().column().width(px(300.0)).height(px(300.0)).child(list(20).scroll_offset(move || [0.0, sy.get()]))
    });
    a.build_only();
    let sy = y.get().unwrap();
    a.in_root(|| sy.set(120.0));
    a.build_only();
    let id = a.tree().children(scene_root(&a)).next().unwrap();
    assert_eq!(a.tree().scroll_offset(id), [0.0, 120.0], "a signal drives the offset");
    let row = a.tree().children(id).nth(2).unwrap();
    a.tree_mut().scroll_into_view(row);
    assert_eq!(a.tree().scroll_offset(id), [0.0, 40.0], "row 2 (y 40..60) must be visible: scrolled up to it");
}

#[test]
fn test_horizontal_scroll_container() {
    let mut a = app(300, 100, || {
        boxed().row().width(px(100.0)).height(px(50.0)).scroll_x().children((0..10).map(|_| boxed().width(40.0).height(50.0).bg(rgba(0x445566ff))).collect::<Vec<_>>())
    });
    a.build_only();
    let id = scene_root(&a);
    assert_eq!(a.tree().node(id).unwrap().style.overflow, [Overflow::Scroll, Overflow::Visible]);
    a.tree_mut().scroll_by(id, 1_000.0, 0.0);
    assert_eq!(a.tree().scroll_offset(id), [300.0, 0.0], "10*40 content - 100 viewport");
    let _ = TextAlign::Left;
}

// ---- input, hit-testing, focus ----------------------------------------------------------

fn sgr(button: u32, x: u32, y: u32, press: bool) -> Vec<u8> {
    format!("\x1b[<{};{};{}{}", button, x + 1, y + 1, if press { 'M' } else { 'm' }).into_bytes()
}

#[test]
fn test_click_hover_and_bubbling() {
    let log = Rc::new(RefCell::new(Vec::<String>::new()));
    let l = log.clone();
    let mut a = app(300, 200, move || {
        let (a, b, c, d) = (l.clone(), l.clone(), l.clone(), l.clone());
        boxed()
            .column()
            .width(px(300.0))
            .height(px(200.0))
            .on_press(move |e| a.borrow_mut().push(format!("outer press {}", matches!(e.kind, EventKind::Press { button: Button::Left, .. }))))
            .children((
                boxed()
                    .width(100.0)
                    .height(50.0)
                    .bg(rgba(0x222222ff))
                    .hover_bg(rgba(0x444444ff))
                    .on_enter(move |_| b.borrow_mut().push("enter".into()))
                    .on_leave(move |_| c.borrow_mut().push("leave".into()))
                    .on_press(move |e| {
                        d.borrow_mut().push("inner press".into());
                        e.stop_propagation();
                    }),
                boxed().width(100.0).height(50.0),
            ))
    });
    a.build_only();
    let inner = a.tree().children(scene_root(&a)).next().unwrap();
    a.feed(&sgr(35, 10, 10, true)); // motion, no button
    assert_eq!(*log.borrow(), vec!["enter"]);
    assert!(a.tree().node(inner).unwrap().flags & vexart_rs::tree::FLAG_HOVER != 0);
    assert!(a.tree().needs_paint(), "hover bg is a paint change");
    a.feed(&sgr(0, 10, 10, true));
    a.feed(&sgr(0, 10, 10, false));
    assert_eq!(*log.borrow(), vec!["enter", "inner press"], "stopped before the outer handler");
    a.feed(&sgr(35, 10, 60, true)); // onto the second child: leaves the first
    assert_eq!(log.borrow().last().unwrap(), "leave");
    // Press on the second child bubbles to the outer handler.
    a.feed(&sgr(0, 10, 60, true));
    a.feed(&sgr(0, 10, 60, false));
    assert_eq!(log.borrow().last().unwrap(), "outer press true");
    // Pressing on one node and releasing on a sibling clicks their common ancestor.
    log.borrow_mut().clear();
    a.feed(&sgr(0, 10, 10, true));
    a.feed(&sgr(0, 10, 60, false));
    assert_eq!(*log.borrow(), vec!["enter", "leave", "outer press true"]);
}
