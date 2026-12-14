// backdrop_blur_core.wgsl
// (concatenated with an entry file: `backdrop_blur.wgsl` for the wire kind 15 layout,
// `backdrop_blur_atlas.wgsl` for the batched passes of `composite::backdrop`.)
//
// Backdrop blur: the passes of a separable Gaussian that may run at a fraction of the
// resolution. The CPU side (`composite::effects::BlurPlan`) picks the passes; each pass draws one
// full-target quad and the instance says which one it is (`mode`):
//
//   Full resolution (`scale` 1), two passes:
//   0  H_DIRECT   horizontal pass over the straight-alpha source: one texel load per tap (colour
//                 is weighted by alpha, so it must be premultiplied per texel before it is
//                 mixed). Writes premultiplied colour, same size as the source.
//   4  H_DIRECT_PREMUL  the same over a source that already holds premultiplied colour (a
//                 finished target): one bilinear fetch per tap (a fetch between two texels is
//                 their mix, which is what the straight-alpha path computes from two loads).
//   2  V_FULL     vertical pass over the premultiplied image of the first pass, two taps per
//                 bilinear fetch. Writes straight alpha.
//
//   Reduced resolution (`scale` = factor f > 1), four passes, all but the last on the coarse grid
//   (f times smaller each way, plus a one texel border all round):
//   1  BOX_DOWN   the source (straight alpha: one load per texel, premultiplied here) averaged
//                 over blocks of f x f texels, one block per texel of the coarse grid. The border
//                 holds the average of the repeated edge texels, which is the edge texel itself.
//   3  BOX_DOWN_PREMUL  the same over a premultiplied source: a block is ceil(f / 2) squared
//                 bilinear fetches (a fetch on the boundary between two texels is their average)
//                 instead of f squared loads.
//   4  H_DIRECT_PREMUL  the horizontal Gaussian on the coarse grid (one bilinear fetch per tap).
//   5  V_PREMUL   the vertical Gaussian on the coarse grid (two taps per bilinear fetch), still
//                 premultiplied.
//   6  UPSAMPLE   one bilinear fetch per pixel at the final resolution (the interpolation
//                 between coarse texels, whose spacing the Gaussian already smoothed away),
//                 back to straight alpha for the rest of the pipeline.
//
// The kernel is one on whichever grid the pass runs on: `radius` and `sigma` of the instance are
// in texels of that grid (`BlurPlan::grid_radius` / `grid_sigma`), and a zero `sigma` means the
// full-resolution default `max(radius / 2, 0.75)`.
//
// One image or many: a pass draws one quad per image, each reading its own `source` region and
// writing its own destination region, so the images of a whole frame's backdrop filters share a
// pass. A pass over a single whole texture is the same with `source` left at zero.
//
// The tap weights and offsets are the same for every pixel of a pass, so they are computed here,
// in the vertex stage (six invocations), and handed to the fragment stage as flat values: the
// fragment shader does no `exp()` and no per-tap division.
//
// Taps: `ceil(radius)` of them (at most MAX_TAPS) per side, spread evenly over `radius` (about one
// texel apart, exactly one for whole-texel radii). Two adjacent taps at `p`, `q` with weights
// `a`, `b` merge into one bilinear fetch at `(p * a + q * b) / (a + b)` weighted `a + b`: exact
// when both taps lie in one texel interval, a close approximation otherwise.

const MAX_TAPS: i32 = 8;

@group(0) @binding(0) var t_source: texture_2d<f32>;
@group(0) @binding(1) var s_source: sampler;

