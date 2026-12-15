struct VSOut {
  @builtin(position) position: vec4<f32>,
  // Interpolated variant: the quad's own coordinate.
  @location(0) uv: vec2<f32>,
  @location(1) opacity: f32,
  // Signed object-fit inset/crop fractions. Positive values crop the source
  // (cover); negative values inset the destination (contain). Zero means
  // stretch/fill. These are packed in the transform instance's two padding
  // lanes so the existing 48-byte image transform ABI remains unchanged.
  @location(2) fit: vec2<f32>,
  @location(3) radius: f32,
  // Exact variant: `uv(pixel) = (g.x * p.x + g.y * p.y, g.z * p.x + g.w * p.y) + c` with `p` the
  // pixel: the affine map of the quad's triangle that the rasterizer would interpolate, evaluated
  // from the fragment's whole pixel (`frag_uv`) so it is the same wherever the frame is.
  @location(4) @interpolate(flat) g: vec4<f32>,
  @location(5) @interpolate(flat) c: vec2<f32>,
}

@group(0) @binding(0) var image_tex: texture_2d<f32>;
@group(0) @binding(1) var image_sampler: sampler;

// The exact variant's map from the pixels of a triangle of the quad to UV: see `VSOut.g`.
struct UvMap {
  g: vec4<f32>,
  c: vec2<f32>,
}

// The map of the triangle `vertex_index` belongs to (triangle 0 is corners 0, 1, 2 and triangle 1 is
// corners 2, 1, 3), for a quad whose corners (p0.xy, p0.zw, p1.xy, p1.zw) have UV (0,0), (1,0), (0,1), (1,1).
fn uv_map(vertex_index: u32, corners: array<vec2<f32>, 4>, corner_uvs: array<vec2<f32>, 4>) -> UvMap {
  let second = vertex_index >= 3u;
  let ia = select(0u, 2u, second);
  let ic = select(2u, 3u, second);
  let a = frame_point(corners[ia]);
  let m0 = frame_point(corners[1]) - a;
  let m1 = frame_point(corners[ic]) - a;
  let ua = corner_uvs[ia];
  let b0 = corner_uvs[1] - ua;
  let b1 = corner_uvs[ic] - ua;
  let det = m0.x * m1.y - m1.x * m0.y;
  let inv = select(0.0, 1.0 / det, abs(det) > 1e-12);
  // Barycentric weights of a pixel in the triangle: s = (m1.y * d.x - m1.x * d.y) / det and
  // t = (m0.x * d.y - m0.y * d.x) / det; uv = ua + b0 * s + b1 * t.
  let s_x = m1.y * inv;
  let s_y = -m1.x * inv;
  let t_x = -m0.y * inv;
  let t_y = m0.x * inv;
  var map: UvMap;
  map.g = vec4<f32>(b0.x * s_x + b1.x * t_x, b0.x * s_y + b1.x * t_y, b0.y * s_x + b1.y * t_x, b0.y * s_y + b1.y * t_y);
  map.c = ua - vec2<f32>(map.g.x * a.x + map.g.y * a.y, map.g.z * a.x + map.g.w * a.y);
  return map;
}

// The corner `vertex_index` of the two triangles of the quad: its position and its UV (the
// interpolated variant) or the map from the pixels of its triangle to UV (the exact one).
fn corner(vertex_index: u32, p0: vec4<f32>, p1: vec4<f32>) -> VSOut {
  var corners = array<vec2<f32>, 4>(
    vec2<f32>(p0.x, p0.y),
    vec2<f32>(p0.z, p0.w),
    vec2<f32>(p1.x, p1.y),
    vec2<f32>(p1.z, p1.w),
  );
  var corner_uvs = array<vec2<f32>, 4>(
    vec2<f32>(0.0, 0.0),
    vec2<f32>(1.0, 0.0),
    vec2<f32>(0.0, 1.0),
    vec2<f32>(1.0, 1.0),
  );
  var order = array<u32, 6>(0u, 1u, 2u, 2u, 1u, 3u);
  let at = order[vertex_index];
  var out: VSOut;
  out.position = vec4<f32>(corners[at], 0.0, 1.0);
  if (EXACT) {
    let map = uv_map(vertex_index, corners, corner_uvs);
    out.g = map.g;
    out.c = map.c;
  } else {
    out.uv = corner_uvs[at];
  }
  return out;
}

