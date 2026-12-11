//! Box shadow accuracy: the GPU result against a CPU model of the exact Gaussian-blurred
//! rounded rectangle. Run with `cargo test --profile fast -p vexart-core --features gpu-tests --test shadow_accuracy -- --nocapture`.
//!
//! The reference rasterises the rounded rectangle (per-corner radii) as a 4x supersampled
//! coverage mask, blurs it with a separable Gaussian of `sigma = blur / 2` in `f64` at that
//! resolution, and reads the value at the middle of each pixel. The shader point-samples the
//! continuous blur at the pixel centre, so this is the same quantity up to the mask's
//! discretisation, which is far below one 8-bit level for the blurs tested.
//!
//! The previous shader (`exp(-max(sd, 0)^2 / (2 sigma^2))`, `sigma = max(blur / 2, 0.75)`, a quad
//! padded by `ceil(blur) * 2`) is replayed on the CPU against the same reference and printed, so
//! the improvement is measured, not asserted from the formula.
//!
//! Pixels are the red channel of a white shadow over opaque black, in 8-bit levels.
#![cfg(feature = "gpu-tests")]

mod common;

use common::*;
use vexart_core::{Color, CommandBuffer, CornerRadii, LoadMode, Rect, Shadow, Size};

const W: usize = 176;
const H: usize = 144;
/// Supersampling factor of the reference mask (even, so a pixel's centre is a grid line).
const S: usize = 4;

/// Largest error (8-bit levels) the engine may have against the exact blur, and the mean over the
/// pixels either side shows a shadow in. The shader is an approximation at rounded corners (a
/// sharp box is within 0.7 level, rounding of the erf polynomial): measured max 0.7 to 20.7, the
/// largest on a pill (`r = h / 2`, a corner as wide as the box) and 10 to 14 on the usual
/// rounded-box cases; mean 0.2 to 3.0. The exact row-integral shader this replaced had max 3.1
/// and mean 0.25 to 0.9 but cost +76 % on a scene of 400 shadows. Both are an order of magnitude
/// closer than the Gaussian-of-SDF falloff of the original (max 150 to 204, mean 29 to 63).
const MAX_ERR: f64 = 24.0;
const MEAN_ERR: f64 = 3.5;
/// How many times closer than the original falloff the shader must be, in max and in mean error.
const BETTER_THAN_OLD: f64 = 6.0;

struct Case {
    name: &'static str,
    /// Box left, top, width, height in pixels.
    rect: [f32; 4],
    /// Top-left, top-right, bottom-right, bottom-left.
    radii: [f32; 4],
    blur: f32,
}

#[rustfmt::skip]
const CASES: &[Case] = &[
    Case { name: "rounded 8, blur 8",               rect: [64.0, 52.0, 48.0, 32.0], radii: [8.0; 4],                    blur: 8.0 },
    Case { name: "square, blur 12",                  rect: [48.0, 40.0, 80.0, 56.0], radii: [0.0; 4],                    blur: 12.0 },
    Case { name: "circle r=32, blur 6",              rect: [56.0, 40.0, 64.0, 64.0], radii: [32.0; 4],                   blur: 6.0 },
    Case { name: "mixed radii, blur 16",             rect: [48.0, 44.0, 80.0, 40.0], radii: [20.0, 4.0, 12.0, 0.0],      blur: 16.0 },
    Case { name: "box smaller than blur, blur 24",   rect: [76.0, 64.0, 24.0, 16.0], radii: [6.0; 4],                    blur: 24.0 },
    Case { name: "large radius, blur 28",            rect: [58.0, 48.0, 60.0, 40.0], radii: [16.0; 4],                   blur: 28.0 },
    Case { name: "rounded 10, blur 4",               rect: [64.0, 52.0, 48.0, 32.0], radii: [10.0; 4],                   blur: 4.0 },
    Case { name: "fractional blur 2.5, rounded 6",   rect: [64.0, 52.0, 48.0, 32.0], radii: [6.0; 4],                    blur: 2.5 },
    Case { name: "pill (r=h/2), blur 10",            rect: [48.0, 60.0, 80.0, 24.0], radii: [12.0; 4],                   blur: 10.0 },
];

