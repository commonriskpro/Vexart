// backdrop_blur_atlas.wgsl: the entry point of the batched blur passes (`BlurPassInstance`, 64
// bytes): one instance per image, each with the region of the source it reads and the pixel where
// its destination region starts. The kernel is `backdrop_blur_core.wgsl`, which the pipeline
// concatenates in front of this file.

@vertex
fn vs_main(
  @builtin(vertex_index) vertex_index: u32,
  @location(0) rect: vec4<f32>,      // NDC rectangle of the destination region
  @location(1) blur_pad: vec4<f32>,  // radius, mode, scale, unused
  @location(2) source: vec4<f32>,    // x, y, width, height of the source region (texels)
  @location(3) origin: vec4<f32>,    // x, y of the destination region (pixels), unused, unused
) -> VSOut {
  return blur_vertex(vertex_index, rect, blur_pad, source, origin.xy);
}
