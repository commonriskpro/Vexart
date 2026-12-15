// paint/shaders/msdf_text.wgsl
// Dual-mode text rendering shader — Phase 2b (cmd_kind = 18).
// Per design §4.3, REQ-2B-203, task 4.3.
//
// Supports two atlas modes via ids.y (msdf_flag):
//   mode 0 = bitmap atlas: alpha-channel coverage (supersampled, GPU-filtered)
//   mode 1 = MSDF atlas: RGB median + smoothstep for resolution-independent AA
//
// Instance layout (MsdfGlyphInstance, 16 floats = 64 bytes):
//   @location(0) pos_size: vec4<f32>  — x, y, w, h  (NDC quad)
//   @location(1) uv_rect:  vec4<f32>  — uv_x, uv_y, uv_w, uv_h (atlas UV)
//   @location(2) color:    vec4<f32>  — r, g, b, a
//   @location(3) ids:      vec4<u32>  — atlas_id, msdf_flag, pad1, pad2

@group(0) @binding(0) var t_atlas: texture_2d<f32>;
@group(0) @binding(1) var s_atlas: sampler;

struct VSOut {
  @builtin(position) position: vec4<f32>,
  // Interpolated variant: the atlas UV.
  @location(0) uv: vec2<f32>,
  @location(1) color: vec4<f32>,
  @location(2) @interpolate(flat) mode: u32,
  // Exact variant: `atlas uv = pixel * map.xy + map.zw` (`quad_map`, `quad_coord`).
  @location(3) @interpolate(flat) map: vec4<f32>,
}

@vertex
fn vs_main(
  @builtin(vertex_index) vertex_index: u32,
  @location(0) pos_size: vec4<f32>,   // x, y, w, h (NDC position + size)
  @location(1) uv_rect:  vec4<f32>,   // uv_x, uv_y, uv_w, uv_h
  @location(2) color:    vec4<f32>,   // r, g, b, a
  @location(3) ids:      vec4<u32>,   // atlas_id, msdf_flag, pad1, pad2
) -> VSOut {
  // 2-triangle quad (6 vertices, CCW).
  var quad = array<vec2<f32>, 6>(
    vec2<f32>(0.0, 0.0),
    vec2<f32>(1.0, 0.0),
    vec2<f32>(0.0, 1.0),
    vec2<f32>(0.0, 1.0),
    vec2<f32>(1.0, 0.0),
    vec2<f32>(1.0, 1.0),
  );

  let local = quad[vertex_index];

  // NDC position: x,y is top-left corner in NDC, w,h are signed sizes.
  let ndc_x = pos_size.x + local.x * pos_size.z;
  let ndc_y = pos_size.y + local.y * pos_size.w;

  var out: VSOut;
  out.position = vec4<f32>(ndc_x, ndc_y, 0.0, 1.0);
  if (EXACT) {
    // The atlas rectangle the quad shows is `uv_rect`.
    out.map = quad_map(pos_size, uv_rect.zw, uv_rect.xy);
  } else {
    // Atlas UV: top-left is (uv_rect.x, uv_rect.y), size is (uv_rect.z, uv_rect.w).
    out.uv = vec2<f32>(uv_rect.x + local.x * uv_rect.z, uv_rect.y + local.y * uv_rect.w);
  }
  out.color = color;
  out.mode = ids.y;  // 0 = bitmap, 1 = MSDF
  return out;
}

fn median3(r: f32, g: f32, b: f32) -> f32 {
  return max(min(r, g), min(max(r, g), b));
}

@fragment
fn fs_main(in: VSOut) -> @location(0) vec4<f32> {
  // Atlas UV: the exact variant derives it from the fragment's pixel (see `frame_exact.wgsl`), so a
  // glyph is sampled at the same place wherever its frame is, and samples a fixed level.
  let uv = quad_coord(in.position, in.map, in.uv);
  var sampled: vec4<f32>;
  if (EXACT) {
    sampled = textureSampleLevel(t_atlas, s_atlas, uv, 0.0);
  } else {
    sampled = textureSample(t_atlas, s_atlas, uv);
  }

  var alpha: f32;
  if (in.mode == 1u) {
    // MSDF mode: compute distance from RGB channels using median-of-three.
    let sd = median3(sampled.r, sampled.g, sampled.b);
    // Atlas is 1024x1024 with SDF_RANGE = 4.0 texels (see font/msdf_atlas.rs).
    let unit_range = vec2<f32>(4.0 / 1024.0, 4.0 / 1024.0);
    // How fast the atlas UV changes per pixel: the exact variant knows it (`uv_rect / quad`, the
    // quad is axis-aligned), the other measures it from the neighbouring fragments.
    var rate: vec2<f32>;
    if (EXACT) {
      rate = abs(in.map.xy);
    } else {
      rate = fwidth(in.uv);
    }
    let screen_tex_size = vec2<f32>(1.0) / max(rate, vec2<f32>(1e-6));
    let screen_px_range = max(0.5 * dot(unit_range, screen_tex_size), 1.0);
    let screen_px_dist = screen_px_range * (sd - 0.5);
    // Tight ~0.9px AA transition so stems reach full 1.0 coverage at small sizes.
    let coverage = smoothstep(-0.45, 0.45, screen_px_dist);
    // Subtle perceptual gamma shaping for Rgba8Unorm alpha blending:
    // preserves solid interior colors (0.0/1.0) while keeping light-on-dark stems crisp.
    let luma = dot(in.color.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    let gamma = mix(1.08, 0.82, luma);
    alpha = select(coverage, pow(max(coverage, 1e-5), gamma), coverage > 0.0 && coverage < 1.0);
  } else {
    // Bitmap mode: glyph coverage in alpha channel (supersampled, GPU-filtered).
    alpha = sampled.a;
  }

  return vec4<f32>(in.color.rgb, in.color.a * alpha);
}
