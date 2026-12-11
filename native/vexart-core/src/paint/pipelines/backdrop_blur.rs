// native/vexart-core/src/paint/pipelines/backdrop_blur.rs
// Backdrop blur pipeline — NEW GPU pipeline (Slice 5b, cmd_kind = 15).
// Replaces apply_box_blur_rgba (bridge L2427-2480) with a GPU equivalent.
// Shader: shaders/backdrop_blur_core.wgsl (separable Gaussian passes, optionally on a coarser
// grid) behind one of two entry files: `backdrop_blur.wgsl`, the 32-byte wire kind 15 instance
// (a pass over a whole texture), and `backdrop_blur_atlas.wgsl`, the 64-byte instance of the
// batched passes (`create_atlas`: one instance per image, each with its own source region).
// Uses image_bind_group_layout (texture + sampler at fragment stage).
// Per design §17.2, §17.6, task 5b.2.

use wgpu::{BindGroupLayout, Device, RenderPipeline, TextureFormat};

const CORE: &str = include_str!("../shaders/backdrop_blur_core.wgsl");

/// The wire kind 15 pipeline: one whole-texture pass per 32-byte instance.
pub(crate) fn create(
    device: &Device,
    format: TextureFormat,
    image_bgl: &BindGroupLayout,
    cache: Option<&wgpu::PipelineCache>,
) -> RenderPipeline {
    let entry = include_str!("../shaders/backdrop_blur.wgsl");
    let stride = std::mem::size_of::<crate::paint::instances::BackdropBlurInstance>();
    create_with(device, format, image_bgl, cache, entry, stride, &[0, 16])
}

/// The pipeline of the batched passes: one 64-byte instance per image (`BlurPassInstance`).
pub(crate) fn create_atlas(
    device: &Device,
    format: TextureFormat,
    image_bgl: &BindGroupLayout,
    cache: Option<&wgpu::PipelineCache>,
) -> RenderPipeline {
    let entry = include_str!("../shaders/backdrop_blur_atlas.wgsl");
    let stride = std::mem::size_of::<crate::paint::instances::BlurPassInstance>();
    create_with(device, format, image_bgl, cache, entry, stride, &[0, 16, 32, 48])
}

/// Build the pipeline for `entry` appended to the shared kernel; `offsets` are the byte offsets of
/// the instance's `vec4` attributes, in shader location order.
fn create_with(
    device: &Device,
    format: TextureFormat,
    image_bgl: &BindGroupLayout,
    cache: Option<&wgpu::PipelineCache>,
    entry: &str,
    stride: usize,
    offsets: &[u64],
) -> RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("vexart-backdrop-blur-shader"),
        source: wgpu::ShaderSource::Wgsl(format!("{CORE}\n{entry}").into()),
    });
    let attributes: Vec<wgpu::VertexAttribute> = offsets
        .iter()
        .enumerate()
        .map(|(location, &offset)| wgpu::VertexAttribute { offset, shader_location: location as u32, format: wgpu::VertexFormat::Float32x4 })
        .collect();

    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("vexart-backdrop-blur-pipeline-layout"),
        bind_group_layouts: &[Some(image_bgl)],
        immediate_size: 0,
    });

    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("vexart-backdrop-blur-pipeline"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: stride as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &attributes,
            })],
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                // Effect destinations are cleared before each pass. Replace
                // is required here: alpha blending would premultiply each
                // intermediate's RGB by its alpha and darken translucent blur
                // edges on the following pass.
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache,
    })
}
