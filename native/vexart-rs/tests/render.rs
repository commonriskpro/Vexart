//! Pixel checks of z-order, clipping, wrapping, alignment and scrolling on a real adapter.
//! Run with `cargo test -p vexart-rs --features gpu-tests`.
#![cfg(feature = "gpu-tests")]

use vexart_core::TransportMode;
use vexart_rs::{boxed, grow, px, rgba, text, App, AppConfig, Presentation, TextAlign};

fn pixel(buf: &[u8], w: usize, x: usize, y: usize) -> [u8; 4] {
    let o = (y * w + x) * 4;
    [buf[o], buf[o + 1], buf[o + 2], buf[o + 3]]
}

fn app_gpu(w: u32, h: u32, build: impl FnOnce() -> vexart_rs::El) -> App {
    App::new(
        AppConfig { width: w, height: h, transport: TransportMode::Direct, presentation: Presentation::Discard, ..AppConfig::default() },
        build,
    )
    .expect("adapter")
}

fn count(buf: &[u8], w: usize, x0: usize, y0: usize, x1: usize, y1: usize, f: impl Fn([u8; 4]) -> bool) -> usize {
    (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).filter(|&(x, y)| f(pixel(buf, w, x, y))).count()
}

fn white(p: [u8; 4]) -> bool {
    p[0] > 0xb0 && p[1] > 0xb0 && p[2] > 0xb0
}

#[test]
fn test_a_shape_after_text_covers_it_and_a_shape_before_it_does_not() {
    let (w, h) = (300usize, 200usize);
    let mut app = app_gpu(w as u32, h as u32, || {
        boxed().width(px(300.0)).height(px(200.0)).children((
            // Text, then a red box over it (tree order: the box is on top).
            text("COVERED TEXT").size(24.0).color(rgba(0xffffffff)),
            boxed().absolute(0.0, 0.0).width(200.0).height(40.0).bg(rgba(0xff0000ff)),
            // A blue box, then text over it (the text stays visible).
            boxed().absolute(0.0, 100.0).width(200.0).height(40.0).bg(rgba(0x0000ffff)),
            text("VISIBLE TEXT").size(24.0).color(rgba(0xffffffff)).absolute(0.0, 100.0),
        ))
    });
    let px_ = app.render_rgba().expect("render");
    assert_eq!(app.paint().segments().len(), 2, "one split, for the red box");
    assert_eq!(count(&px_, w, 0, 0, 200, 40, white), 0, "no text pixel survives under the red box");
    assert_eq!(count(&px_, w, 0, 0, 200, 40, |p| p == [0xff, 0, 0, 0xff]), 200 * 40, "the box is solid red");
    assert!(count(&px_, w, 0, 100, 200, 140, white) > 60, "text is visible over the blue box");
}

#[test]
fn test_overflow_hidden_clips_shapes_and_text() {
    let (w, h) = (200usize, 120usize);
    let mut app = app_gpu(w as u32, h as u32, || {
        boxed().width(px(200.0)).height(px(120.0)).children(
            boxed().absolute(10.0, 10.0).width(60.0).height(40.0).clip().children((
                boxed().width(200.0).height(200.0).bg(rgba(0xff0000ff)),
                text("A very long line of clipped text that runs far past the box").nowrap(true).absolute(0.0, 10.0),
            )),
        )
    });
    let px_ = app.render_rgba().expect("render");
    assert_eq!(pixel(&px_, w, 20, 20), [0xff, 0, 0, 0xff], "inside the clip");
    assert_eq!(pixel(&px_, w, 80, 20), [0, 0, 0, 0xff], "right of the clip");
    assert_eq!(pixel(&px_, w, 20, 60), [0, 0, 0, 0xff], "below the clip");
    assert_eq!(count(&px_, w, 70, 0, 200, 120, white), 0, "text does not leak right of the box");
}

#[test]
fn test_wrapped_text_renders_inside_its_measured_box() {
    let (w, h) = (300usize, 200usize);
    let sentence = "the quick brown fox jumps over the lazy dog and keeps on running far away";
    let mut app = app_gpu(w as u32, h as u32, move || {
        boxed().column().width(px(300.0)).height(px(200.0)).child(
            boxed().column().width(px(120.0)).bg(rgba(0x202020ff)).child(text(sentence).color(rgba(0xffffffff))),
        )
    });
    let px_ = app.render_rgba().expect("render");
    let scene = app.tree().children(app.frame_root()).next().unwrap();
    let card = app.tree().children(scene).next().unwrap();
    let r = app.tree().rect(card).unwrap();
    let (bw, bh) = (r[2] as usize, r[3] as usize);
    assert_eq!(bw, 120);
    assert!(bh >= 17 * 3, "wrapped to several lines, got {bh}");
    assert_eq!(count(&px_, w, 121, 0, 300, 200, white), 0, "nothing right of the box");
    assert_eq!(count(&px_, w, 0, bh, 120, 200, white), 0, "nothing below the box");
    assert!(count(&px_, w, 0, bh - 17, 120, bh, white) > 20, "the last measured line has glyphs (box height {bh})");
}

#[test]
fn test_text_alignment_centres_and_right_aligns_lines() {
    let (w, h) = (300usize, 120usize);
    let mut app = app_gpu(w as u32, h as u32, || {
        boxed().column().width(px(300.0)).height(px(120.0)).children((
            text("Mid").size(20.0).width(grow()).text_align(TextAlign::Center),
            text("End").size(20.0).width(grow()).text_align(TextAlign::Right),
            text("Beg").size(20.0).width(grow()),
        ))
    });
    let px_ = app.render_rgba().expect("render");
    let centroid = |y0: usize, y1: usize| -> f32 {
        let (mut sum, mut n) = (0.0, 0.0);
        for y in y0..y1 {
            for x in 0..w {
                if white(pixel(&px_, w, x, y)) {
                    sum += x as f32;
                    n += 1.0;
                }
            }
        }
        sum / n
    };
    let (mid, end, beg) = (centroid(0, 24), centroid(24, 48), centroid(48, 72));
    assert!((mid - 150.0).abs() < 8.0, "centred around 150, got {mid}");
    assert!(end > 250.0, "right aligned, got {end}");
    assert!(beg < 40.0, "left aligned, got {beg}");
}

#[test]
fn test_scrolled_list_shows_the_scrolled_rows() {
    let (w, h) = (100usize, 100usize);
    let mut app = app_gpu(w as u32, h as u32, || {
        boxed().column().width(px(100.0)).height(px(100.0)).scroll_y().children(
            (0..10u32).map(|i| boxed().height(20.0).stretch().bg(rgba((0x10 * (i + 1)) << 24 | 0xff))).collect::<Vec<_>>(),
        )
    });
    let before = app.render_rgba().expect("render");
    assert_eq!(pixel(&before, w, 50, 5)[0], 0x10);
    let id = app.tree().children(app.frame_root()).next().unwrap();
    app.tree_mut().scroll_by(id, 0.0, 40.0);
    let after = app.render_rgba().expect("render");
    assert_eq!(pixel(&after, w, 50, 5)[0], 0x30, "rows 0 and 1 scrolled out");
    assert_eq!(pixel(&after, w, 50, 95)[0], 0x70);
}
