//! The separable backdrop blur response: dense, symmetric, bounded by its radius, and it
//! never darkens colour (coverage lives in alpha). Recovered from the removed
//! `native/libvexart` tests. The wide blurs run on a coarser grid (a box average down, the Gaussian
//! on the grid, a bilinear upsample: `BlurPlan`, factor 2 to 8); the tests at the end pin what that
//! must not change: a uniform image of any size stays as it is, the response is centred (no
//! half-texel shift), and an edge is an edge.

mod common;

use common::*;
use vexart_core::{BackdropFilter, Color, Context, LoadMode};

fn blur(context: &mut Context, source: &[u8], width: u32, radius: f32) -> Vec<u8> {
    blur_image(context, source, width, 1, radius)
}

fn blur_image(context: &mut Context, source: &[u8], width: u32, height: u32, radius: f32) -> Vec<u8> {
    let image = context.upload_image(source, width, height).expect("upload");
    let filtered = context
        .filter_backdrop(image, BackdropFilter { blur: radius, ..BackdropFilter::IDENTITY })
        .expect("filter");
    let target = context.create_target(width, height).expect("target");
    context.begin_layer(target, LoadMode::Clear(Color::TRANSPARENT)).unwrap();
    context.render_image_layer(target, filtered, 0.0, 0.0, width as f32, height as f32, 0, Color::TRANSPARENT).unwrap();
    context.end_layer(target).unwrap();
    let pixels = readback(context, target, width, height);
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

/// One radius of every grid factor (2 to 8) and the full-resolution kernel.
const RADII: [f32; 8] = [6.0, 9.0, 12.0, 16.0, 20.0, 24.0, 28.0, 32.0];

#[test]
fn a_uniform_image_is_unchanged_whatever_its_size_and_grid() {
    let Some(mut context) = gpu() else { return };
    // Sizes that are not a multiple of any factor, smaller than it in one or both directions, and
    // a single texel: the last block repeats the edge texel, so the average is still the colour.
    for (w, h) in [(1u32, 1u32), (3, 2), (1, 40), (7, 1), (13, 5), (33, 17), (61, 37), (100, 3)] {
        let uniform = [31u8, 79, 127, 255].repeat((w * h) as usize);
        for radius in RADII {
            let pixels = blur_image(&mut context, &uniform, w, h, radius);
            for (i, px) in pixels.chunks_exact(4).enumerate() {
                assert!(
                    px[0].abs_diff(31) <= 1 && px[1].abs_diff(79) <= 1 && px[2].abs_diff(127) <= 1 && px[3] == 255,
                    "{w}x{h} radius {radius}: texel {i} is {px:?}"
                );
            }
        }
    }
}

#[test]
fn a_step_edge_blurs_symmetrically_and_the_image_edges_repeat_for_every_grid() {
    let Some(mut context) = gpu() else { return };
    // 64 x 3, black left half, white right half. The blur of a step is antisymmetric about the step
    // (`v[x] + v[63 - x] = 255`): a half-texel shift of the grid, of the box or of the upsample
    // breaks it by several levels. Beyond the kernel the image's edge texels repeat, so the ends
    // stay at the colour of their side.
    let (w, h) = (64u32, 3u32);
    let source: Vec<u8> = (0..h).flat_map(|_| (0..w).flat_map(|x| if x < w / 2 { [0u8, 0, 0, 255] } else { [255, 255, 255, 255] })).collect();
    for radius in RADII {
        let pixels = blur_image(&mut context, &source, w, h, radius);
        let row: Vec<i32> = (0..w as usize).map(|x| i32::from(pixels[x * 4])).collect();
        for x in 0..w as usize {
            assert!((row[x] + row[w as usize - 1 - x] - 255).abs() <= 3, "radius {radius}: x={x} {} + {} is not antisymmetric", row[x], row[w as usize - 1 - x]);
        }
        assert!(row.windows(2).all(|p| p[1] >= p[0] - 1), "radius {radius}: the edge is monotone {row:?}");
        let reach = (radius * 0.5 * 2.0) as usize;
        assert!(row[0] <= 255 / 2 && row[w as usize / 2 - 1] > 60 && row[w as usize / 2 - 1] < 140, "radius {radius}: the step is half way across: {row:?}");
        if w as usize / 2 > reach + 2 {
            assert!(row[0] <= 3 && row[w as usize - 1] >= 252, "radius {radius}: far from the step the colour is the side's: {row:?}");
        }
    }
}

#[test]
fn the_response_of_a_wide_blur_is_dense_symmetric_and_bounded_by_its_grid() {
    let Some(mut context) = gpu() else { return };
    // The blur is not shift invariant at the scale of its grid (a one texel impulse is a different
    // fraction of a block depending on where it sits), so the impulse is one whole block: `factor`
    // texels starting at a multiple of every factor (96).
    let width = 192u32;
    let start = 96usize;
    for (radius, factor) in [(10.0f32, 2usize), (16.0, 4), (24.0, 6), (32.0, 8)] {
        let mut source = vec![0u8; (width * 4) as usize];
        for x in start..start + factor {
            source[x * 4..x * 4 + 4].copy_from_slice(&[255, 255, 255, 255]);
        }
        let pixels = blur(&mut context, &source, width, radius);
        let alpha: Vec<i16> = pixels.chunks_exact(4).map(|px| i16::from(px[3])).collect();
        // The kernel reaches `radius` from the block's centre (its tails are under one level of 8
        // bits beyond three quarters of that); the box average and the interpolation add up to one
        // and a half grid texels each way.
        let mirror = |x: usize| 2 * start + factor - 1 - x;
        let reach = radius as usize;
        let dense = reach * 3 / 4;
        let bound = reach + factor * 3 / 2 + factor;
        let centre = start + factor / 2;
        for x in centre - dense..centre + dense {
            assert!(alpha[x] > 0, "radius {radius}: the response has a gap at x={x}");
            assert!(pixels[x * 4] >= 253, "radius {radius}: the blur darkened white at x={x}");
        }
        assert_eq!(alpha[centre - bound - 1], 0, "radius {radius}: the response escaped the grid's reach");
        assert_eq!(alpha[centre + bound], 0, "radius {radius}: the response escaped the grid's reach");
        for x in centre - bound..centre + bound {
            assert!((alpha[x] - alpha[mirror(x)]).abs() <= 2, "radius {radius}: asymmetric response at x={x}: {} against {}", alpha[x], alpha[mirror(x)]);
        }
        assert!(alpha[centre] >= alpha[centre - factor] && alpha[centre - factor] > alpha[centre - reach / 2] && alpha[centre - reach / 2] > alpha[centre - reach], "radius {radius}: the response decays away from the impulse");
    }
}
