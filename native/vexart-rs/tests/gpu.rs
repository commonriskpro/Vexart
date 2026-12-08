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
                boxed().height(40.0).bg(rgba(0xff0000ff)).radius(16.0),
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
