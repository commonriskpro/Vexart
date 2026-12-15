// The exact variant of a paint shader's prelude (`pipelines::shader_source`): what a draw into a
// target view uses.
//
// A view is a window of a larger texture (a cell of an atlas). Interpolating a varying (a UV, a
// local position) across a quad does not give the same value in every window: the rasterizer's
// precision follows the quad's absolute position, so a surface drawn at another place of the atlas
// would differ in the last bits and, after a threshold or a rounding, in a level. A fragment instead
// derives where it is in its quad from integers: `frame_pixel` is its whole pixel minus the window's
// origin (exact), `frame_point` puts a vertex of the quad in the same coordinates (the same
// arithmetic on the same inputs whatever the origin), so every value computed from both is
// identical wherever the window is.
//
// `origin` and `size` are the window's, in whole pixels (exact in f32 below 2^24); they are set as
// immediate data whenever the window changes (`pipelines::set_frame`). Standalone targets and the
// main target use the interpolated variant (`frame_interpolated.wgsl`), which reads none of this.
const EXACT: bool = true;

struct Frame {
  origin: vec2<f32>,
  size: vec2<f32>,
}

var<immediate> frame: Frame;

// The centre of the fragment's pixel, in the window's pixels.
fn frame_pixel(position: vec4<f32>) -> vec2<f32> {
  return vec2<f32>(vec2<i32>(floor(position.xy)) - vec2<i32>(frame.origin)) + vec2<f32>(0.5);
}

// A point in normalised device coordinates (y up), in the window's pixels (y down).
fn frame_point(ndc: vec2<f32>) -> vec2<f32> {
  return vec2<f32>((ndc.x + 1.0) * 0.5 * frame.size.x, (1.0 - ndc.y) * 0.5 * frame.size.y);
}
