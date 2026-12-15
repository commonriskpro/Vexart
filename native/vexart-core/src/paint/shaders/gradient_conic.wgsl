// gradient_conic.wgsl
// Conic (angular) gradient — NEW GPU pipeline (Slice 5b, cmd_kind = 14).
// Algorithm: compute atan2(uv.y - 0.5, uv.x - 0.5) normalised to [0,1],
// then mix from_color → to_color along that angle offset by start_angle.
// Optional corner-radius mask (uniform, uses box_w/box_h/radius).

struct VSOut {
  @builtin(position) position: vec4<f32>,
  // Interpolated variant: the quad's own coordinate.
  @location(0) uv: vec2<f32>,
  @location(1) box: vec2<f32>,
  @location(2) radius: f32,
  @location(3) from_color: vec4<f32>,
  @location(4) to_color: vec4<f32>,
  @location(5) start_angle: f32,
  // Exact variant: `uv = pixel * map.xy + map.zw` (`quad_map`, `quad_coord`).
  @location(6) @interpolate(flat) map: vec4<f32>,
}

fn rounded_mask(local: vec2<f32>, size: vec2<f32>, radius: f32) -> f32 {
  if (radius <= 0.0) {
    return 1.0;
  }
  let r = min(radius, min(size.x, size.y) * 0.5);
  let q = abs(local - size * 0.5) - (size * 0.5 - vec2<f32>(r, r));
  let outside = length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r;
  return clamp(-outside, 0.0, 1.0);
}

@vertex
fn vs_main(
  @builtin(vertex_index) vertex_index: u32,
  @location(0) rect: vec4<f32>,
  @location(1) box_radius: vec4<f32>,
  @location(2) from_color: vec4<f32>,
  @location(3) to_color: vec4<f32>,
  @location(4) angle_pad: vec4<f32>,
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
    out.map = quad_map(rect, vec2<f32>(1.0), vec2<f32>(0.0));
  } else {
    out.uv = uv;
  }
  out.box = box_radius.xy;
  out.radius = box_radius.z;
  out.from_color = from_color;
  out.to_color = to_color;
  out.start_angle = angle_pad.x;
  return out;
}

@fragment
fn fs_main(in: VSOut) -> @location(0) vec4<f32> {
  let uv = quad_coord(in.position, in.map, in.uv);
  let mask = rounded_mask(uv * in.box, in.box, in.radius);
  if (mask <= 0.0) {
    discard;
  }

  // Compute angle from center [0,1] UV, offset by start_angle, normalise to [0,1].
  let dx = uv.x - 0.5;
  let dy = uv.y - 0.5;
  let angle = atan2(dy, dx) - in.start_angle;
  let pi2 = 6.283185307179586; // 2 * PI
  // Normalise angle to [0, 1]
  let t = fract((angle / pi2) + 1.0); // + 1.0 ensures positive before fract
  let color = mix(in.from_color, in.to_color, t);
  return vec4<f32>(color.rgb, color.a * mask);
}
