//! Analytic shadow geometry: the signed offset follows screen direction on both axes, blur
//! falls off with distance and stays inside its padded quad, and per-corner radii carve
//! only their own corner. Recovered from the removed `native/libvexart` tests.

mod common;

use common::*;
use vexart_core::{Color, CommandBuffer, Context, CornerRadii, LoadMode, Rect, Shadow, Size};

const SIZE: u32 = 64;
const BACKGROUND: [u8; 4] = [16, 16, 16, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

fn render(context: &mut Context, shadows: &[Shadow]) -> Vec<u8> {
    let mut commands = CommandBuffer::new();
    shadows.iter().for_each(|shadow| commands.push_shadow(shadow));
    let clear = Color::rgba(BACKGROUND[0], BACKGROUND[1], BACKGROUND[2], BACKGROUND[3]);
    context.render_to_rgba(SIZE, SIZE, LoadMode::Clear(clear), &commands).expect("render shadows")
}

fn at(pixels: &[u8], x: u32, y: u32) -> [u8; 4] {
    pixel(pixels, SIZE, x, y)
}

/// A shadow of the box at (`x`, `y`) sized `w` x `h`, offset and blurred, in a 64x64 target.
/// The quad is padded by `ceil(blur) * 2` like the frontend does.
fn cast(x: f32, y: f32, w: f32, h: f32, offset: [f32; 2], blur: f32, radii: [f32; 4], color: [u8; 4]) -> Shadow {
    let pad = blur.max(0.0).ceil() * 2.0;
    let left = x + offset[0].min(0.0) - pad;
    let top = y + offset[1].min(0.0) - pad;
    let right = x + w + offset[0].max(0.0) + pad;
    let bottom = y + h + offset[1].max(0.0) + pad;
    let size = SIZE as f32;
    Shadow {
        rect: Rect {
            x: left / size * 2.0 - 1.0,
            y: 1.0 - top / size * 2.0,
            w: (right - left) / size * 2.0,
            h: -((bottom - top) / size * 2.0),
        },
        color: Color::rgba(color[0], color[1], color[2], color[3]),
        radii: CornerRadii { tl: radii[0], tr: radii[1], br: radii[2], bl: radii[3] },
        size: Size { w, h },
        offset,
        blur,
    }
}

/// A 16x12 box whose clip-space rect starts at pixel row `top` and is `height` rows tall.
fn vertical(color: [u8; 4], top: f32, height: f32, offset_y: f32) -> Shadow {
    Shadow {
        rect: Rect { x: -0.25, y: 1.0 - top / SIZE as f32 * 2.0, w: 0.5, h: -height / SIZE as f32 * 2.0 },
        color: Color::rgba(color[0], color[1], color[2], color[3]),
        radii: CornerRadii::default(),
        size: Size { w: 16.0, h: 12.0 },
        offset: [0.0, offset_y],
        blur: 0.0,
    }
}

fn is_red(px: [u8; 4]) -> bool {
    px[0] > 200 && px[1] < 20 && px[2] < 20
}

#[test]
fn signed_y_offsets_follow_screen_direction() {
    let Some(mut context) = gpu() else { return };
    let positive = render(&mut context, &[vertical(RED, 20.0, 20.0, 8.0)]);
    assert_eq!(at(&positive, 32, 16), BACKGROUND, "+y must not paint above its source");
    assert!(is_red(at(&positive, 32, 32)));

    let both = render(&mut context, &[vertical(RED, 20.0, 20.0, 8.0), vertical(BLUE, 12.0, 20.0, -8.0)]);
    let above = at(&both, 32, 12);
    assert!(above[2] > 200 && above[0] < 20, "-y must paint above its source");
    assert!(is_red(at(&both, 32, 32)), "+y must paint below its source");
}

#[test]
fn horizontal_offsets_shift_the_shadow_both_ways() {
    let Some(mut context) = gpu() else { return };
    let right = render(&mut context, &[cast(24.0, 24.0, 16.0, 16.0, [8.0, 0.0], 0.0, [0.0; 4], RED)]);
    assert_eq!(at(&right, 28, 32), BACKGROUND, "+x leaves the left of the shifted rect empty");
    assert!(is_red(at(&right, 40, 32)));
    assert_eq!(at(&right, 52, 32), BACKGROUND);

    let left = render(&mut context, &[cast(24.0, 24.0, 16.0, 16.0, [-8.0, 0.0], 0.0, [0.0; 4], BLUE)]);
    assert_eq!(at(&left, 12, 32), BACKGROUND);
    let inside = at(&left, 24, 32);
    assert!(inside[2] > 200 && inside[0] < 20 && inside[1] < 20);
    assert_eq!(at(&left, 36, 32), BACKGROUND, "-x must not paint the un-offset source region");
}

#[test]
fn diagonal_negative_offset_stays_in_the_shifted_rect() {
    let Some(mut context) = gpu() else { return };
    let diagonal = render(&mut context, &[cast(24.0, 24.0, 16.0, 16.0, [-8.0, -8.0], 0.0, [0.0; 4], GREEN)]);
    let inside = at(&diagonal, 24, 24);
    assert!(inside[1] > 200 && inside[0] < 20 && inside[2] < 20);
    for (x, y) in [(36, 36), (12, 12), (24, 36), (36, 24)] {
        assert_eq!(at(&diagonal, x, y), BACKGROUND, "({x}, {y}) is outside the shifted rect");
    }
}

#[test]
fn blur_falls_off_and_is_bounded_by_its_padded_quad() {
    let Some(mut context) = gpu() else { return };
    let blurred = render(&mut context, &[cast(24.0, 24.0, 16.0, 16.0, [0.0, 0.0], 4.0, [0.0; 4], RED)]);
    let red = |x: u32| at(&blurred, x, 32)[0];
    assert!(red(32) > 240, "the middle of a blurred shadow is nearly opaque");
    assert!(red(32) >= red(41) && red(41) > red(43) && red(43) > red(46), "blur must decay with distance");
    assert!(red(46) >= BACKGROUND[0]);
    assert_eq!(at(&blurred, 58, 32), BACKGROUND, "nothing beyond the padding");

    // A fractional blur pads by ceil(2.5) * 2 and must not leak past that quad.
    let fractional = render(&mut context, &[cast(24.0, 24.0, 16.0, 16.0, [-4.0, -4.0], 2.5, [0.0; 4], RED)]);
    assert!(at(&fractional, 28, 28)[0] > 200);
    assert_eq!(at(&fractional, 4, 4), BACKGROUND);
}

#[test]
fn per_corner_radii_carve_only_their_own_corner() {
    let Some(mut context) = gpu() else { return };
    let rounded = render(&mut context, &[cast(20.0, 20.0, 24.0, 24.0, [0.0, 0.0], 0.0, [10.0, 0.0, 0.0, 0.0], RED)]);
    assert_eq!(at(&rounded, 20, 20), BACKGROUND, "the rounded top-left corner is carved out");
    assert!(at(&rounded, 21, 21)[0] < 30);
    for (x, y) in [(43, 21), (43, 43), (21, 43)] {
        assert!(is_red(at(&rounded, x, y)), "the sharp corner at ({x}, {y}) is painted");
    }
}
