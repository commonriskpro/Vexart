// Shared by both variants of a paint shader, after the variant's prelude (`frame_exact.wgsl` or
// `frame_interpolated.wgsl`).

// What the vertex stage passes the exact variant for a quad whose `rect` is in NDC (x, y,
// width, height): a fragment's coordinate in the quad is `origin + (its pixel - the quad's
// top-left) * scale / (the quad's size in pixels)`, linear in the pixel, so it is stored as
// `pixel * map.xy + map.zw` (`quad_coord`).
fn quad_map(rect: vec4<f32>, scale: vec2<f32>, origin: vec2<f32>) -> vec4<f32> {
  let tl = frame_point(rect.xy);
  let k = scale / (frame_point(rect.xy + rect.zw) - tl);
  return vec4<f32>(k, origin - tl * k);
}

// A fragment's coordinate in its quad: derived from its whole pixel in the exact variant (the same
// bits at any origin), the interpolated varying otherwise.
fn quad_coord(position: vec4<f32>, map: vec4<f32>, interpolated: vec2<f32>) -> vec2<f32> {
  if (EXACT) {
    return frame_pixel(position) * map.xy + map.zw;
  }
  return interpolated;
}
