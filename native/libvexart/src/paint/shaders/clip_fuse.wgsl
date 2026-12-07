// clip_fuse.wgsl
// Fused replacement for the offscreen clip chain
//   target(premult) -> unpremultiply copy -> image layer onto transparent
//   -> unpremultiply copy -> straight-alpha image composite.
// Each 8-bit quantisation step of the chain is reproduced explicitly so the
// bytes written to the destination are the same as the multi-pass chain.

@group(0) @binding(0) var t_src: texture_2d<f32>;
@group(0) @binding(1) var s_src: sampler;

struct VSOut {
  @builtin(position) position: vec4<f32>,
  @location(0) @interpolate(flat) off: vec2<f32>,
}

@vertex
fn vs_main(
  @builtin(vertex_index) vertex_index: u32,
  @location(0) rect: vec4<f32>,
  @location(1) off: vec4<f32>,
) -> VSOut {
  var quad_pos = array<vec2<f32>, 6>(
    vec2<f32>(0.0, 0.0),
    vec2<f32>(1.0, 0.0),
    vec2<f32>(0.0, 1.0),
    vec2<f32>(0.0, 1.0),
    vec2<f32>(1.0, 0.0),
    vec2<f32>(1.0, 1.0),
  );
  let pos = quad_pos[vertex_index];
  var out: VSOut;
  out.position = vec4<f32>(rect.x + pos.x * rect.z, rect.y + pos.y * rect.w, 0.0, 1.0);
  out.off = off.xy;
  return out;
}

fn q8(v: vec3<f32>) -> vec3<f32> {
  let p = pack4x8unorm(vec4<f32>(v, 0.0));
  return unpack4x8unorm(p).xyz;
}

fn unpremul(rgb: vec3<f32>, a: f32) -> vec3<f32> {
  return select(
    vec3<f32>(0.0),
    clamp(rgb / max(a, 0.000001), vec3<f32>(0.0), vec3<f32>(1.0)),
    a > 0.000001,
  );
}

@fragment
fn fs_main(in: VSOut) -> @location(0) vec4<f32> {
  let p = vec2<i32>(floor(in.position.xy + in.off));
  let t = textureLoad(t_src, p, 0);
  let a = t.a;
  // 1st copy: premultiplied -> straight, stored as unorm8.
  let s1 = q8(unpremul(t.rgb, a));
  // Image layer onto transparent target: blend src*a + 0*(1-a), stored unorm8.
  let c2 = q8(s1 * a);
  // 2nd copy: premultiplied -> straight, stored unorm8.
  let s2 = q8(unpremul(c2, a));
  return vec4<f32>(s2, a);
}