struct VSOut {
  @builtin(position) position: vec4<f32>,
  // Horizontal modes: weights of taps 1..4. Vertical modes: fetch offsets of the 4 merged pairs.
  @location(0) @interpolate(flat) taps_a: vec4<f32>,
  // Horizontal modes: weights of taps 5..8. Vertical modes: weights of the 4 merged pairs.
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
  blur_pad: vec4<f32>, // radius, mode, scale, sigma (grid texels)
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
  let sigma = select(max(radius * 0.5, 0.75), blur_pad.w, blur_pad.w > 0.0);
  let count = min(ceil(radius), f32(MAX_TAPS));
  // Distance between taps in grid texels: evenly spread so the last tap is at `radius`.
  let step = select(0.0, radius / count, count > 0.0);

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
  if (mode != 2.0 && mode != 5.0) { // plain weights (the horizontal modes; the others use none)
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

// A bilinear fetch at `centre` (texels, relative to the region that starts at `origin` in the
// texture), kept inside the region `[lo, hi]` (also relative): the clamp-to-edge a texture of its
// own would have.
//
// The interpolation is done here, from four texel loads, and not by the sampler: a sampler
// rounds the sub-texel position of whole-atlas coordinates (to a few bits), so where an image
// sits in the atlas, and how big the atlas is, would change which weight each fetch gets, and an
// image would not filter exactly as it would alone (the frame's partial recomposition relies on
// that). The position is split into texel and fraction in the region's own coordinates, so
// neither depends on the placement.
fn fetch(centre: vec2<f32>, lo: vec2<f32>, hi: vec2<f32>, origin: vec2<i32>) -> vec4<f32> {
  let c = clamp(centre, lo, hi) - vec2<f32>(0.5);
  let i = floor(c);
  let f = c - i;
  let last = vec2<i32>(hi - vec2<f32>(0.5));
  let a = vec2<i32>(i);
  let b = min(a + vec2<i32>(1), last);
  let t00 = textureLoad(t_source, origin + a, 0);
  let t10 = textureLoad(t_source, origin + vec2<i32>(b.x, a.y), 0);
  let t01 = textureLoad(t_source, origin + vec2<i32>(a.x, b.y), 0);
  let t11 = textureLoad(t_source, origin + b, 0);
  return mix(mix(t00, t10, f.x), mix(t01, t11, f.x), f.y);
}

// `fetch` for a position on a texel centre in y (the horizontal Gaussian: only x has a fraction),
// two loads instead of four and the same value.
fn fetch_x(centre: vec2<f32>, lo: vec2<f32>, hi: vec2<f32>, origin: vec2<i32>) -> vec4<f32> {
  let c = clamp(centre, lo, hi) - vec2<f32>(0.5);
  let x = floor(c.x);
  let a = vec2<i32>(i32(x), i32(c.y));
  let b = vec2<i32>(min(a.x + 1, i32(hi.x - 0.5)), a.y);
  return mix(textureLoad(t_source, origin + a, 0), textureLoad(t_source, origin + b, 0), c.x - x);
}

// The same on a texel centre in x (the vertical Gaussian: only y has a fraction).
fn fetch_y(centre: vec2<f32>, lo: vec2<f32>, hi: vec2<f32>, origin: vec2<i32>) -> vec4<f32> {
  let c = clamp(centre, lo, hi) - vec2<f32>(0.5);
  let y = floor(c.y);
  let a = vec2<i32>(i32(c.x), i32(y));
  let b = vec2<i32>(a.x, min(a.y + 1, i32(hi.y - 0.5)));
  return mix(textureLoad(t_source, origin + a, 0), textureLoad(t_source, origin + b, 0), c.y - y);
}

// Box average of `s` x `s` premultiplied source texels whose top-left texel is `at` (texels outside
// the region repeat the nearest edge texel).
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
fn box_fetch(at: vec2<f32>, s: i32, lo: vec2<f32>, hi: vec2<f32>, origin: vec2<i32>) -> vec4<f32> {
  if (s == 2) { // the common case: one fetch
    return fetch(at + vec2<f32>(1.0), lo, hi, origin);
  }
  let pairs = s / 2;
  let taps = pairs + (s & 1);
  var acc = vec4<f32>(0.0);
  // At most four fetches per axis (`scale` is at most MAX_FACTOR = 8): constant bounds let the
  // compiler unroll.
  for (var j: i32 = 0; j < 4; j = j + 1) {
    if (j >= taps) {
      break;
    }
    let single = j >= pairs;
    let wy = select(2.0, 1.0, single);
    let y = at.y + select(f32(2 * j + 1), f32(s) - 0.5, single);
    for (var i: i32 = 0; i < 4; i = i + 1) {
      if (i >= taps) {
        break;
      }
      let wx = select(2.0, 1.0, i >= pairs);
      let x = at.x + select(f32(2 * i + 1), f32(s) - 0.5, i >= pairs);
      acc += fetch(vec2<f32>(x, y), lo, hi, origin) * (wx * wy);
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
  // The region as bilinear fetches see it: centres of its edge texels bound the fetch position.
  let lo = vec2<f32>(0.5);
  let hi = region_size - vec2<f32>(0.5);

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

  if (mode == 1 || mode == 3) {
    // Destination texel (x, y) is the block of the source `scale` texels wide at ((x - 1) * scale,
    // (y - 1) * scale): the first and last rows and columns are the border, blocks entirely
    // outside the region that hold its repeated edge texels.
    let s = i32(scale);
    let block = vec2<i32>(local_pos) - vec2<i32>(1, 1);
    if (mode == 1) {
      return box_premul(origin, block * s, s, last);
    }
    return box_fetch(vec2<f32>(block * s), s, lo, hi, origin);
  }

  if (mode == 4) {
    let c = floor(local_pos) + vec2<f32>(0.5);
    var acc = fetch_x(c, lo, hi, origin) * centre_weight;
    for (var i: i32 = 1; i <= MAX_TAPS; i = i + 1) {
      let weight = tap(in.taps_a, in.taps_b, i);
      if (weight <= 0.0) {
        break;
      }
      let d = vec2<f32>(f32(i) * in.params.w, 0.0);
      acc += (fetch_x(c - d, lo, hi, origin) + fetch_x(c + d, lo, hi, origin)) * weight;
    }
    return acc;
  }

  if (mode == 6) {
    // `local_pos / scale` maps the destination pixel centre onto the coarse grid, which has a
    // one texel border on every side.
    let c = local_pos / scale + vec2<f32>(1.0);
    let acc = fetch(c, lo, hi, origin);
    // Back to straight alpha for the rest of the pipeline.
    let rgb = select(vec3<f32>(0.0), acc.rgb / acc.a, acc.a > 0.000001);
    return vec4<f32>(rgb, acc.a);
  }

  // Vertical passes (2 and 5): the pixel is a texel of the grid the pass runs on.
  let c = local_pos;
  var acc = fetch_y(c, lo, hi, origin) * centre_weight;
  let offsets = in.taps_a;
  let weights = in.taps_b;
  for (var j: i32 = 0; j < 4; j = j + 1) {
    let weight = weights[j];
    if (weight <= 0.0) {
      break;
    }
    let o = vec2<f32>(0.0, offsets[j]);
    acc += (fetch_y(c - o, lo, hi, origin) + fetch_y(c + o, lo, hi, origin)) * weight;
  }
  if (mode == 5) {
    return acc;
  }
  // Back to straight alpha for the rest of the pipeline.
  let rgb = select(vec3<f32>(0.0), acc.rgb / acc.a, acc.a > 0.000001);
  return vec4<f32>(rgb, acc.a);
}
