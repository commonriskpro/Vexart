//! Backdrop blur accuracy: the GPU result against a CPU model of the full-resolution Gaussian.
//! Run with `cargo test -p vexart-rs --features gpu-tests --test blur_accuracy`.
//!
//! The reference is the kernel the blur has always had, evaluated in `f64` on the CPU at full
//! resolution: a separable Gaussian with `sigma = max(radius / 2, 0.75)` truncated at
//! `radius`, taps about one pixel apart, edge pixels repeated beyond the image, colour
//! weighted by alpha (so translucent edges keep their colour), one pass per axis.
//!
//! The engine blurs on a coarser grid (a box average down, the Gaussian on the grid, a bilinear
//! upsample: factor 2 to 8, see `BlurPlan`) for radii above 8 pixels and fetches two taps per
//! bilinear sample, so it does not match that reference bit for bit. The bounds below say how far
//! it may drift. Pixels are compared as `rgb * alpha` over opaque black, in 8-bit levels.
//!
//! * The pattern has energy at every scale (a step edge, a chirp, a 2 px checkerboard and
//!   per-pixel noise of about +-25 %), so a kernel that is too narrow, too wide or shifted shows
//!   up as a large error: a half-texel sampling shift costs 10+ levels, rounding costs 1.
//! * Full-resolution radii (<= 8 px) must stay within `FULL_RES_MAX_ERR`: the only differences are
//!   the 8-bit rounding of the premultiplied intermediate and, for fractional radii, taps between
//!   texels: the reference interpolates straight colour there (what the old shader's bilinear fetch
//!   did), the engine interpolates premultiplied colour, which differs where alpha varies.
//! * Resolution-reduced radii may differ by `MAX_ERR` / `MEAN_ERR`. Most of that is the reference
//!   itself: it truncates the Gaussian at 2 sigma, a hard cut that leaves ringing a smooth kernel
//!   does not have. The test also measures the distance of both to the Gaussian cut at 4 sigma
//!   and asserts the engine is no further from it than the reference is, in the maximum and in
//!   the mean (`IDEAL_SLACK` levels of rounding allowed): the engine, with its smoother kernel,
//!   is closer to the ideal than the truncated reference at every radius.
#![cfg(feature = "gpu-tests")]

use vexart_core::{BackdropFilter, Color, Context, ContextConfig, Error, LoadMode};

const W: usize = 96;
const H: usize = 80;

/// Largest accepted per-channel error in 8-bit levels, and the accepted mean, against the
/// reference over the whole image (its edges included: the outermost pixels weigh the edge
/// texel most, which a half-resolution blur cannot reproduce for per-pixel noise).
const MAX_ERR: f64 = 9.0;
const MEAN_ERR: f64 = 1.0;
/// The same for radii the engine blurs at full resolution.
const FULL_RES_MAX_ERR: f64 = 6.0;
const FULL_RES_MEAN_ERR: f64 = 0.5;
/// Extra levels the engine may be from the 4-sigma Gaussian compared to the reference: for the
/// full-resolution radii (taps between texels at fractional radii) and for the reduced ones (the
/// 8-bit rounding of the intermediates only; the mean may exceed the reference's by a tenth of it).
const FULL_RES_IDEAL_SLACK: f64 = 3.0;
const IDEAL_SLACK: f64 = 0.5;

fn gpu() -> Option<Context> {
    let mut context = match Context::new(ContextConfig::default()) {
        Ok(context) => context,
        Err(Error::GpuInit(_)) => return None,
        Err(error) => panic!("unexpected context error: {error}"),
    };
    match context.ensure_gpu() {
        Ok(()) => Some(context),
        Err(Error::GpuInit(_)) => None,
        Err(error) => panic!("unexpected GPU error: {error}"),
    }
}

/// A deterministic hash in `[0, 1)`.
fn hash(x: usize, y: usize, salt: u32) -> f64 {
    let mut v = (x as u32).wrapping_mul(0x9e37_79b1) ^ (y as u32).wrapping_mul(0x85eb_ca6b) ^ salt.wrapping_mul(0xc2b2_ae35);
    v ^= v >> 15;
    v = v.wrapping_mul(0x2c1b_3c6d);
    v ^= v >> 12;
    v = v.wrapping_mul(0x297a_2d39);
    v ^= v >> 15;
    f64::from(v) / f64::from(u32::MAX)
}