// The UV of a fragment: from its whole pixel in the exact variant, interpolated otherwise.
fn frag_uv(position: vec4<f32>, g: vec4<f32>, c: vec2<f32>, interpolated: vec2<f32>) -> vec2<f32> {
  if (EXACT) {
    let p = frame_pixel(position);
    return c + vec2<f32>(g.x * p.x + g.y * p.y, g.z * p.x + g.w * p.y);
  }
  return interpolated;
}

// How fast the UV changes along the pixel axes, `(du/dx, du/dy, dv/dx, dv/dy)`: the exact variant
// has them from its map, the other measures them from the neighbouring fragments.
fn uv_rates(uv: vec2<f32>, g: vec4<f32>) -> vec4<f32> {
  if (EXACT) {
    return g;
  }
  return vec4<f32>(dpdx(uv.x), dpdy(uv.x), dpdx(uv.y), dpdy(uv.y));
}

// Sample the image at `uv`: the exact variant at a fixed level (a gradient would come from the
// neighbouring fragments).
fn sample_image(uv: vec2<f32>) -> vec4<f32> {
  if (EXACT) {
    return textureSampleLevel(image_tex, image_sampler, uv, 0.0);
  }
  return textureSample(image_tex, image_sampler, uv);
}

@vertex
fn vs_main(
  @builtin(vertex_index) vertex_index: u32,
  @location(0) p0: vec4<f32>,
  @location(1) p1: vec4<f32>,
  @location(2) opacity: f32,
  @location(3) fit: vec2<f32>,
  @location(4) radius: f32,
) -> VSOut {
  var out = corner(vertex_index, p0, p1);
  out.opacity = opacity;
  out.fit = fit;
  out.radius = radius;
  return out;
}

fn fit_uv(local_uv: vec2<f32>, fit: vec2<f32>) -> vec2<f32> {
  // Positive offsets describe a centered source crop (objectFit=cover).
  if (fit.x > 0.0 || fit.y > 0.0) {
    // The destination spans the centered source interval [fit, 1-fit].
    return fit + local_uv * (vec2<f32>(1.0, 1.0) - fit * 2.0);
  }

  // Negative offsets describe a centered destination inset (objectFit=contain).
  // Pixels outside the inset are transparent letterbox pixels.
  let inset = -fit;
  if (inset.x > 0.0 || inset.y > 0.0) {
    if (local_uv.x < inset.x || local_uv.x > 1.0 - inset.x
      || local_uv.y < inset.y || local_uv.y > 1.0 - inset.y) {
      discard;
    }
    return (local_uv - inset) / (vec2<f32>(1.0, 1.0) - inset * 2.0);
  }
  return local_uv;
}

fn edge_coverage(uv: vec2<f32>, rates: vec4<f32>) -> f32 {
  // A transformed quad is rasterized with one sample per pixel. Without an
  // explicit coverage ramp, a rotated sprite has hard stair-stepped edges
  // even though the source texture itself is linearly filtered. Keep exact
  // coverage for axis-aligned quads: rasterization already gives those edges
  // pixel-exact coverage, and fading UV boundaries would make opaque viewports
  // visibly transparent at their perimeter.
  let du_dx = rates.x;
  let du_dy = rates.y;
  let dv_dx = rates.z;
  let dv_dy = rates.w;
  let eps = 0.000001;
  let axis_aligned =
    abs(du_dy) + abs(dv_dx) <= eps ||
    abs(du_dx) + abs(dv_dy) <= eps;
  let edge_u = min(uv.x, 1.0 - uv.x);
  let edge_v = min(uv.y, 1.0 - uv.y);
  let coverage_u = smoothstep(0.0, max(abs(du_dx) + abs(du_dy), 0.0001), edge_u);
  let coverage_v = smoothstep(0.0, max(abs(dv_dx) + abs(dv_dy), 0.0001), edge_v);
  return select(coverage_u * coverage_v, 1.0, axis_aligned);
}

fn corner_mask(uv: vec2<f32>, radius: f32, rates: vec4<f32>) -> f32 {
  if (radius <= 0.0) {
    return 1.0;
  }
  let du = max(length(vec2<f32>(rates.x, rates.y)), 1e-6);
  let dv = max(length(vec2<f32>(rates.z, rates.w)), 1e-6);
  let quad_size = vec2<f32>(1.0 / du, 1.0 / dv);
  let hs = quad_size * 0.5;
  let r = min(radius, min(hs.x, hs.y));
  let p = (uv - vec2<f32>(0.5, 0.5)) * quad_size;
  let q = abs(p) - hs + vec2<f32>(r, r);
  let dist = min(max(q.x, q.y), 0.0) + length(max(q, vec2<f32>(0.0, 0.0))) - r;
  return clamp(-dist, 0.0, 1.0);
}

