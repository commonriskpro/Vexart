//! The separable backdrop blur response: dense, symmetric, bounded by its radius, and it
//! never darkens colour (coverage lives in alpha). Recovered from the removed
//! `native/libvexart` tests.

mod common;

use common::*;
use vexart_core::{BackdropFilter, Color, Context, LoadMode};

fn blur(context: &mut Context, source: &[u8], width: u32, radius: f32) -> Vec<u8> {
    let image = context.upload_image(source, width, 1).expect("upload");
    let filtered = context
        .filter_backdrop(image, BackdropFilter { blur: radius, ..BackdropFilter::IDENTITY })
        .expect("filter");
    let target = context.create_target(width, 1).expect("target");
    context.begin_layer(target, LoadMode::Clear(Color::TRANSPARENT)).unwrap();
    context.render_image_layer(target, filtered, 0.0, 0.0, width as f32, 1.0, 0, Color::TRANSPARENT).unwrap();
    context.end_layer(target).unwrap();
    let pixels = readback(context, target, width, 1);
    context.destroy_target(target).unwrap();
    context.remove_image(filtered).unwrap();
    context.remove_image(image).unwrap();
    pixels
}

#[test]
fn impulse_response_is_dense_symmetric_and_colour_safe() {
    let Some(mut context) = gpu() else { return };
    let width = 64u32;
    let center = width as usize / 2;
    let mut source = vec![0u8; (width * 4) as usize];
    source[center * 4..center * 4 + 4].copy_from_slice(&[255, 255, 255, 255]);
    let pixels = blur(&mut context, &source, width, 8.0);
    let alpha = pixels.chunks_exact(4).map(|px| px[3]).collect::<Vec<_>>();

    // The host RGB stays white; the Gaussian coverage is carried by alpha alone.
    for x in center - 8..=center + 8 {
        assert!(alpha[x] > 0, "the response has a gap at x={x}");
        assert!(pixels[x * 4] >= 253, "the blur darkened white at x={x}");
        assert_eq!(pixels[x * 4], pixels[x * 4 + 1]);
        assert_eq!(pixels[x * 4], pixels[x * 4 + 2]);
    }
    assert_eq!(alpha[center - 9], 0, "the response escaped the radius");
    assert_eq!(alpha[center + 9], 0, "the response escaped the radius");
    assert!(alpha[center - 1] > alpha[center - 8], "the response must decay away from the impulse");
    assert!(alpha[center] >= alpha[center - 1], "the centre is the strongest response");
    for distance in 1..=8 {
        let (left, right) = (alpha[center - distance] as i16, alpha[center + distance] as i16);
        assert!((left - right).abs() <= 2, "asymmetric response at distance {distance}");
    }
}

#[test]
fn blurring_a_uniform_row_changes_nothing() {
    let Some(mut context) = gpu() else { return };
    let width = 64u32;
    let uniform = [31u8, 79, 127, 255].repeat(width as usize);
    let pixels = blur(&mut context, &uniform, width, 8.0);
    for px in pixels.chunks_exact(4) {
        assert!(px[0].abs_diff(31) <= 1 && px[1].abs_diff(79) <= 1 && px[2].abs_diff(127) <= 1);
        assert_eq!(px[3], 255);
    }
}
