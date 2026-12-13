// backdrop_blur_core.wgsl
// (concatenated with an entry file: `backdrop_blur.wgsl` for the wire kind 15 layout,
// `backdrop_blur_atlas.wgsl` for the batched passes of `composite::backdrop`.)
//
// Backdrop blur: the two passes of a separable Gaussian that may run at a fraction of the
// resolution. The CPU side (`composite::effects::BlurPlan`) picks the passes; each pass draws one
// full-target quad and the instance says which one it is (`mode`):
//
//   0  H_DIRECT   full-resolution horizontal pass over the straight-alpha source: one texel
//                 load per tap (colour is weighted by alpha, so it must be premultiplied per
//                 texel before it is mixed). Writes premultiplied colour, same size as the source.
//   1  DOWN_H     horizontal pass that also downsamples by `scale` in both directions: every
//                 tap is the box average of `scale` x `scale` source texels (premultiplied), one
//                 low-resolution texel apart. Writes premultiplied colour into a target `scale`
//                 times smaller horizontally and `scale` times smaller vertically plus a one row
//                 border on top and bottom, which holds the box average of the repeated edge rows
//                 (the vertical taps of the next pass reach past the edge, the clamp-to-edge
//                 sampler continues the image exactly as repeating its edge pixels does).
//   2  V_UP       vertical pass over the premultiplied image of the first pass, two taps per
//                 bilinear fetch, drawn at the final resolution: the bilinear fetch is the
//                 upsample. Writes straight alpha.
//   3  DOWN_H_PREMUL  DOWN_H over a source that already holds premultiplied colour (a finished
//                 target): a box of `scale` x `scale` texels is a few bilinear fetches (a fetch
//                 half way between two texels is their average) instead of `scale` squared loads,
//                 which is most of what the pass costs.
//   4  H_DIRECT_PREMUL  H_DIRECT over a premultiplied source: one bilinear fetch per tap (a
//                 fetch between two texels is their mix, which is what the straight-alpha path
//                 computes from two loads).
//
// One image or many: a pass draws one quad per image, each reading its own `source` region and
// writing its own destination region, so the images of a whole frame's backdrop filters share a
// pass. A pass over a single whole texture is the same with `source` left at zero.
//
// The tap weights and offsets are the same for every pixel of a pass, so they are computed here,
// in the vertex stage (six invocations), and handed to the fragment stage as flat values: the
// fragment shader does no `exp()` and no per-tap division.
//
// Kernel: `sigma = max(radius / 2, 0.75)` pixels, taps in units of the pass's own texel grid
// (`scale` pixels), at most MAX_TAPS per side. At full resolution `ceil(radius)` taps are spread
// evenly over `radius` (about one texel apart, exactly one for whole-texel radii); on a coarser
// grid they are whole texels apart and `radius / scale` rounded to the nearest texel of them reach
// out. Two adjacent taps at `p`, `q` with weights `a`, `b`
// merge into one bilinear fetch at `(p * a + q * b) / (a + b)` weighted `a + b`: exact when both
// taps lie in one texel interval, a close approximation otherwise.

const MAX_TAPS: i32 = 8;

@group(0) @binding(0) var t_source: texture_2d<f32>;
@group(0) @binding(1) var s_source: sampler;

struct VSOut {
  @builtin(position) position: vec4<f32>,
  // Modes 0 and 1: weights of taps 1..4. V_UP: fetch offsets of the 4 merged pairs.
  @location(0) @interpolate(flat) taps_a: vec4<f32>,
  // Modes 0 and 1: weights of taps 5..8. V_UP: weights of the 4 merged pairs.
  @location(1) @interpolate(flat) taps_b: vec4<f32>,
  // x: mode, y: scale, z: weight of the centre tap, w: distance between taps (grid texels).
  @location(2) @interpolate(flat) params: vec4<f32>,
  // The region of the source texture this pass reads, in texels: x, y, width, height. Texels
  // beyond its edge repeat the edge texel, so images packed side by side in one atlas never
  // mix. A zero width means the whole texture.
  @location(3) @interpolate(flat) source: vec4<f32>,
  // Where the region being drawn starts in the destination, in pixels: the fragment's
  // position minus this is the coordinate inside the region.
  @location(4) @interpolate(flat) origin: vec2<f32>,
}

