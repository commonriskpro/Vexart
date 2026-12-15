struct VSOut {
  @builtin(position) position: vec4<f32>,
  // Interpolated variant: the position in the quad, 0 to 1.
  @location(0) uv: vec2<f32>,
  @location(1) color: vec4<f32>,
  @location(2) radii: vec4<f32>,
  @location(3) params0: vec4<f32>,
  @location(4) params1: vec4<f32>,
  // Exact variant: the centre of the shadow's box, in the frame's pixels.
  @location(5) @interpolate(flat) center: vec2<f32>,
}

// Box shadow: the Gaussian blur of a rounded rectangle, in closed form, with no loops.
//
// `blur` is the CSS blur radius and the Gaussian's standard deviation is `sigma = blur / 2`
// (the CSS box-shadow convention), so the shadow is 50 % of its colour on the box edge, 16 % one
// sigma outside it and 2 % two sigma outside it.
//
// Two pieces, each exact in the regime it covers:
//
// * The blur of the plain rectangle is separable: a product of two error-function differences
//   (`blurred_rect`). It is exact for any box size, including a box thinner than the blur, and
//   exact for a sharp corner.
// * A rounded corner removes coverage near the corner only. The blur of a half-plane is
//   `half_plane(d) = 0.5 * erfc(d / (sigma * sqrt(2)))` of the signed distance `d` to its edge;
//   evaluated on the distance to the rounded rectangle and on the distance to the sharp one it
//   gives, for a corner of radius `r`, the fraction of the sharp corner's blur that survives the
//   rounding (`half_plane(rounded) / half_plane(sharp)`, at most 1, and 1 away from the corners).
//   This is right when the corner is wide next to the blur, where the edge is locally straight,
//   and goes to 1 (no correction) when `r` goes to 0.
//
// The result is the product of both. Per-corner radii are exact in the sense that each pixel uses
// the radius of the corner of its quadrant. Against the exact blur (see
// `tests/shadow_accuracy.rs`) it differs by a few percent of full opacity at the corners of
// rounded boxes and by under 0.2 levels on a sharp box.

// The blur is supported over this many sigma on each side; the quad is padded by the same.
const SUPPORT_SIGMA: f32 = 3.0;
// A pixel is a box filter, roughly a Gaussian of this sigma. Adding it in quadrature to the
// blur's sigma makes a zero blur a one-pixel anti-aliased edge instead of a division by zero or
// an aliased step, and changes a blur of 8 px (sigma 4) by 0.1 %.
const PIXEL_SIGMA: f32 = 0.3;
// Below this alpha the fragment is dropped (under a quarter of an 8-bit level).
const MIN_ALPHA: f32 = 0.001;
// Below this the half-plane blur of the sharp corner is treated as nothing (the product it scales
// is smaller still).
const MIN_HALF_PLANE: f32 = 1e-6;
const INV_SQRT_2: f32 = 0.70710678;

// Abramowitz and Stegun 7.1.27, absolute error under 5e-4 (about a tenth of an 8-bit level).
fn erf(x: f32) -> f32 {
  let a = abs(x);
  var t = 1.0 + (0.278393 + (0.230389 + 0.078108 * (a * a)) * a) * a;
  t = t * t;
  return sign(x) * (1.0 - 1.0 / (t * t));
}

// The blur of the half-plane whose edge is at signed distance `d` (positive outside) from `p`.
// `k` is `1 / (sigma * sqrt(2))`.
fn half_plane(d: f32, k: f32) -> f32 {
  return 0.5 * (1.0 - erf(d * k));
}

// Signed distance to the rounded rectangle `[-half, half]` whose corner of this quadrant has `radius`.
fn round_rect_distance(q: vec2<f32>, radius: f32) -> f32 {
  return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - radius;
}