/// Straight-alpha RGBA8: a step edge, a chirp, a 2 px checkerboard and noise in the channels;
/// `translucent` also varies alpha from 0 to 255 so colour must not leak between texels.
fn pattern(translucent: bool) -> Vec<u8> {
    let mut out = vec![0u8; W * H * 4];
    for y in 0..H {
        for x in 0..W {
            let chirp = 0.5 + 0.5 * ((x as f64).powi(2) * 0.012 + y as f64 * 0.3).sin();
            let checker = if (x / 2 + y / 2) % 2 == 0 { 1.0 } else { 0.0 };
            let edge = if x > W / 3 && y > H / 4 { 1.0 } else { 0.0 };
            let r = 0.45 * chirp + 0.35 * checker * (x as f64 / W as f64) + 0.2 * hash(x, y, 1);
            let g = 0.6 * edge + 0.25 * hash(x, y, 2) + 0.15 * chirp;
            let b = 0.5 * (1.0 - chirp) + 0.3 * checker + 0.2 * hash(x, y, 3);
            let a = if translucent { 0.1 + 0.9 * (0.5 + 0.5 * ((x as f64 * 0.21).sin() * (y as f64 * 0.17).cos())) * if x < 12 { 0.0 } else { 1.0 } } else { 1.0 };
            let o = (y * W + x) * 4;
            for (i, v) in [r, g, b, a].into_iter().enumerate() {
                out[o + i] = (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }
    }
    out
}

/// One horizontal or vertical pass of the reference kernel over straight RGBA in `[0, 1]`.
fn reference_pass(src: &[[f64; 4]], radius: f64, vertical: bool, ideal: bool) -> Vec<[f64; 4]> {
    let sigma = (radius * 0.5).max(0.75);
    // `ideal`: the Gaussian out to 4 sigma instead of the 2 sigma (= radius) the engine truncates it at.
    let support = if ideal { 4.0 * sigma } else { radius };
    let count = support.ceil().max(1.0) as usize;
    let step = support / count as f64;
    let taps = (1..=count).map(|i| (i as f64 * step, (-0.5 * (i as f64 * step / sigma).powi(2)).exp())).collect::<Vec<_>>();
    // Bilinear fetch with repeated edge texels, along one axis only (the other is on a texel centre).
    let fetch = |x: usize, y: usize, d: f64| -> [f64; 4] {
        let (len, pos) = if vertical { (H, y) } else { (W, x) };
        let c = pos as f64 + d; // texel-centre coordinate
        let c0 = c.floor();
        let t = c - c0;
        let at = |k: f64| {
            let k = (k.max(0.0) as usize).min(len - 1);
            if vertical { src[k * W + x] } else { src[y * W + k] }
        };
        let (a, b) = (at(c0), at(c0 + 1.0));
        [0, 1, 2, 3].map(|i| a[i] * (1.0 - t) + b[i] * t)
    };
    let mut out = vec![[0.0; 4]; W * H];
    for y in 0..H {
        for x in 0..W {
            let centre = src[y * W + x];
            let mut premul = [centre[0] * centre[3], centre[1] * centre[3], centre[2] * centre[3]];
            let (mut alpha, mut weight) = (centre[3], 1.0);
            for &(d, w) in &taps {
                for s in [-d, d] {
                    let p = fetch(x, y, s);
                    for i in 0..3 {
                        premul[i] += p[i] * p[3] * w;
                    }
                    alpha += p[3] * w;
                    weight += w;
                }
            }
            let a = alpha / weight;
            let rgb = if alpha > 1e-6 { premul.map(|v| v / alpha) } else { [0.0; 3] };
            // The intermediate is an 8-bit image, as it is on the GPU.
            let q = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() / 255.0;
            out[y * W + x] = [q(rgb[0]), q(rgb[1]), q(rgb[2]), q(a)];
        }
    }
    out
}

/// The reference blur of a straight RGBA8 image, as `rgb * alpha` in 8-bit levels.
fn reference(source: &[u8], radius: f32, ideal: bool) -> Vec<f64> {
    let mut img = source.chunks_exact(4).map(|p| [0, 1, 2, 3].map(|i| f64::from(p[i]) / 255.0)).collect::<Vec<_>>();
    let radius = f64::from(radius).clamp(0.0, 32.0);
    img = reference_pass(&img, radius, false, ideal);
    img = reference_pass(&img, radius, true, ideal);
    img.iter().flat_map(|p| [p[0] * p[3] * 255.0, p[1] * p[3] * 255.0, p[2] * p[3] * 255.0]).collect()
}

/// The engine's blur of the same image, over opaque black: `rgb * alpha` in 8-bit levels.
fn engine(context: &mut Context, source: &[u8], radius: f32) -> Vec<f64> {
    let image = context.upload_image(source, W as u32, H as u32).expect("upload");
    let filtered = context.filter_backdrop(image, BackdropFilter { blur: radius, ..BackdropFilter::IDENTITY }).expect("filter");
    let target = context.create_target(W as u32, H as u32).expect("target");
    let black = Color::from_rgba_u32(0x0000_00ff);
    context.begin_layer(target, LoadMode::Clear(black)).unwrap();
    context.render_image_layer(target, filtered, 0.0, 0.0, W as f32, H as f32, 0, black).unwrap();
    context.end_layer(target).unwrap();
    let mut pixels = vec![0u8; W * H * 4];
    context.readback_rgba(target, &mut pixels).expect("readback");
    context.destroy_target(target).unwrap();
    context.remove_image(filtered).unwrap();
    context.remove_image(image).unwrap();
    pixels.chunks_exact(4).flat_map(|p| [f64::from(p[0]), f64::from(p[1]), f64::from(p[2])]).collect()
}

/// `(max, mean)` absolute per-channel difference over the pixels at least `margin` pixels away
/// from every edge of the image.
fn error(a: &[f64], b: &[f64], margin: usize) -> (f64, f64) {
    let inside = |i: usize| {
        let (x, y) = ((i / 3) % W, (i / 3) / W);
        x >= margin && y >= margin && x < W - margin && y < H - margin
    };
    let diffs = a.iter().zip(b).enumerate().filter(|(i, _)| inside(*i)).map(|(_, (x, y))| (x - y).abs()).collect::<Vec<_>>();
    (diffs.iter().copied().fold(0.0, f64::max), diffs.iter().sum::<f64>() / diffs.len() as f64)
}

fn check(translucent: bool) {
    let Some(mut context) = gpu() else { return };
    let source = pattern(translucent);
    let mut failures = Vec::new();
    // Both sides of the full-resolution threshold, every grid factor (2 at 8.5 and 10, 3 at 12, 4
    // at 16, 5 at 20, 6 at 24, 7 at 28, 8 at 32), fractional radii, the clamp at 32 and a radius
    // too small to blur much.
    for radius in [0.5f32, 2.0, 4.0, 5.5, 8.0, 8.5, 10.0, 12.0, 16.0, 16.5, 20.0, 24.0, 28.0, 32.0, 48.0] {
        let got = engine(&mut context, &source, radius);
        let want = reference(&source, radius, false);
        let ideal = reference(&source, radius, true);
        let (omax, omean) = error(&ideal, &want, 8);
        let (nmax, nmean) = error(&got, &ideal, 8);
        eprintln!("  ideal 4-sigma Gaussian vs old kernel: max {omax:.2} mean {omean:.3}; vs engine: max {nmax:.2} mean {nmean:.3}");
        let (max, mean) = error(&got, &want, 0);
        let (imax, imean) = error(&got, &want, 8);
        let worst = got.iter().zip(&want).enumerate().max_by(|a, b| (a.1.0 - a.1.1).abs().total_cmp(&(b.1.0 - b.1.1).abs())).map(|(i, _)| ((i / 3) % W, (i / 3) / W, i % 3)).unwrap();
        eprintln!("translucent={translucent} radius={radius:5.1}: max {max:5.2} mean {mean:5.3} at {worst:?}; away from the edges: max {imax:5.2} mean {imean:5.3}");
        let (max_bound, mean_bound) = if radius <= 8.0 { (FULL_RES_MAX_ERR, FULL_RES_MEAN_ERR) } else { (MAX_ERR, MEAN_ERR) };
        if max > max_bound || mean > mean_bound {
            failures.push(format!("radius {radius}: max {max:.2} mean {mean:.3}"));
        }
        let slack = if radius <= 8.0 { FULL_RES_IDEAL_SLACK } else { IDEAL_SLACK };
        if radius >= 2.0 && radius <= 32.0 && (nmax > omax + slack || nmean > omean + slack / 10.0) {
            failures.push(format!("radius {radius}: {nmax:.0} / {nmean:.3} levels from the 4-sigma Gaussian, the reference is {omax:.0} / {omean:.3}"));
        }
    }
    assert!(failures.is_empty(), "blur accuracy: {failures:?}");
}

#[test]
fn opaque_high_frequency_pattern_matches_the_full_resolution_gaussian() {
    check(false);
}

#[test]
fn translucent_pattern_keeps_colour_and_matches_the_full_resolution_gaussian() {
    check(true);
}
