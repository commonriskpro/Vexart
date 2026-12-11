// native/vexart-core/src/paint/pipelines/backdrop_filter.rs
// Backdrop filter pipeline — NEW GPU pipeline (Slice 5b, cmd_kind = 16).
// Replaces apply_backdrop_filters_rgba (bridge L2481-2579) with a 7-op GPU chain.
// Shader: shaders/backdrop_filter.wgsl (authored from scratch, algorithm from bridge).
// Uses image_bind_group_layout (texture + sampler at fragment stage).
// Per design §17.2, §17.6, task 5b.3.

use wgpu::{BindGroupLayout, Device, RenderPipeline, TextureFormat};

pub(crate) fn create(
    device: &Device,
    format: TextureFormat,
    image_bgl: &BindGroupLayout,
    cache: Option<&wgpu::PipelineCache>,
) -> RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("vexart-backdrop-filter-shader"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/backdrop_filter.wgsl").into()),
    });

    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("vexart-backdrop-filter-pipeline-layout"),
        bind_group_layouts: &[Some(image_bgl)],
        immediate_size: 0,
    });

    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("vexart-backdrop-filter-pipeline"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<crate::paint::instances::BackdropFilterInstance>()
                    as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &[
                    // @location(0) rect: vec4<f32> — x, y, w, h (NDC)
                    wgpu::VertexAttribute {
                        offset: 0,
                        shader_location: 0,
                        format: wgpu::VertexFormat::Float32x4,
                    },
                    // @location(1) params0: vec4<f32> — brightness, contrast, saturate, grayscale
                    wgpu::VertexAttribute {
                        offset: 16,
                        shader_location: 1,
                        format: wgpu::VertexFormat::Float32x4,
                    },
                    // @location(2) params1: vec4<f32> — invert, sepia, hue_rotate_deg, _pad
                    wgpu::VertexAttribute {
                        offset: 32,
                        shader_location: 2,
                        format: wgpu::VertexFormat::Float32x4,
                    },
                ],
            })],
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                // Filter destinations are cleared and the shader emits
                // straight RGBA. Blending would premultiply generated images
                // before they are composited by the normal image pipeline.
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