@fragment
fn fs_main(in: VSOut) -> @location(0) vec4<f32> {
  let uv = frag_uv(in.position, in.g, in.c, in.uv);
  let rates = uv_rates(uv, in.g);
  let mask = corner_mask(uv, in.radius, rates);
  if (mask <= 0.0) {
    discard;
  }
  let color = sample_image(fit_uv(uv, in.fit));
  let coverage = edge_coverage(uv, rates);
  return vec4<f32>(color.rgb, color.a * in.opacity * coverage * mask);
}

// Source targets already store premultiplied RGB. Scale both channels by the
// transform opacity/coverage before using premultiplied blend factors.
@fragment
fn fs_premultiplied(in: VSOut) -> @location(0) vec4<f32> {
  let uv = frag_uv(in.position, in.g, in.c, in.uv);
  let rates = uv_rates(uv, in.g);
  let mask = corner_mask(uv, in.radius, rates);
  if (mask <= 0.0) {
    discard;
  }
  let color = sample_image(fit_uv(uv, in.fit));
  let factor = in.opacity * edge_coverage(uv, rates) * mask;
  return vec4<f32>(color.rgb * factor, color.a * factor);
}


// ── Region variant: the image is a rectangle of a larger texture (an atlas) ────────────────────
//
// `region` is the rectangle in the texture's UV space (x, y, width, height). The quad's own UV
// (0..1) runs over the region; the sample is kept half a texel inside it, so the bilinear filter
// never reads a neighbour's texels, which is what a clamp-to-edge sampler does for an image of
// its own. Everything else (fit, rounding, coverage, opacity) is `fs_main`'s.

struct RegionOut {
  @builtin(position) position: vec4<f32>,
  @location(0) uv: vec2<f32>,
  @location(1) opacity: f32,
  @location(2) fit: vec2<f32>,
  @location(3) radius: f32,
  @location(4) @interpolate(flat) region: vec4<f32>,
  @location(5) @interpolate(flat) g: vec4<f32>,
  @location(6) @interpolate(flat) c: vec2<f32>,
}

@vertex
fn vs_region(
  @builtin(vertex_index) vertex_index: u32,
  @location(0) p0: vec4<f32>,
  @location(1) p1: vec4<f32>,
  @location(2) opacity: f32,
  @location(3) fit: vec2<f32>,
  @location(4) radius: f32,
  @location(5) region: vec4<f32>,
) -> RegionOut {
  let base = corner(vertex_index, p0, p1);
  var out: RegionOut;
  out.position = base.position;
  out.uv = base.uv;
  out.g = base.g;
  out.c = base.c;
  out.opacity = opacity;
  out.fit = fit;
  out.radius = radius;
  out.region = region;
  return out;
}

@fragment
fn fs_region(in: RegionOut) -> @location(0) vec4<f32> {
  let uv = frag_uv(in.position, in.g, in.c, in.uv);
  let rates = uv_rates(uv, in.g);
  let mask = corner_mask(uv, in.radius, rates);
  if (mask <= 0.0) {
    discard;
  }
  // The bilinear filter is done here, in the region's own texel coordinates, and not by the
  // sampler: a sampler rounds the sub-texel position of whole-atlas coordinates, so where the
  // image sits in the atlas, and how big the atlas is, would change the weights and the image would
  // not be drawn exactly as it would alone. Clamped half a texel inside the region, which is what
  // a clamp-to-edge sampler does for an image of its own.
  let dims = vec2<f32>(textureDimensions(image_tex));
  let origin = vec2<i32>(round(in.region.xy * dims));
  let size = round(in.region.zw * dims);
  let local = fit_uv(uv, in.fit);
  let p = clamp(local * size, vec2<f32>(0.5), size - vec2<f32>(0.5)) - vec2<f32>(0.5);
  let i = floor(p);
  let f = p - i;
  let a = vec2<i32>(i);
  let b = min(a + vec2<i32>(1), vec2<i32>(size) - vec2<i32>(1));
  let t00 = textureLoad(image_tex, origin + a, 0);
  let t10 = textureLoad(image_tex, origin + vec2<i32>(b.x, a.y), 0);
  let t01 = textureLoad(image_tex, origin + vec2<i32>(a.x, b.y), 0);
  let t11 = textureLoad(image_tex, origin + b, 0);
  let color = mix(mix(t00, t10, f.x), mix(t01, t11, f.x), f.y);
  return vec4<f32>(color.rgb, color.a * in.opacity * edge_coverage(uv, rates) * mask);
}