fn sd_round_rect(px: f64, py: f64, rect: [f32; 4], radii: [f32; 4]) -> f64 {
    let (cx, cy) = (f64::from(rect[0] + rect[2] * 0.5), f64::from(rect[1] + rect[3] * 0.5));
    let (hx, hy) = (f64::from(rect[2]) * 0.5, f64::from(rect[3]) * 0.5);
    let (x, y) = (px - cx, py - cy);
    let r = f64::from(match (x >= 0.0, y >= 0.0) {
        (false, false) => radii[0],
        (true, false) => radii[1],
        (true, true) => radii[2],
        (false, true) => radii[3],
    });
    let (qx, qy) = (x.abs() - (hx - r), y.abs() - (hy - r));
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
}

/// One Gaussian pass of the `width x height` array `a`, along x or (`vertical`) along y.
fn blur_1d(a: &[f64], width: usize, height: usize, sigma: f64, vertical: bool) -> Vec<f64> {
    if sigma <= 0.0 {
        return a.to_vec();
    }
    let radius = (5.0 * sigma).ceil() as isize;
    let kernel: Vec<f64> = (-radius..=radius).map(|i| (-0.5 * (i as f64 / sigma).powi(2)).exp()).collect();
    let norm: f64 = kernel.iter().sum();
    let mut out = vec![0.0; a.len()];
    let (len, lines) = if vertical { (height, width) } else { (width, height) };
    for line in 0..lines {
        for pos in 0..len {
            // Taps that land inside the array only.
            let first = (pos as isize - radius).max(0) as usize;
            let last = (pos as isize + radius).min(len as isize - 1) as usize;
            let mut acc = 0.0;
            for at in first..=last {
                let w = kernel[(at as isize - pos as isize + radius) as usize];
                acc += w * if vertical { a[at * width + line] } else { a[line * width + at] };
            }
            let index = if vertical { pos * width + line } else { line * width + pos };
            out[index] = acc / norm;
        }
    }
    out
}

/// The blurred coverage per pixel in `[0, 1]`. `pixel_box` averages the whole `S x S` block of a
/// pixel (what a box-filtered rasteriser shows) instead of sampling its centre.
fn reference(case: &Case, pixel_box: bool) -> Vec<f64> {
    let (hw, hh) = (W * S, H * S);
    let mut mask = vec![0.0; hw * hh];
    for hy in 0..hh {
        for hx in 0..hw {
            let (px, py) = ((hx as f64 + 0.5) / S as f64, (hy as f64 + 0.5) / S as f64);
            if sd_round_rect(px, py, case.rect, case.radii) <= 0.0 {
                mask[hy * hw + hx] = 1.0;
            }
        }
    }
    let sigma = f64::from(case.blur) * 0.5 * S as f64;
    let mask = blur_1d(&blur_1d(&mask, hw, hh, sigma, false), hw, hh, sigma, true);
    let (lo, hi) = if pixel_box { (0, S) } else { (S / 2 - 1, S / 2 + 1) };
    let mut out = vec![0.0; W * H];
    for y in 0..H {
        for x in 0..W {
            let mut acc = 0.0;
            for dy in lo..hi {
                for dx in lo..hi {
                    acc += mask[(y * S + dy) * hw + x * S + dx];
                }
            }
            out[y * W + x] = acc / ((hi - lo) * (hi - lo)) as f64;
        }
    }
    out
}

/// The shader this one replaced, evaluated at pixel centres with its quad padding.
fn old_shader(case: &Case) -> Vec<f64> {
    let blur = f64::from(case.blur);
    let pad = blur.ceil() * 2.0;
    let sigma = (blur * 0.5).max(0.75);
    let [x, y, w, h] = case.rect.map(f64::from);
    let mut out = vec![0.0; W * H];
    for py in 0..H {
        for px in 0..W {
            let (cx, cy) = (px as f64 + 0.5, py as f64 + 0.5);
            if cx < x - pad || cx > x + w + pad || cy < y - pad || cy > y + h + pad {
                continue;
            }
            let dist = sd_round_rect(cx, cy, case.rect, case.radii).max(0.0);
            let alpha = (-(dist * dist) / (2.0 * sigma * sigma)).exp();
            out[py * W + px] = if alpha <= 0.001 { 0.0 } else { alpha };
        }
    }
    out
}

