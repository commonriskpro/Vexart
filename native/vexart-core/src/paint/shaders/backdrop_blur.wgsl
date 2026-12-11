// backdrop_blur.wgsl: the wire kind 15 entry point (a 32-byte `BackdropBlurInstance`: the pass
// covers one whole texture). The kernel is `backdrop_blur_core.wgsl`, which the pipeline
// concatenates in front of this file.

@vertex
fn vs_main(
  @builtin(vertex_index) vertex_index: u32,
  @location(0) rect: vec4<f32>,
  @location(1) blur_pad: vec4<f32>, // radius, mode, scale, unused
) -> VSOut {
  return blur_vertex(vertex_index, rect, blur_pad, vec4<f32>(0.0), vec2<f32>(0.0));
}
