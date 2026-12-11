// native/vexart-core/src/paint/pipelines/backdrop_composite.rs
// Draws a filtered backdrop (a region of a backdrop atlas) onto its target, corners rounded.
// Shader: shaders/backdrop_composite.wgsl. Not a wire kind: `Context::draw_backdrop` records it
// into the target's open pass.

use wgpu::{BindGroupLayout, Device, RenderPipeline, TextureFormat};

pub(crate) fn create(
    device: &Device,
    format: TextureFormat,
    image_bgl: &BindGroupLayout,
    cache: Option<&wgpu::PipelineCache>,
) -> RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("vexart-backdrop-composite-shader"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/backdrop_composite.wgsl").into()),
    });

    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("vexart-backdrop-composite-pipeline-layout"),
        bind_group_layouts: &[Some(image_bgl)],
        immediate_size: 0,
    });

    let attributes: Vec<wgpu::VertexAttribute> = (0..4)
        .map(|i| wgpu::VertexAttribute { offset: i * 16, shader_location: i as u32, format: wgpu::VertexFormat::Float32x4 })
        .collect();

    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("vexart-backdrop-composite-pipeline"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<crate::paint::instances::BackdropQuadInstance>() as u64,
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
                // The atlas holds straight alpha, like every image: the same blend as `image`.
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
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
