//! The transformed-image coverage shader: axis-aligned quads stay hard-edged, a diagonal
//! quad gets an analytic coverage ramp. Recovered from the removed `native/libvexart` tests.

mod common;

use common::*;
use vexart_core::{Color, ImageQuad};

fn render(source: (u32, u32), target: (u32, u32), quad: ImageQuad) -> Option<Vec<u8>> {
    let mut context = gpu()?;
    let image = upload_uniform(&mut context, [255, 0, 0, 255], source.0, source.1);
    let pixels = render_image_quad(&mut context, image, target, Color::TRANSPARENT, &quad);
    context.remove_image(image).expect("remove image");
    Some(pixels)
}

#[test]
fn identity_preserves_opaque_edges() {
    let Some(pixels) = render(
        (4, 4),
        (8, 8),
        ImageQuad { corners: [[-1.0, 1.0], [1.0, 1.0], [-1.0, -1.0], [1.0, -1.0]], opacity: 1.0, ..Default::default() },
    ) else {
        return;
    };
    assert!(
        pixels.chunks_exact(4).all(|px| px == [255, 0, 0, 255]),
        "an identity transform must stay opaque at every target edge"
    );
}

#[test]
fn ninety_degree_rotation_preserves_opaque_edges() {
    // A 32x16 image rotated 90 degrees about the centre of a 64x64 target.
    let Some(pixels) = render(
        (32, 16),
        (64, 64),
        ImageQuad { corners: [[0.25, 0.5], [0.25, -0.5], [-0.25, 0.5], [-0.25, -0.5]], opacity: 1.0, ..Default::default() },
    ) else {
        return;
    };
    let alpha = pixels.chunks_exact(4).map(|px| px[3]).filter(|&a| a != 0).collect::<Vec<_>>();
    assert_eq!(alpha.len(), 32 * 16, "the rotation must cover exactly the expected rectangle");
    assert!(alpha.iter().all(|&a| a == 255), "an axis-aligned rotation must not make edges translucent");
}

#[test]
fn diagonal_rotation_produces_a_coverage_ramp() {
    let d = std::f32::consts::FRAC_1_SQRT_2;
    let Some(pixels) = render(
        (32, 32),
        (64, 64),
        ImageQuad { corners: [[0.0, d], [d, 0.0], [-d, 0.0], [0.0, -d]], opacity: 1.0, ..Default::default() },
    ) else {
        return;
    };
    assert!(pixels.chunks_exact(4).any(|px| (1..=254).contains(&px[3])), "a diagonal edge needs partial coverage");
    assert!(pixels.chunks_exact(4).any(|px| px[3] == 255), "the interior must stay fully covered");
}
