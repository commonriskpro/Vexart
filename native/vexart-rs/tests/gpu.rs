//! Scene -> pixels on a real adapter. Run with `cargo test -p vexart-rs --features gpu-tests`.
#![cfg(feature = "gpu-tests")]

use vexart_rs::{boxed, px, rgba, text, App, AppConfig, Presentation};
use vexart_core::TransportMode;

fn pixel(buf: &[u8], w: usize, x: usize, y: usize) -> [u8; 4] {
    let o = (y * w + x) * 4;
    [buf[o], buf[o + 1], buf[o + 2], buf[o + 3]]
}

#[test]
fn test_small_scene_renders_boxes_radius_and_text() {
    let (w, h) = (200u32, 120u32);
    let mut app = App::new(
        AppConfig { width: w, height: h, transport: TransportMode::Direct, presentation: Presentation::Discard, ..AppConfig::default() },
        || {
            boxed().column().width(px(200.0)).height(px(120.0)).bg(rgba(0x102030ff)).padding(10.0).gap(6.0).children((
                boxed().height(40.0).stretch().bg(rgba(0xff0000ff)).radius(16.0),
                text("Hello 123").size(18.0).color(rgba(0xffffffff)),
            ))
        },
    )
    .expect("adapter");
    let px_ = app.render_rgba().expect("render");
    let w = w as usize;
    assert_eq!(pixel(&px_, w, 5, 5), [0x10, 0x20, 0x30, 0xff], "root background");
    assert_eq!(pixel(&px_, w, 100, 30), [0xff, 0x00, 0x00, 0xff], "red box interior");
    // Rounded corner: the very corner of the red box (10,10) is the background, not red.
    let corner = pixel(&px_, w, 10, 10);
    assert!(corner[0] < 0x40, "corner pixel should be outside the radius, got {corner:?}");
    // Text: the label row (y ~ 56..74) has bright pixels on the dark background.
    let bright = (56..76).flat_map(|y| (10..120).map(move |x| (x, y))).filter(|&(x, y)| pixel(&px_, w, x, y)[1] > 0xc0).count();
    assert!(bright > 40, "text pixels present, got {bright}");

    // Changing a reactive-free tree again produces the same image (retained state is stable).
    let again = app.render_rgba().expect("render again");
    assert_eq!(px_, again);
}

#[test]
fn test_clean_frame_does_not_present() {
    let mut app = App::new(
        AppConfig { width: 64, height: 64, presentation: Presentation::Discard, ..AppConfig::default() },
        || boxed().width(px(64.0)).height(px(64.0)).bg(rgba(0x808080ff)),
    )
    .expect("adapter");
    assert!(app.frame().unwrap().is_some(), "first frame draws");
    assert!(app.frame().unwrap().is_none(), "nothing dirty: skipped");
}

// ---- visual props --------------------------------------------------------------------------

use vexart_rs::style::*;
use vexart_rs::{BackdropFilter, El};

fn shot(w: u32, h: u32, scene: impl FnOnce() -> El) -> Vec<u8> {
    let mut app = App::new(
        AppConfig { width: w, height: h, transport: TransportMode::Direct, presentation: Presentation::Discard, ..AppConfig::default() },
        scene,
    )
    .expect("adapter");
    app.render_rgba().expect("render")
}

fn near(a: [u8; 4], b: [u8; 3], tol: i32) -> bool {
    (0..3).all(|i| (a[i] as i32 - b[i] as i32).abs() <= tol)
}

#[test]
fn test_rounded_overflow_clips_content_to_the_rounded_box() {
    let w = 120usize;
    let img = shot(w as u32, 100, || {
        boxed().width(px(120.0)).height(px(100.0)).bg(rgba(0x000000ff)).child(
            boxed().width(px(100.0)).height(px(80.0)).margin(10.0).radius(30.0).clip().scroll_y().child(boxed().width(px(100.0)).height(px(300.0)).bg(rgba(0xff0000ff))),
        )
    });
    assert!(near(pixel(&img, w, 60, 50), [255, 0, 0], 3), "content inside");
    assert!(near(pixel(&img, w, 12, 12), [0, 0, 0], 3), "the rounded-off corner is not painted: {:?}", pixel(&img, w, 12, 12));
    assert!(near(pixel(&img, w, 60, 11), [255, 0, 0], 3), "the straight edge is painted");
}

#[test]
fn test_transform_rotates_a_box_and_its_content() {
    let w = 100usize;
    let img = shot(w as u32, 100, || {
        boxed().width(px(100.0)).height(px(100.0)).bg(rgba(0x000000ff)).child(
            boxed()
                .absolute(20.0, 40.0)
                .width(60.0)
                .height(20.0)
                .bg(rgba(0x00ff00ff))
                .transform(Some(Transform { rotate: 90.0, ..Transform::default() })),
        )
    });
    // 60x20 centred at (50, 50) turned 90 degrees: 20 wide, 60 tall.
    assert!(near(pixel(&img, w, 50, 25), [0, 255, 0], 4), "{:?}", pixel(&img, w, 50, 25));
    assert!(near(pixel(&img, w, 50, 75), [0, 255, 0], 4));
    assert!(near(pixel(&img, w, 25, 50), [0, 0, 0], 4), "the unrotated extent is empty now");
}

