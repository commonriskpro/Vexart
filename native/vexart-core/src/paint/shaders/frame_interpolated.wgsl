// The prelude of the interpolated variant of a paint shader (`pipelines::shader_source`): the one
// every target but a view's is drawn with. A fragment reads its place in the quad from a varying
// the rasterizer interpolates, as the shaders always did, and no immediate data is involved.
//
// `EXACT` is false, so the branches of a shader that read the frame are never taken; the two
// functions below exist only so the one source compiles in both variants.
const EXACT: bool = false;

fn frame_pixel(position: vec4<f32>) -> vec2<f32> {
  return position.xy;
}

fn frame_point(ndc: vec2<f32>) -> vec2<f32> {
  return ndc;
}