fn blur_vertex(
  vertex_index: u32,
  rect: vec4<f32>,
  blur_pad: vec4<f32>, // radius, mode, scale, unused
  source: vec4<f32>,
  origin: vec2<f32>,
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
  let radius = clamp(blur_pad.x, 0.0, 32.0);
  let mode = floor(blur_pad.y + 0.5);
  let scale = max(floor(blur_pad.z + 0.5), 1.0);
  let sigma = max(radius * 0.5, 0.75) / scale;
  // Whole texels apart on a coarse grid: the last tap is the one nearest to `radius`.
  let count = min(select(max(floor(radius / scale + 0.5), 1.0), ceil(radius), scale < 1.5), f32(MAX_TAPS));
  // Distance between taps in grid texels: whole texels on a coarse grid, otherwise evenly
  // spread so the last tap is at `radius`.
  let step = select(1.0, select(0.0, radius / count, count > 0.0), scale < 1.5);

  var g: array<f32, 9>;
  var sum = 1.0;
  for (var i: i32 = 1; i <= MAX_TAPS; i = i + 1) {
    let d = f32(i) * step;
    let w = select(0.0, exp(-0.5 * d * d / (sigma * sigma)), f32(i) <= count);
    g[i] = w;
    sum += 2.0 * w;
  }
  let norm = 1.0 / sum;

  var out: VSOut;
  out.position = vec4<f32>(rect.x + uv.x * rect.z, rect.y + uv.y * rect.w, 0.0, 1.0);
  out.params = vec4<f32>(mode, scale, norm, step);
  out.source = source;
  out.origin = origin;
  if (mode < 1.5 || mode > 2.5) { // plain weights (modes 0, 1, 3 and 4)
    out.taps_a = vec4<f32>(g[1], g[2], g[3], g[4]) * norm;
    out.taps_b = vec4<f32>(g[5], g[6], g[7], g[8]) * norm;
    return out;
  }
  // Merge taps (1,2) (3,4) (5,6) (7,8) into one fetch each.
  var offsets = vec4<f32>(0.0);
  var weights = vec4<f32>(0.0);
  for (var j: i32 = 0; j < 4; j = j + 1) {
    let a = g[2 * j + 1];
    let b = g[2 * j + 2];
    let w = a + b;
    if (w > 0.0) {
      offsets[j] = (f32(2 * j + 1) * a + f32(2 * j + 2) * b) / w * step;
      weights[j] = w * norm;
    }
  }
  out.taps_a = offsets;
  out.taps_b = weights;
  return out;
}


// Premultiplied colour of the texel `local` of the region starting at `origin` and ending at
// `last` (inclusive, both relative to it); texels outside repeat the nearest edge texel.
fn load_premul(origin: vec2<i32>, local: vec2<i32>, last: vec2<i32>) -> vec4<f32> {
  let t = textureLoad(t_source, origin + clamp(local, vec2<i32>(0), last), 0);
  return vec4<f32>(t.rgb * t.a, t.a);
}

// Premultiplied colour `distance` texels along x from `p` (a linear mix of the two texels around
// it, as a bilinear fetch of premultiplied colour).
fn load_premul_x(origin: vec2<i32>, p: vec2<i32>, distance: f32, last: vec2<i32>) -> vec4<f32> {
  let whole = floor(distance);
  let k = i32(whole);
  let near = load_premul(origin, p + vec2<i32>(k, 0), last);
  let fraction = distance - whole;
  if (fraction <= 0.0) {
    return near;
  }
  let far = load_premul(origin, p + vec2<i32>(k + 1, 0), last);
  return mix(near, far, fraction);
}

