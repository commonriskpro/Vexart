// native/vexart-core/src/paint/pipelines/rect_corners.rs
// Per-corner radius rect pipeline — ported from bridge create_shape_rect_corners_pipeline (L1113-1230).
// Shader: shaders/rect_corners.wgsl (extracted from bridge L1116-1231).

use wgpu::{Device, RenderPipeline, TextureFormat};

pub(crate) fn create(
    device: &Device,
    format: TextureFormat,
    cache: Option<&wgpu::PipelineCache>,
    variant: super::Variant,
) -> RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("vexart-rect-corners-shader"),
        source: wgpu::ShaderSource::Wgsl(super::shader_source(include_str!("../shaders/rect_corners.wgsl"), variant).into()),
    });

    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("vexart-rect-corners-pipeline"),
        layout: Some(&super::frame_layout(device, "vexart-rect-corners-pipeline-layout", variant)),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<
                    crate::paint::instances::BridgeShapeRectCornersInstance,
                >() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &[
                    // @location(0) rect: vec4<f32> — x, y, w, h
                    wgpu::VertexAttribute {
                        offset: 0,
                        shader_location: 0,
                        format: wgpu::VertexFormat::Float32x4,
                    },
                    // @location(1) fill_color: vec4<f32>
                    wgpu::VertexAttribute {
                        offset: 16,
                        shader_location: 1,
                        format: wgpu::VertexFormat::Float32x4,
                    },
                    // @location(2) stroke_color: vec4<f32>
                    wgpu::VertexAttribute {
                        offset: 32,
                        shader_location: 2,
                        format: wgpu::VertexFormat::Float32x4,
                    },
                    // @location(3) radii: vec4<f32> — tl, tr, br, bl
                    wgpu::VertexAttribute {
                        offset: 48,
                        shader_location: 3,
                        format: wgpu::VertexFormat::Float32x4,
                    },
                    // @location(4) params0: vec4<f32> — stroke_width, has_fill, has_stroke, size_x
                    wgpu::VertexAttribute {
                        offset: 64,
                        shader_location: 4,
                        format: wgpu::VertexFormat::Float32x4,
                    },
                    // @location(5) params1: vec4<f32> — size_y, pad...
                    wgpu::VertexAttribute {
                        offset: 80,
                        shader_location: 5,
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
