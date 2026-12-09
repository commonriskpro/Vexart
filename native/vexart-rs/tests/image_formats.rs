//! Image formats and animation. Headless (no GPU): the decode, the natural size and the
//! animation clock are checked; pixels on the GPU are covered by `tests/media.rs`.

mod common;

use common::app;
use image::{codecs::gif::{GifEncoder, Repeat}, Delay, Frame, ImageEncoder, RgbaImage};
use std::time::{Duration, Instant};
use vexart_rs::{boxed, image as image_node, App, NodeId};

fn tmp(name: &str) -> String {
    format!("{}/{name}", env!("CARGO_TARGET_TMPDIR"))
}

fn picture(w: u32, h: u32) -> RgbaImage {
    RgbaImage::from_fn(w, h, |x, _| if x < w / 2 { image::Rgba([255, 0, 0, 255]) } else { image::Rgba([0, 0, 255, 255]) })
}

fn natural_size(path: String) -> Option<[u32; 2]> {
    let mut a = app(200, 100, move || boxed().child(image_node(path)));
    a.update();
    assert!(a.wait_media(5000), "the decode finished");
    let n = a.tree().children(common::scene_root(&a)).next().unwrap();
    let img = a.tree().node(n).unwrap().ext().and_then(|e| e.image.as_ref()).unwrap();
    (img.state == vexart_rs::media::State::Ready).then_some(img.size)
}

#[test]
fn test_png_and_jpeg_still_decode() {
    picture(30, 10).save(tmp("fmt.png")).unwrap();
    assert_eq!(natural_size(tmp("fmt.png")), Some([30, 10]));
    image::DynamicImage::ImageRgba8(picture(24, 12)).to_rgb8().save(tmp("fmt.jpg")).unwrap();
    assert_eq!(natural_size(tmp("fmt.jpg")), Some([24, 12]));
}

#[test]
fn test_the_format_comes_from_the_content_not_the_extension() {
    picture(16, 8).save(tmp("really-a-png.bin")).unwrap_or_else(|_| {
        // `save` needs a known extension: write the PNG through a memory buffer instead.
        let mut bytes = Vec::new();
        image::codecs::png::PngEncoder::new(&mut bytes).write_image(picture(16, 8).as_raw(), 16, 8, image::ExtendedColorType::Rgba8).unwrap();
        std::fs::write(tmp("really-a-png.bin"), bytes).unwrap();
    });
    assert_eq!(natural_size(tmp("really-a-png.bin")), Some([16, 8]));
}

#[cfg(feature = "image-webp")]
#[test]
fn test_webp_decodes() {
    picture(20, 10).save(tmp("fmt.webp")).unwrap();
    assert_eq!(natural_size(tmp("fmt.webp")), Some([20, 10]));
}

#[cfg(feature = "image-bmp")]
#[test]
fn test_bmp_decodes() {
    picture(18, 9).save(tmp("fmt.bmp")).unwrap();
    assert_eq!(natural_size(tmp("fmt.bmp")), Some([18, 9]));
}

#[cfg(feature = "image-ico")]
#[test]
fn test_ico_decodes() {
    picture(32, 32).save(tmp("fmt.ico")).unwrap();
    assert_eq!(natural_size(tmp("fmt.ico")), Some([32, 32]));
}

#[cfg(feature = "image-tiff")]
#[test]
fn test_tiff_decodes() {
    picture(22, 11).save(tmp("fmt.tiff")).unwrap();
    assert_eq!(natural_size(tmp("fmt.tiff")), Some([22, 11]));
}

#[test]
fn test_a_corrupt_file_fails_without_taking_the_app_down() {
    std::fs::write(tmp("broken.png"), b"not an image").unwrap();
    assert_eq!(natural_size(tmp("broken.png")), None);
}