// A bilinear fetch at `centre` (texels, in the whole texture), kept inside the region
// `[lo, hi]`: the clamp-to-edge a texture of its own would have.
fn fetch(centre: vec2<f32>, lo: vec2<f32>, hi: vec2<f32>, dims: vec2<f32>) -> vec4<f32> {
  return textureSampleLevel(t_source, s_source, clamp(centre, lo, hi) / dims, 0.0);
}

// Box average of `scale` x `scale` premultiplied source texels whose top-left texel is `at`
// (texels outside the region repeat the nearest edge texel).
fn box_premul(origin: vec2<i32>, at: vec2<i32>, s: i32, last: vec2<i32>) -> vec4<f32> {
  var acc = vec4<f32>(0.0);
  for (var dy: i32 = 0; dy < s; dy = dy + 1) {
    for (var dx: i32 = 0; dx < s; dx = dx + 1) {
      acc += load_premul(origin, at + vec2<i32>(dx, dy), last);
    }
  }
  return acc / f32(s * s);
}

// Average of the `s` x `s` texels of a premultiplied source whose top-left texel is `at` (in the
// whole texture, `lo` and `hi` bound the region as for `fetch`): per axis, pairs of texels are one
// bilinear fetch on the boundary between them (weight 2) and an odd texel is a fetch at its centre,
// so a box costs `ceil(s / 2)` squared fetches. The clamp of a fetch into the region repeats its
// edge texels, also for a pair that straddles the edge.
fn box_fetch(at: vec2<f32>, s: i32, lo: vec2<f32>, hi: vec2<f32>, dims: vec2<f32>) -> vec4<f32> {
  if (s == 2) { // the common case: one fetch
    return fetch(at + vec2<f32>(1.0), lo, hi, dims);
  }
  let pairs = s / 2;
  let taps = pairs + (s & 1);
  var acc = vec4<f32>(0.0);
  // At most three fetches per axis (`scale` is at most 5): constant bounds let the compiler unroll.
  for (var j: i32 = 0; j < 3; j = j + 1) {
    if (j >= taps) {
      break;
    }
    let single = j >= pairs;
    let wy = select(2.0, 1.0, single);
    let y = at.y + select(f32(2 * j + 1), f32(s) - 0.5, single);
    for (var i: i32 = 0; i < 3; i = i + 1) {
      if (i >= taps) {
        break;
      }
      let wx = select(2.0, 1.0, i >= pairs);
      let x = at.x + select(f32(2 * i + 1), f32(s) - 0.5, i >= pairs);
      acc += fetch(vec2<f32>(x, y), lo, hi, dims) * (wx * wy);
    }
  }
  return acc / f32(s * s);
}

// Tap `i` (1 to 8) of the eight weights held in two vectors.
fn tap(a: vec4<f32>, b: vec4<f32>, i: i32) -> f32 {
  let k = (i - 1) & 3;
  return select(a[k], b[k], i > 4);
}

