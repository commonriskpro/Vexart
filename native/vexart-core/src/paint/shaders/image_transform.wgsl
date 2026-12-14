struct VSOut {
  @builtin(position) position: vec4<f32>,
  @location(0) uv: vec2<f32>,
  @location(1) opacity: f32,
  // Signed object-fit inset/crop fractions. Positive values crop the source
  // (cover); negative values inset the destination (contain). Zero means
  // stretch/fill. These are packed in the transform instance's two padding
  // lanes so the existing 48-byte image transform ABI remains unchanged.
  @location(2) fit: vec2<f32>,
  @location(3) radius: f32,
}

@group(0) @binding(0) var image_tex: texture_2d<f32>;
@group(0) @binding(1) var image_sampler: sampler;

// The corner `vertex_index` of the two triangles of the quad: its position and its UV.
fn corner(vertex_index: u32, p0: vec4<f32>, p1: vec4<f32>) -> VSOut {
  var positions = array<vec2<f32>, 6>(
    vec2<f32>(p0.x, p0.y),
    vec2<f32>(p0.z, p0.w),
    vec2<f32>(p1.x, p1.y),
    vec2<f32>(p1.x, p1.y),
    vec2<f32>(p0.z, p0.w),
    vec2<f32>(p1.z, p1.w),
  );
  var uvs = array<vec2<f32>, 6>(
    vec2<f32>(0.0, 0.0),
    vec2<f32>(1.0, 0.0),
    vec2<f32>(0.0, 1.0),
    vec2<f32>(0.0, 1.0),
    vec2<f32>(1.0, 0.0),
    vec2<f32>(1.0, 1.0),
  );
  var out: VSOut;
  out.position = vec4<f32>(positions[vertex_index], 0.0, 1.0);
  out.uv = uvs[vertex_index];
  return out;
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

fn edge_coverage(uv: vec2<f32>) -> f32 {
  // A transformed quad is rasterized with one sample per pixel. Without an
  // explicit coverage ramp, a rotated sprite has hard stair-stepped edges
  // even though the source texture itself is linearly filtered. Keep exact
  // coverage for axis-aligned quads: rasterization already gives those edges
  // pixel-exact coverage, and fading UV boundaries would make opaque viewports
  // visibly transparent at their perimeter.
  let du_dx = dpdx(uv.x);
  let du_dy = dpdy(uv.x);
  let dv_dx = dpdx(uv.y);
  let dv_dy = dpdy(uv.y);
  let eps = 0.000001;
  let axis_aligned =
    abs(du_dy) + abs(dv_dx) <= eps ||
    abs(du_dx) + abs(dv_dy) <= eps;
  let edge_u = min(uv.x, 1.0 - uv.x);
  let edge_v = min(uv.y, 1.0 - uv.y);
  let coverage_u = smoothstep(0.0, max(fwidth(uv.x), 0.0001), edge_u);
  let coverage_v = smoothstep(0.0, max(fwidth(uv.y), 0.0001), edge_v);
  return select(coverage_u * coverage_v, 1.0, axis_aligned);
}

fn corner_mask(uv: vec2<f32>, radius: f32) -> f32 {
  if (radius <= 0.0) {
    return 1.0;
  }
  let du = max(length(vec2<f32>(dpdx(uv.x), dpdy(uv.x))), 1e-6);
  let dv = max(length(vec2<f32>(dpdx(uv.y), dpdy(uv.y))), 1e-6);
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
  let mask = corner_mask(in.uv, in.radius);
  if (mask <= 0.0) {
    discard;
  }
  let color = textureSample(image_tex, image_sampler, fit_uv(in.uv, in.fit));
  let coverage = edge_coverage(in.uv);
  return vec4<f32>(color.rgb, color.a * in.opacity * coverage * mask);
}

// Source targets already store premultiplied RGB. Scale both channels by the
// transform opacity/coverage before using premultiplied blend factors.
@fragment
fn fs_premultiplied(in: VSOut) -> @location(0) vec4<f32> {
  let mask = corner_mask(in.uv, in.radius);
  if (mask <= 0.0) {
    discard;
  }
  let color = textureSample(image_tex, image_sampler, fit_uv(in.uv, in.fit));
  let factor = in.opacity * edge_coverage(in.uv) * mask;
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
  out.opacity = opacity;
  out.fit = fit;
  out.radius = radius;
  out.region = region;
  return out;
}

@fragment
fn fs_region(in: RegionOut) -> @location(0) vec4<f32> {
  let mask = corner_mask(in.uv, in.radius);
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
  let local = fit_uv(in.uv, in.fit);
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
  return vec4<f32>(color.rgb, color.a * in.opacity * edge_coverage(in.uv) * mask);
}