fn write_gif(path: &str, frames: &[([u8; 4], u32)]) {
    let file = std::fs::File::create(path).unwrap();
    let mut enc = GifEncoder::new(file);
    enc.set_repeat(Repeat::Infinite).unwrap();
    for (rgba, ms) in frames {
        let img = RgbaImage::from_pixel(8, 6, image::Rgba(*rgba));
        enc.encode_frame(Frame::from_parts(img, 0, 0, Delay::from_numer_denom_ms(*ms, 1))).unwrap();
    }
}

fn gif_app(path: String) -> (App, NodeId) {
    let mut a = app(200, 100, move || boxed().child(image_node(path)));
    a.update();
    assert!(a.wait_media(5000));
    let n = a.tree().children(common::scene_root(&a)).next().unwrap();
    (a, n)
}

#[test]
fn test_an_animated_gif_advances_frames_by_their_delays_and_loops() {
    write_gif(&tmp("anim.gif"), &[([255, 0, 0, 255], 100), ([0, 255, 0, 255], 200), ([0, 0, 255, 255], 100)]);
    let (mut a, n) = gif_app(tmp("anim.gif"));
    let t0 = Instant::now();
    assert_eq!(a.image_frame(n), Some(0), "playback starts on the first frame");
    let size = a.tree().node(n).unwrap().ext().and_then(|e| e.image.as_ref()).map(|i| i.size);
    assert_eq!(size, Some([8, 6]));
    let due = a.next_animation_in(t0).expect("an animation is running");
    assert!(due <= Duration::from_millis(100), "the next frame is due within the first delay: {due:?}");
    let at = |a: &mut App, ms: u64| {
        a.advance_animations_to(t0 + Duration::from_millis(ms));
        a.image_frame(n)
    };
    // The clock started a moment after t0 (decode time), so probe well inside each frame.
    assert_eq!(at(&mut a, 150), Some(1), "100 ms later the second frame");
    assert_eq!(at(&mut a, 330), Some(2), "after 100 + 200 ms the third");
    assert_eq!(at(&mut a, 450), Some(0), "it loops back to the first");
}

#[test]
fn test_a_still_gif_is_a_still_image_and_a_zero_delay_plays_as_one_hundred_milliseconds() {
    write_gif(&tmp("still.gif"), &[([255, 0, 0, 255], 0)]);
    let (a, n) = gif_app(tmp("still.gif"));
    assert_eq!(a.image_frame(n), None, "one frame is not an animation");
    assert!(a.next_animation_in(Instant::now()).is_none(), "nothing wakes the run loop for a still image");
    write_gif(&tmp("zero.gif"), &[([255, 0, 0, 255], 0), ([0, 255, 0, 255], 0)]);
    let (mut a, n) = gif_app(tmp("zero.gif"));
    let t0 = Instant::now();
    let due = a.next_animation_in(t0).unwrap();
    assert!(due > Duration::from_millis(40) && due <= Duration::from_millis(100), "a 0 ms delay became 100 ms: {due:?}");
    a.advance_animations_to(t0 + Duration::from_millis(130));
    assert_eq!(a.image_frame(n), Some(1));
}

#[test]
fn test_two_nodes_with_one_animated_file_share_it_and_removing_both_stops_the_clock() {
    write_gif(&tmp("shared.gif"), &[([255, 0, 0, 255], 100), ([0, 255, 0, 255], 100)]);
    let p = tmp("shared.gif");
    let mut a = app(200, 100, move || boxed().row().children((image_node(p.clone()), image_node(p.clone()))));
    a.update();
    assert!(a.wait_media(5000));
    let kids: Vec<_> = a.tree().children(common::scene_root(&a)).collect();
    a.advance_animations_to(Instant::now() + Duration::from_millis(150));
    assert_eq!((a.image_frame(kids[0]), a.image_frame(kids[1])), (Some(1), Some(1)), "both nodes show the same frame");
    for k in kids {
        a.tree_mut().remove(k);
    }
    a.update();
    assert!(a.next_animation_in(Instant::now()).is_none(), "no node left: the animation and its textures are released");
}
