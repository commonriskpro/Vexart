//! Images (async decode, fit, radius) and canvases, on a real adapter.
#![cfg(feature = "gpu-tests")]

use vexart_core::TransportMode;
use vexart_rs::style::*;
use vexart_rs::{boxed, canvas, image, px, rgba, App, AppConfig, El, Fit, Presentation};

fn pixel(buf: &[u8], w: usize, x: usize, y: usize) -> [u8; 4] {
    let o = (y * w + x) * 4;
    [buf[o], buf[o + 1], buf[o + 2], buf[o + 3]]
}

fn near(a: [u8; 4], b: [u8; 3], tol: i32) -> bool {
    (0..3).all(|i| (a[i] as i32 - b[i] as i32).abs() <= tol)
}

/// Left half red, right half blue.
fn write_png(name: &str, w: u32, h: u32) -> String {
    let mut img = ::image::RgbaImage::new(w, h);
    for (x, _, p) in img.enumerate_pixels_mut() {
        *p = if x < w / 2 { ::image::Rgba([255, 0, 0, 255]) } else { ::image::Rgba([0, 0, 255, 255]) };
    }
    let path = format!("{}/{name}.png", env!("CARGO_TARGET_TMPDIR"));
    img.save(&path).expect("write png");
    path
}

fn shot(w: u32, h: u32, scene: impl FnOnce() -> El) -> Vec<u8> {
    let mut app = App::new(
        AppConfig { width: w, height: h, transport: TransportMode::Direct, presentation: Presentation::Discard, ..AppConfig::default() },
        scene,
    )
    .expect("adapter");
    app.update();
    assert!(app.wait_media(5000), "decode finished");
    app.render_rgba().expect("render")
}

#[test]
fn test_image_loads_off_the_frame_loop_and_takes_its_natural_size() {
    let path = write_png("natural", 40, 20);
    let w = 100usize;
    let img = shot(w as u32, 60, move || boxed().bg(rgba(0x000000ff)).child(image(path).align_self(Align::Start)));
    assert!(near(pixel(&img, w, 10, 10), [255, 0, 0], 3), "left half red: {:?}", pixel(&img, w, 10, 10));
    assert!(near(pixel(&img, w, 30, 10), [0, 0, 255], 3));
    assert!(near(pixel(&img, w, 50, 10), [0, 0, 0], 3), "natural width is 40");
}

#[test]
fn test_image_fit_contain_cover_and_radius() {
    let path = write_png("fit", 40, 20);
    let w = 120usize;
    let (p1, p2, p3) = (path.clone(), path.clone(), path);
    let img = shot(w as u32, 100, move || {
        boxed().row().align(Align::Start).bg(rgba(0x000000ff)).children((
            image(p1).width(px(40.0)).height(px(40.0)).fit(Fit::Contain),
            image(p2).width(px(40.0)).height(px(40.0)).fit(Fit::Cover),
            image(p3).width(px(20.0)).height(px(20.0)).radius(10.0).fit(Fit::Fill),
        ))
    });
    // Contain: 40x20 picture letterboxed in 40x40: bands above and below stay black.
    assert!(near(pixel(&img, w, 10, 2), [0, 0, 0], 3), "letterbox band: {:?}", pixel(&img, w, 10, 2));
    assert!(near(pixel(&img, w, 10, 20), [255, 0, 0], 3));
    // Cover: fills the box; the crop keeps the centre, so both halves still show.
    assert!(near(pixel(&img, w, 50, 2), [255, 0, 0], 3), "cover fills: {:?}", pixel(&img, w, 50, 2));
    assert!(near(pixel(&img, w, 70, 2), [0, 0, 255], 3));
    // Radius: the corner of the rounded 20x20 image is not painted.
    assert!(near(pixel(&img, w, 81, 1), [0, 0, 0], 3), "rounded corner: {:?}", pixel(&img, w, 81, 1));
    assert!(near(pixel(&img, w, 85, 10), [255, 0, 0], 3) || near(pixel(&img, w, 85, 10), [0, 0, 255], 3));
}

#[test]
fn test_canvas_draws_from_a_callback() {
    let w = 60usize;
    let img = shot(w as u32, 40, || {
        boxed().bg(rgba(0x000000ff)).child(
            canvas(20, 20, |pm| {
                pm.clear(rgba(0x00ff00ff));
                pm.fill_rect(0, 0, 10, 20, rgba(0xff00ffff));
            })
            .align_self(Align::Start)
            .width(px(20.0))
            .height(px(20.0)),
        )
    });
    assert!(near(pixel(&img, w, 5, 5), [255, 0, 255], 3), "{:?}", pixel(&img, w, 5, 5));
    assert!(near(pixel(&img, w, 15, 5), [0, 255, 0], 3));
}

#[test]
fn test_a_file_that_fails_to_decode_ends_the_wait_and_the_scene_still_renders() {
    let path = format!("{}/corrupt.png", env!("CARGO_TARGET_TMPDIR"));
    std::fs::write(&path, b"\x89PNG not really a png").expect("write file");
    let missing = format!("{}/does-not-exist.png", env!("CARGO_TARGET_TMPDIR"));
    let mut app = App::new(
        AppConfig { width: 40, height: 20, transport: TransportMode::Direct, presentation: Presentation::Discard, ..AppConfig::default() },
        move || boxed().width(px(40.0)).height(px(20.0)).bg(rgba(0x102030ff)).children((image(path).width(px(10.0)).height(px(10.0)), image(missing).width(px(10.0)).height(px(10.0)))),
    )
    .expect("adapter");
    app.update();
    assert!(app.wait_media(5000), "a failed decode is a finished decode, not a pending one");
    let img = app.render_rgba().expect("render");
    assert!(near(pixel(&img, 40, 35, 15), [0x10, 0x20, 0x30], 3));
}
