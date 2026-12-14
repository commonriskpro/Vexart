// native/vexart-core/src/paint/pipelines/unpremultiply_pack_rects.rs
// GPU compute pipeline to unpremultiply several rectangles of a premultiplied RGBA target and
// pack them, back to back, into one contiguous buffer of straight-alpha u32 pixels (the
// region readback of partial emission).

use wgpu::{BindGroupLayout, ComputePipeline, Device};

pub(crate) fn create_bind_group_layout(device: &Device) -> BindGroupLayout {
    let compute_buffer = |binding: u32, ty: wgpu::BufferBindingType| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer { ty, has_dynamic_offset: false, min_binding_size: None },
        count: None,
    };
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("vexart-unpremultiply-pack-rects-bgl"),
        entries: &[
            // @binding(0): t_input: texture_2d<f32>
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            // @binding(1): output_buffer: array<u32> (storage, read_write)
            compute_buffer(1, wgpu::BufferBindingType::Storage { read_only: false }),
            // @binding(2): rects: array<Rect> (storage, read)
            compute_buffer(2, wgpu::BufferBindingType::Storage { read_only: true }),
            // @binding(3): params: Params (uniform)
            compute_buffer(3, wgpu::BufferBindingType::Uniform),
        ],
    })
}

pub(crate) fn create(
    device: &Device,
    bgl: &BindGroupLayout,
    cache: Option<&wgpu::PipelineCache>,
) -> ComputePipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("vexart-unpremultiply-pack-rects-shader"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/unpremultiply_pack_rects.wgsl").into()),
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("vexart-unpremultiply-pack-rects-pipeline-layout"),
        bind_group_layouts: &[Some(bgl)],
        immediate_size: 0,
    });
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("vexart-unpremultiply-pack-rects-pipeline"),
        layout: Some(&pipeline_layout),
        module: &shader,
        entry_point: Some("cs_main"),
        compilation_options: wgpu::PipelineCompilationOptions::default(),
        cache,
    })
}
