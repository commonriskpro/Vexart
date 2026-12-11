// backdrop_composite.wgsl
// Draws one filtered backdrop (a region of an atlas that `composite::backdrop` filled) onto its
// target: the region is copied texel for texel, its corners are rounded by the rounded-rectangle
// signed distance (the same anti-aliased cut as `image_mask.wgsl`) and the result is blended over
// what is already there, exactly as drawing the masked region as an image does, in the same pass
// as the rest of the target's drawing.

@group(0) @binding(0) var t_atlas: texture_2d<f32>;
@group(0) @binding(1) var s_unused: sampler;

struct VSOut {
  @builtin(position) position: vec4<f32>,
  @location(0) @interpolate(flat) origin: vec4<f32>,
  @location(1) @interpolate(flat) radii: vec4<f32>,
  @location(2) @interpolate(flat) size: vec4<f32>,
}

@vertex
fn vs_main(
  @builtin(vertex_index) vertex_index: u32,
  @location(0) rect: vec4<f32>,
  @location(1) origin: vec4<f32>,
  @location(2) radii: vec4<f32>,
  @location(3) size: vec4<f32>,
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
  out.origin = origin;
  out.radii = radii;
  out.size = size;
  return out;
}

/// Signed distance to a rounded rectangle (see `image_mask.wgsl`): `p` is relative to the centre,
/// `hs` the half size, `radii` (tl, tr, br, bl).
fn sd_rounded_rect(p: vec2<f32>, hs: vec2<f32>, radii: vec4<f32>) -> f32 {
  var r = radii;
  if (p.x > 0.0) {
    r.x = r.y;
    r.w = r.z;
  }
  let radius = select(r.w, r.x, p.y <= 0.0);
  let q = abs(p) - hs + vec2<f32>(radius, radius);
  return min(max(q.x, q.y), 0.0) + length(max(q, vec2<f32>(0.0, 0.0))) - radius;
}

@fragment
fn fs_main(in: VSOut) -> @location(0) vec4<f32> {
  // The pixel inside the region, and the atlas texel it reads (one to one: no filtering).
  let local = in.position.xy - in.origin.zw;
  let texel = vec2<i32>(in.origin.xy) + vec2<i32>(local);
  let sampled = textureLoad(t_atlas, texel, 0);
  if (in.size.z < 0.5) {
    return sampled;
  }
  let hs = in.size.xy * 0.5;
  let dist = sd_rounded_rect(local - hs, hs, in.radii);
  let coverage = clamp(-dist, 0.0, 1.0);
  if (coverage <= 0.0) {
    discard;
  }
  return vec4<f32>(sampled.rgb, sampled.a * coverage);
}