/// A white shadow of the box, offset and blurred, over its padded quad (the padding the
/// frontend computes: `ceil(1.5 * blur) + 1`).
fn shadow(rect: [f32; 4], radii: [f32; 4], offset: [f32; 2], blur: f32) -> Shadow {
    let pad = (blur.max(0.0) * 1.5).ceil() + 1.0;
    let [x, y, w, h] = rect;
    let left = x + offset[0].min(0.0) - pad;
    let top = y + offset[1].min(0.0) - pad;
    let right = x + w + offset[0].max(0.0) + pad;
    let bottom = y + h + offset[1].max(0.0) + pad;
    let (tw, th) = (W as f32, H as f32);
    Shadow {
        rect: Rect { x: left / tw * 2.0 - 1.0, y: 1.0 - top / th * 2.0, w: (right - left) / tw * 2.0, h: -((bottom - top) / th * 2.0) },
        color: Color::rgba(255, 255, 255, 255),
        radii: CornerRadii { tl: radii[0], tr: radii[1], br: radii[2], bl: radii[3] },
        size: Size { w, h },
        offset,
        blur,
    }
}

fn engine(context: &mut vexart_core::Context, shadow: &Shadow) -> Vec<f64> {
    let mut commands = CommandBuffer::new();
    commands.push_shadow(shadow);
    let black = Color::rgba(0, 0, 0, 255);
    let pixels = context.render_to_rgba(W as u32, H as u32, LoadMode::Clear(black), &commands).expect("render shadow");
    pixels.chunks_exact(4).map(|p| f64::from(p[0]) / 255.0).collect()
}

/// `(max, mean)` absolute difference in 8-bit levels; the mean is over the pixels where either
/// side is at least one level (the shadow's support), so empty corners do not dilute it.
fn error(a: &[f64], b: &[f64]) -> (f64, f64) {
    let mut max = 0.0f64;
    let (mut sum, mut count) = (0.0, 0usize);
    for (x, y) in a.iter().zip(b) {
        let d = (x - y).abs() * 255.0;
        max = max.max(d);
        if x.max(*y) * 255.0 >= 1.0 {
            sum += d;
            count += 1;
        }
    }
    (max, sum / count.max(1) as f64)
}

#[test]
fn the_shadow_matches_the_gaussian_blurred_rounded_rect() {
    let Some(mut context) = gpu() else { return };
    let mut failures = Vec::new();
    eprintln!("{:<34} {:>22} {:>22}", "case", "new max / mean", "old max / mean");
    for case in CASES {
        let want = reference(case, false);
        let got = engine(&mut context, &shadow(case.rect, case.radii, [0.0, 0.0], case.blur));
        let old = old_shader(case);
        let (max, mean) = error(&got, &want);
        let (old_max, old_mean) = error(&old, &want);
        let signed: f64 = got.iter().zip(&want).filter(|(a, b)| a.max(**b) * 255.0 >= 1.0).map(|(a, b)| (a - b) * 255.0).sum::<f64>() / got.iter().zip(&want).filter(|(a, b)| a.max(**b) * 255.0 >= 1.0).count() as f64;
        let worst = got.iter().zip(&want).enumerate().max_by(|a, b| (a.1.0 - a.1.1).abs().total_cmp(&(b.1.0 - b.1.1).abs())).map(|(i, (g, w))| (i % W, i / W, g * 255.0, w * 255.0)).unwrap();
        eprintln!("{:<34} {max:>10.2} /{mean:>9.3} {old_max:>10.2} /{old_mean:>9.3}  signed {signed:.3} worst {worst:?}", case.name);
        if max > MAX_ERR || mean > MEAN_ERR {
            failures.push(format!("{}: max {max:.2} (limit {MAX_ERR}), mean {mean:.3} (limit {MEAN_ERR})", case.name));
        }
        // The point of the closed form: it is many times closer than the old falloff.
        if max * BETTER_THAN_OLD > old_max || mean * BETTER_THAN_OLD > old_mean {
            failures.push(format!("{}: not clearly better than the old shader", case.name));
        }
    }
    assert!(failures.is_empty(), "shadow accuracy: {failures:#?}");
}