@fragment
fn fs_main(in: VSOut) -> @location(0) vec4<f32> {
  let mode = i32(in.params.x + 0.5);
  let scale = in.params.y;
  let centre_weight = in.params.z;
  let idims = vec2<i32>(textureDimensions(t_source));
  let dims = vec2<f32>(idims);
  // The region read: the whole texture unless the pass says otherwise.
  let whole = in.source.z <= 0.0;
  let region_origin = select(in.source.xy, vec2<f32>(0.0), whole);
  let region_size = select(in.source.zw, dims, whole);
  let origin = vec2<i32>(region_origin);
  let last = vec2<i32>(region_size) - vec2<i32>(1);
  // The destination pixel's centre, relative to the region it belongs to.
  let local_pos = in.position.xy - in.origin;

  if (mode == 0) {
    let p = vec2<i32>(local_pos);
    var acc = load_premul(origin, p, last) * centre_weight;
    for (var i: i32 = 1; i <= MAX_TAPS; i = i + 1) {
      let weight = tap(in.taps_a, in.taps_b, i);
      if (weight <= 0.0) {
        break;
      }
      let distance = f32(i) * in.params.w;
      acc += (load_premul_x(origin, p, -distance, last) + load_premul_x(origin, p, distance, last)) * weight;
    }
    return acc;
  }

  if (mode == 1) {
    // Destination texel (x, y) is block column x and block row y - 1 (the first row is the
    // border above the image); its taps are the neighbouring blocks of the same row.
    let s = i32(scale);
    let block = vec2<i32>(local_pos) - vec2<i32>(0, 1);
    var acc = box_premul(origin, block * s, s, last) * centre_weight;
    for (var i: i32 = 1; i <= MAX_TAPS; i = i + 1) {
      let weight = tap(in.taps_a, in.taps_b, i);
      if (weight <= 0.0) {
        break;
      }
      let minus = box_premul(origin, (block - vec2<i32>(i, 0)) * s, s, last);
      let plus = box_premul(origin, (block + vec2<i32>(i, 0)) * s, s, last);
      acc += (minus + plus) * weight;
    }
    return acc;
  }

  if (mode == 3 || mode == 4) {
    let lo = region_origin + vec2<f32>(0.5);
    let hi = region_origin + region_size - vec2<f32>(0.5);
    if (mode == 3) {
      let block = vec2<i32>(local_pos) - vec2<i32>(0, 1);
      let s = i32(scale);
      let base = region_origin + vec2<f32>(block * s);
      var acc = box_fetch(base, s, lo, hi, dims) * centre_weight;
      for (var i: i32 = 1; i <= MAX_TAPS; i = i + 1) {
        let weight = tap(in.taps_a, in.taps_b, i);
        if (weight <= 0.0) {
          break;
        }
        let shift = vec2<f32>(f32(i * s), 0.0);
        acc += (box_fetch(base - shift, s, lo, hi, dims) + box_fetch(base + shift, s, lo, hi, dims)) * weight;
      }
      return acc;
    }
    let c = region_origin + floor(local_pos) + vec2<f32>(0.5);
    var acc = fetch(c, lo, hi, dims) * centre_weight;
    for (var i: i32 = 1; i <= MAX_TAPS; i = i + 1) {
      let weight = tap(in.taps_a, in.taps_b, i);
      if (weight <= 0.0) {
        break;
      }
      let d = vec2<f32>(f32(i) * in.params.w, 0.0);
      acc += (fetch(c - d, lo, hi, dims) + fetch(c + d, lo, hi, dims)) * weight;
    }
    return acc;
  }

  // V_UP. `local_pos / scale` maps the destination pixel centre onto the grid of the source, which
  // is `scale` times smaller and has one border row on top when it is a downsampled image.
  let lo = region_origin + vec2<f32>(0.5);
  let hi = region_origin + region_size - vec2<f32>(0.5);
  let c = region_origin + select(vec2<f32>(local_pos.x / scale, local_pos.y / scale + 1.0), local_pos, scale < 1.5);
  var acc = fetch(c, lo, hi, dims) * centre_weight;
  let offsets = in.taps_a;
  let weights = in.taps_b;
  for (var j: i32 = 0; j < 4; j = j + 1) {
    let weight = weights[j];
    if (weight <= 0.0) {
      break;
    }
    let o = vec2<f32>(0.0, offsets[j]);
    acc += (fetch(c - o, lo, hi, dims) + fetch(c + o, lo, hi, dims)) * weight;
  }
  // Back to straight alpha for the rest of the pipeline.
  let rgb = select(vec3<f32>(0.0), acc.rgb / acc.a, acc.a > 0.000001);
  return vec4<f32>(rgb, acc.a);
}
