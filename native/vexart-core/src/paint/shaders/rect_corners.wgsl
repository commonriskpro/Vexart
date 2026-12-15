struct VSOut {
  @builtin(position) position: vec4<f32>,
  // Interpolated variant: the position in the quad, 0 to 1.
  @location(0) uv: vec2<f32>,
  @location(1) fill_color: vec4<f32>,
  @location(2) stroke_color: vec4<f32>,
  @location(3) radii: vec4<f32>,
  @location(4) params0: vec4<f32>,
  @location(5) params1: vec4<f32>,
  // Exact variant: the centre of the quad, in the frame's pixels.
  @location(6) @interpolate(flat) center: vec2<f32>,
}

fn corner_radius(p: vec2<f32>, radii: vec4<f32>) -> f32 {
  if (p.x >= 0.0 && p.y < 0.0) { return radii.y; }
  if (p.x >= 0.0 && p.y >= 0.0) { return radii.z; }
  if (p.x < 0.0 && p.y >= 0.0) { return radii.w; }
  return radii.x;
}

fn sd_round_rect_corners(p: vec2<f32>, half_size: vec2<f32>, radii: vec4<f32>) -> f32 {
  let radius = corner_radius(p, radii);
  let q = abs(p) - (half_size - vec2<f32>(radius, radius));
  return length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - radius;
}

@vertex
fn vs_main(
  @builtin(vertex_index) vertex_index: u32,
  @location(0) rect: vec4<f32>,
  @location(1) fill_color: vec4<f32>,
  @location(2) stroke_color: vec4<f32>,
  @location(3) radii: vec4<f32>,
  @location(4) params0: vec4<f32>,
  @location(5) params1: vec4<f32>,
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
    out.center = frame_point(rect.xy) + vec2<f32>(params0.w, params1.x) * 0.5;
  } else {
    out.uv = uv;
  }
  out.fill_color = fill_color;
  out.stroke_color = stroke_color;
  out.radii = radii;
  out.params0 = params0;
  out.params1 = params1;
  return out;
}

@fragment
fn fs_main(in: VSOut) -> @location(0) vec4<f32> {
  let stroke_width = in.params0.x;
  let has_fill = in.params0.y;
  let has_stroke = in.params0.z;
  // Packed in TS as:
  //   params0 = (stroke_width, has_fill, has_stroke, boxW)
  //   params1 = (boxH, 0, 0, 0)
  // So the rect size is (params0.w, params1.x), NOT params1.xy.
  let size = vec2<f32>(in.params0.w, in.params1.x);
  var p: vec2<f32>;
  if (EXACT) {
    p = frame_pixel(in.position) - in.center;
  } else {
    p = in.uv * size - size * 0.5;
  }
  let half_size = size * 0.5;
  let sd = sd_round_rect_corners(p, half_size, in.radii);
  let aa = 1.0;
  if (sd > aa) { discard; }
  if (has_stroke > 0.5 && sd >= -stroke_width) {
    let alpha = select(1.0 - smoothstep(0.0, aa, sd), 1.0, sd <= 0.0);
    return vec4<f32>(in.stroke_color.rgb, in.stroke_color.a * alpha);
  }
  if (has_fill > 0.5) {
    let alpha = 1.0 - smoothstep(0.0, aa, sd);
    return vec4<f32>(in.fill_color.rgb, in.fill_color.a * alpha);
  }
  discard;
}