/// The shadow of an offset box is the same blur shifted: the quad bookkeeping (negative and
/// positive offsets, fractional box position) must not move it.
#[test]
fn an_offset_shadow_is_the_unshifted_one_moved() {
    let Some(mut context) = gpu() else { return };
    let case = &CASES[0];
    for offset in [[6.0f32, 4.0], [-6.0, -4.0], [5.5, -3.25]] {
        let mut shifted = Case { name: "shifted", rect: case.rect, radii: case.radii, blur: case.blur };
        shifted.rect[0] += offset[0];
        shifted.rect[1] += offset[1];
        let want = reference(&shifted, false);
        let got = engine(&mut context, &shadow(case.rect, case.radii, offset, case.blur));
        let (max, mean) = error(&got, &want);
        eprintln!("offset {offset:?}: max {max:.2} mean {mean:.3}");
        assert!(max <= MAX_ERR && mean <= MEAN_ERR, "offset {offset:?}: max {max:.2} mean {mean:.3}");
    }
}

/// A blur of zero is the crisp anti-aliased shape: no division by zero, nothing outside the
/// edge's one-pixel fringe, a solid inside, and within a few levels of a box-filtered raster.
#[test]
fn zero_blur_is_a_crisp_anti_aliased_shape() {
    let Some(mut context) = gpu() else { return };
    let case = Case { name: "zero blur", rect: [60.25, 50.5, 50.0, 30.0], radii: [12.0, 12.0, 4.0, 0.0], blur: 0.0 };
    let want = reference(&case, true);
    let got = engine(&mut context, &shadow(case.rect, case.radii, [0.0, 0.0], 0.0));
    assert!(got.iter().all(|v| v.is_finite()));
    let (max, mean) = error(&got, &want);
    let worst = got.iter().zip(&want).enumerate().max_by(|a, b| (a.1.0 - a.1.1).abs().total_cmp(&(b.1.0 - b.1.1).abs())).map(|(i, (g, w))| (i % W, i / W, g * 255.0, w * 255.0)).unwrap();
    eprintln!("zero blur against a box-filtered raster: max {max:.2} mean {mean:.3} worst {worst:?}");
    // A Gaussian pixel filter is not the box filter: about 12 levels apart on a straight edge,
    // up to 24 where the edge is a corner arc (measured 23.5; the box-filtered mask is the other
    // side of that difference). Averaged over the shape's support it is under 2 levels.
    assert!(max <= 28.0 && mean <= 2.0, "max {max:.2} mean {mean:.3}");
    // Solid inside, empty well outside, and an edge no wider than the pixel's fringe.
    assert!(got[65 * W + 85] > 0.99, "the inside is solid");
    assert_eq!(got[20 * W + 20], 0.0);
    let row = 65 * W;
    let transition = (60..112).filter(|&x| got[row + x] > 0.02 && got[row + x] < 0.98).count();
    assert!(transition <= 2, "a crisp edge has at most two partial pixels, found {transition}");
}

/// A blur far larger than the box (and than the target) stays finite, bounded and symmetric.
#[test]
fn a_huge_blur_is_finite_and_smooth() {
    let Some(mut context) = gpu() else { return };
    let case = Case { name: "huge blur", rect: [78.0, 62.0, 20.0, 20.0], radii: [4.0; 4], blur: 200.0 };
    let got = engine(&mut context, &shadow(case.rect, case.radii, [0.0, 0.0], 200.0));
    assert!(got.iter().all(|v| v.is_finite() && *v <= 1.0));
    // The mask is 20 x 20 under a sigma of 100: about (20 / (100 sqrt(2 pi)))^2 = 0.6 %, i.e. 1.6 levels.
    let want = reference(&case, false);
    let (max, mean) = error(&got, &want);
    eprintln!("huge blur: max {max:.2} mean {mean:.3}");
    assert!(max <= 1.0, "max {max:.2}");
}