// The blurred coverage at `p`, a point relative to the box centre. `k` is `1 / (sigma * sqrt(2))`.
fn blurred_round_rect(p: vec2<f32>, half_size: vec2<f32>, radii: vec4<f32>, sigma: f32, k: f32) -> f32 {
  // Nothing of the box within reach.
  let reach = SUPPORT_SIGMA * sigma;
  if (abs(p.x) > half_size.x + reach || abs(p.y) > half_size.y + reach) {
    return 0.0;
  }
  // The blur of the plain rectangle: separable, exact (not truncated at `SUPPORT_SIGMA`).
  let x = 0.5 * (erf((p.x + half_size.x) * k) - erf((p.x - half_size.x) * k));
  let y = 0.5 * (erf((p.y + half_size.y) * k) - erf((p.y - half_size.y) * k));
  var value = x * y;
  // The corner of the quadrant of `p`: top-left, top-right, bottom-right, bottom-left.
  let radius = select(select(radii.x, radii.w, p.y >= 0.0), select(radii.y, radii.z, p.y >= 0.0), p.x >= 0.0);
  // Away from the corner (outside its radius x radius square) rounding changes nothing.
  let a = abs(p);
  let inner = half_size - vec2<f32>(radius);
  if (radius > 0.0 && a.x > inner.x && a.y > inner.y) {
    let sharp = half_plane(round_rect_distance(a - half_size, 0.0), k);
    let rounded = half_plane(round_rect_distance(a - inner, radius), k);
    value = value * min(rounded / max(sharp, MIN_HALF_PLANE), 1.0);
  }
  return value;
}

@vertex
fn vs_main(
  @builtin(vertex_index) vertex_index: u32,
  @location(0) rect: vec4<f32>,
  @location(1) color: vec4<f32>,
  @location(2) radii: vec4<f32>,
  @location(3) params0: vec4<f32>,
  @location(4) params1: vec4<f32>,
) -> VSOut {
  var quad = array<vec2<f32>, 6>(
    vec2<f32>(0.0, 0.0),
    vec2<f32>(1.0, 0.0),
    vec2<f32>(0.0, 1.0),
    vec2<f32>(0.0, 1.0),
    vec2<f32>(1.0, 0.0),
    vec2<f32>(1.0, 1.0),
  );
  let uv = quad[vertex_index];
  var out: VSOut;
  out.position = vec4<f32>(rect.x + uv.x * rect.z, rect.y + uv.y * rect.w, 0.0, 1.0);
  if (EXACT) {
    // The quad starts at min(0, offset) - pad (see `fs_main`), so the shifted shadow box starts at
    // max(offset, 0) + pad from its top-left.
    let size = params0.xy;
    let offset = params0.zw;
    let pad = ceil(1.5 * max(params1.x, 0.0)) + 1.0;
    out.center = frame_point(rect.xy) + vec2<f32>(max(offset.x, 0.0) + pad, max(offset.y, 0.0) + pad) + size * 0.5;
  } else {
    out.uv = uv;
  }
  out.color = color;
  out.radii = radii;
  out.params0 = params0;
  out.params1 = params1;
  return out;
}

@fragment
fn fs_main(in: VSOut) -> @location(0) vec4<f32> {
  let size = in.params0.xy;
  let offset = in.params0.zw;
  let blur = max(in.params1.x, 0.0);
  let sigma = sqrt(0.25 * blur * blur + PIXEL_SIGMA * PIXEL_SIGMA);
  // Must equal the quad padding the frontend computes (`shadow_pad` in vexart-rs `paint.rs`):
  // `ceil(1.5 * blur) + 1` covers `SUPPORT_SIGMA * sigma` for every blur, the extra pixel being the
  // anti-aliased fringe of a zero blur.
  let pad = ceil(1.5 * blur) + 1.0;
  let expanded = size + vec2<f32>(abs(offset.x) + pad * 2.0, abs(offset.y) + pad * 2.0);
  // The quad starts at min(0, offset) - pad, so the shifted shadow box starts at
  // offset - min(0, offset) + pad = max(offset, 0) + pad from the quad's top-left.
  let shadow_origin = vec2<f32>(max(offset.x, 0.0) + pad, max(offset.y, 0.0) + pad);
  let shadow_center = shadow_origin + size * 0.5;
  var p: vec2<f32>;
  if (EXACT) {
    p = frame_pixel(in.position) - in.center;
  } else {
    p = in.uv * expanded - shadow_center;
  }
  let alpha = blurred_round_rect(p, size * 0.5, in.radii, sigma, INV_SQRT_2 / sigma);
  if (alpha <= MIN_ALPHA) {
    discard;
  }
  return vec4<f32>(in.color.rgb, in.color.a * alpha);
}
