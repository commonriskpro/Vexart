//! Straight vs premultiplied alpha across targets, copies, filters and masks. A target stores
//! premultiplied colour; everything that leaves a target (copy to image, readback, filter,
//! mask) must hand back straight RGBA, and compositing one target onto another must use the
//! premultiplied blend factors. Recovered from the removed `native/libvexart` tests.

mod common;

use common::*;
use vexart_core::{BackdropFilter, Color, Context, ImageId, ImageQuad, LoadMode, Radii, RoundedMask, TargetId};

const SIZE: u32 = 4;
const BACKGROUND: Color = Color::from_rgba_u32(0x0a141eff);

fn center(pixels: &[u8]) -> [u8; 4] {
    pixel(pixels, SIZE, SIZE / 2, SIZE / 2)
}

fn expect_near(actual: [u8; 4], expected: [u8; 4], tolerance: u8) {
    for (a, e) in actual.into_iter().zip(expected) {
        assert!(a.abs_diff(e) <= tolerance, "{actual:?} differs from {expected:?} by more than {tolerance}");
    }
}

fn render_and_read(context: &mut Context, image: ImageId, clear: Color) -> Vec<u8> {
    let target = render_image(context, image, SIZE, SIZE, clear);
    let pixels = readback(context, target, SIZE, SIZE);
    context.destroy_target(target).unwrap();
    pixels
}

fn copy_target(context: &mut Context, target: TargetId) -> ImageId {
    context.copy_region_to_image(target, 0, 0, SIZE, SIZE).expect("copy region")
}

/// `source` composited as a retained layer onto a fresh `size` target cleared to `clear`.
fn render_target_transform(context: &mut Context, source: TargetId, size: u32, clear: Color, quad: ImageQuad) -> Vec<u8> {
    let target = context.create_target(size, size).unwrap();
    context.begin_layer(target, LoadMode::Clear(clear)).unwrap();
    context.update_uniform(target, source, &quad, clear).unwrap();
    context.end_layer(target).unwrap();
    let pixels = readback(context, target, size, size);
    context.destroy_target(target).unwrap();
    pixels
}

fn full_quad(opacity: f32) -> ImageQuad {
    ImageQuad { corners: [[-1.0, -1.0], [1.0, -1.0], [-1.0, 1.0], [1.0, 1.0]], opacity, ..Default::default() }
}

#[test]
fn target_copies_filters_and_masks_preserve_straight_image_colour() {
    let Some(mut context) = gpu() else { return };
    let source = upload_uniform(&mut context, [200, 100, 50, 128], SIZE, SIZE);
    let source_target = render_image(&mut context, source, SIZE, SIZE, Color::TRANSPARENT);
    let copied = copy_target(&mut context, source_target);

    // Copying a target back to an image, and reading the rendered target out, both give
    // straight RGBA, not the target's premultiplied storage.
    expect_near(center(&render_and_read(&mut context, copied, Color::TRANSPARENT)), [200, 100, 50, 128], 2);

    // A copy of a copy goes through the same conventions and composites over a background.
    let again = {
        let target = render_image(&mut context, copied, SIZE, SIZE, Color::TRANSPARENT);
        let image = copy_target(&mut context, target);
        context.destroy_target(target).unwrap();
        image
    };
    expect_near(center(&render_and_read(&mut context, again, BACKGROUND)), [105, 60, 40, 255], 3);

    // Compositing a retained target reads its premultiplied texels directly, so it needs
    // premultiplied blend factors.
    let over = render_target_transform(&mut context, source_target, SIZE, BACKGROUND, full_quad(1.0));
    expect_near(center(&over), [105, 60, 40, 255], 3);
    let half = render_target_transform(&mut context, source_target, SIZE, BACKGROUND, full_quad(0.5));
    expect_near(center(&half), [58, 40, 35, 255], 3);

    // A rotated retained target keeps a partial edge ramp and never darkens the destination.
    let d = std::f32::consts::FRAC_1_SQRT_2;
    let rotated = render_target_transform(
        &mut context,
        source_target,
        8,
        BACKGROUND,
        ImageQuad { corners: [[0.0, d], [d, 0.0], [-d, 0.0], [0.0, -d]], opacity: 1.0, ..Default::default() },
    );
    let blue = rotated.chunks_exact(4).map(|px| px[2]).collect::<Vec<_>>();
    assert!(blue.iter().any(|&b| b > 30 && b < 40), "the rotated edge must keep a partial ramp");
    assert!(blue.iter().all(|&b| b >= 30), "a premultiplied rotated target must not darken the destination");

    // Filters and masks take straight images in and give straight images out.
    let filtered = context
        .filter_backdrop(copied, BackdropFilter { grayscale: 100.0, ..BackdropFilter::IDENTITY })
        .expect("filter");
    expect_near(center(&render_and_read(&mut context, filtered, BACKGROUND)), [63, 68, 73, 255], 4);
    let masked = context
        .mask_rounded_rect(copied, &RoundedMask { radii: Radii::Uniform(0.0), region: None })
        .expect("mask");
    expect_near(center(&render_and_read(&mut context, masked, BACKGROUND)), [105, 60, 40, 255], 3);

    context.destroy_target(source_target).unwrap();
    for image in [masked, filtered, again, copied, source] {
        context.remove_image(image).unwrap();
    }
}