#[test]
fn test_backdrop_blur_mixes_what_is_behind_the_box() {
    let w = 120usize;
    let img = shot(w as u32, 60, || {
        boxed().width(px(120.0)).height(px(60.0)).child(
            boxed().row().width(px(120.0)).height(px(60.0)).children((boxed().grow(1.0).stretch().bg(rgba(0xff0000ff)), boxed().grow(1.0).stretch().bg(rgba(0x0000ffff)))),
        ).child(boxed().absolute(30.0, 10.0).width(60.0).height(40.0).backdrop_blur(12.0))
    });
    let inside = pixel(&img, w, 56, 30);
    assert!(inside[0] > 40 && inside[2] > 40, "blurred across the seam: {inside:?}");
    let outside = pixel(&img, w, 20, 30);
    assert!(near(outside, [255, 0, 0], 3), "outside the glass stays sharp");
}

#[test]
fn test_self_filter_grayscale() {
    let w = 60usize;
    let img = shot(w as u32, 40, || {
        boxed().width(px(60.0)).height(px(40.0)).bg(rgba(0x000000ff)).child(
            boxed()
                .width(px(60.0))
                .height(px(40.0))
                .bg(rgba(0xff2020ff))
                .filter(Some(BackdropFilter { grayscale: 100.0, ..BackdropFilter::IDENTITY })),
        )
    });
    let p = pixel(&img, w, 30, 20);
    assert!((p[0] as i32 - p[1] as i32).abs() <= 3 && (p[1] as i32 - p[2] as i32).abs() <= 3 && p[0] > 40, "grey: {p:?}");
}

#[test]
fn test_glow_gradients_and_opacity() {
    let w = 220usize;
    let img = shot(w as u32, 60, || {
        boxed().row().gap(20.0).padding(20.0).bg(rgba(0x000000ff)).children((
            boxed().width(px(30.0)).height(px(30.0)).bg(rgba(0x202020ff)).glow(Some(Glow { radius: 10.0, color: rgba(0x00ff00ff), intensity: 90.0 })),
            boxed().width(px(30.0)).height(px(30.0)).fill(Some(GradientFill::radial(rgba(0xffffffff), rgba(0x000000ff)))),
            boxed().width(px(30.0)).height(px(30.0)).fill(Some(GradientFill::conic(rgba(0xff0000ff), rgba(0x0000ffff), 0.0))),
            boxed().width(px(30.0)).height(px(30.0)).bg(rgba(0xff0000ff)).opacity(0.5),
        ))
    });
    assert!(pixel(&img, w, 17, 35)[1] > 30, "glow reaches past the box: {:?}", pixel(&img, w, 17, 35));
    let (c, e) = (pixel(&img, w, 85, 35), pixel(&img, w, 72, 22));
    assert!(c[0] > e[0] + 60, "radial: bright centre, dark edge ({c:?} vs {e:?})");
    let (a, b) = (pixel(&img, w, 145, 35), pixel(&img, w, 125, 35));
    assert!(a != b, "conic varies around the centre ({a:?} {b:?})");
    assert!(near(pixel(&img, w, 185, 35), [127, 0, 0], 6), "half-opaque red over black: {:?}", pixel(&img, w, 185, 35));
}

#[test]
fn test_per_corner_radii_apply_to_gradients_and_rounded_clips() {
    let w = 120usize;
    let img = shot(w as u32, 60, || {
        boxed().row().gap(20.0).padding(10.0).bg(rgba(0x000000ff)).children((
            // Round only the top-left corner (24) of a gradient box.
            boxed()
                .width(px(40.0))
                .height(px(40.0))
                .radii([24.0, 0.0, 0.0, 0.0])
                .fill(Some(GradientFill::radial(rgba(0xff0000ff), rgba(0xff0000ff)))),
            boxed().width(px(40.0)).height(px(40.0)).radii([24.0, 0.0, 0.0, 0.0]).clip().scroll_y().child(boxed().width(px(40.0)).height(px(200.0)).bg(rgba(0x00ff00ff))),
        ))
    });
    // Box 1 at (10,10)-(50,50): the top-left corner is cut, the others are square.
    assert!(near(pixel(&img, w, 11, 11), [0, 0, 0], 8), "rounded corner empty: {:?}", pixel(&img, w, 11, 11));
    assert!(near(pixel(&img, w, 48, 11), [255, 0, 0], 8), "top-right stays square: {:?}", pixel(&img, w, 48, 11));
    assert!(near(pixel(&img, w, 11, 48), [255, 0, 0], 8), "bottom-left stays square: {:?}", pixel(&img, w, 11, 48));
    // Box 2 at (70,10)-(110,50).
    assert!(near(pixel(&img, w, 71, 11), [0, 0, 0], 8), "clip corner empty: {:?}", pixel(&img, w, 71, 11));
    assert!(near(pixel(&img, w, 108, 11), [0, 255, 0], 8), "clip top-right square: {:?}", pixel(&img, w, 108, 11));
    assert!(near(pixel(&img, w, 71, 48), [0, 255, 0], 8), "clip bottom-left square: {:?}", pixel(&img, w, 71, 48));
}
