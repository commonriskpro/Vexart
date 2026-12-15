// native/vexart-core/src/paint/pipelines/image_transform.rs
// Transformed image pipeline — ported from bridge create_image_transform_pipeline (L1754-1844).
// Shader: shaders/image_transform.wgsl (extracted from bridge L1757-1845).
// Uses image_bind_group_layout (texture + sampler).

use wgpu::{BindGroupLayout, Device, RenderPipeline, TextureFormat};

pub(crate) fn create(
    device: &Device,
    format: TextureFormat,
    image_bgl: &BindGroupLayout,
    cache: Option<&wgpu::PipelineCache>,
    variant: super::Variant,
) -> RenderPipeline {
    create_with_blend(
        device,
        format,
        image_bgl,
        cache,
        wgpu::BlendState::ALPHA_BLENDING,
        "vexart-image-transform-pipeline",
        "vexart-image-transform-pipeline-layout",
        "fs_main",
        variant,
    )
}

/// Create the target-to-target variant. Retained targets already store
/// premultiplied RGBA, so their source factor must not multiply RGB by alpha a
/// second time. Uploaded and copied images continue using `create` above.
pub(crate) fn create_premultiplied(
    device: &Device,
    format: TextureFormat,
    image_bgl: &BindGroupLayout,
    cache: Option<&wgpu::PipelineCache>,
) -> RenderPipeline {
    create_with_blend(
        device,
        format,
        image_bgl,
        cache,
        wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING,
        "vexart-image-transform-premultiplied-pipeline",
        "vexart-image-transform-premultiplied-pipeline-layout",
        "fs_premultiplied",
        super::Variant::Interpolated,
    )
}

/// The variant that REPLACES the destination instead of blending over it, used to reset a
/// scissored rectangle of a retained target to transparent before it is recomposited
/// (a render pass's clear ignores the scissor). Drawn with the transparent fallback texture
/// the output is exactly `(0, 0, 0, 0)`, the value a clear to transparent writes.
pub(crate) fn create_replace(
    device: &Device,
    format: TextureFormat,
    image_bgl: &BindGroupLayout,
    cache: Option<&wgpu::PipelineCache>,
) -> RenderPipeline {
    create_with_blend(
        device,
        format,
        image_bgl,
        cache,
        wgpu::BlendState::REPLACE,
        "vexart-image-transform-replace-pipeline",
        "vexart-image-transform-replace-pipeline-layout",
        "fs_premultiplied",
        super::Variant::Interpolated,
    )
}

/// The region variant (`vs_region` / `fs_region`): the image is a rectangle of an atlas texture
/// (64-byte `SurfaceQuadInstance`), blended as a straight-alpha image like `create`.
pub(crate) fn create_region(
    device: &Device,
    format: TextureFormat,
    image_bgl: &BindGroupLayout,
    cache: Option<&wgpu::PipelineCache>,
) -> RenderPipeline {
    build(
        device,
        format,
        image_bgl,
        cache,
        wgpu::BlendState::ALPHA_BLENDING,
        "vexart-image-transform-region-pipeline",
        "vexart-image-transform-region-pipeline-layout",
        ("vs_region", "fs_region"),
        true,
        super::Variant::Interpolated,
    )
}

#[allow(clippy::too_many_arguments)]
fn create_with_blend(
    device: &Device,
    format: TextureFormat,
    image_bgl: &BindGroupLayout,
    cache: Option<&wgpu::PipelineCache>,
    blend: wgpu::BlendState,
    pipeline_label: &'static str,
    layout_label: &'static str,
    fragment_entry: &'static str,
    variant: super::Variant,
) -> RenderPipeline {
    build(device, format, image_bgl, cache, blend, pipeline_label, layout_label, ("vs_main", fragment_entry), false, variant)
}

#[allow(clippy::too_many_arguments)]
fn build(
    device: &Device,
    format: TextureFormat,
    image_bgl: &BindGroupLayout,
    cache: Option<&wgpu::PipelineCache>,
    blend: wgpu::BlendState,
    pipeline_label: &'static str,
    layout_label: &'static str,
    (vertex_entry, fragment_entry): (&'static str, &'static str),
    region: bool,
    variant: super::Variant,
) -> RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("vexart-image-transform-shader"),
        source: wgpu::ShaderSource::Wgsl(super::shader_source(include_str!("../shaders/image_transform.wgsl"), variant).into()),
    });

    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(layout_label),
        bind_group_layouts: &[Some(image_bgl)],
        immediate_size: variant.immediate_size(),
    });

    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(pipeline_label),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some(vertex_entry),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: if region {
                    std::mem::size_of::<crate::paint::instances::SurfaceQuadInstance>()
                } else {
                    std::mem::size_of::<crate::paint::instances::BridgeImageTransformInstance>()
                } as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: if region { &REGION_ATTRIBUTES } else { &ATTRIBUTES },
            })],
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some(fragment_entry),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(blend),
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

/// The instance attributes of the image-transform ABI (48 bytes): `p0` and `p1` (the four
/// corners), `opacity`, `fit` (signed centred crop/inset fractions, packed in the ABI's padding
/// lanes) and `radius` (corner radius in destination pixels).
const ATTRIBUTES: [wgpu::VertexAttribute; 5] = [
    wgpu::VertexAttribute { offset: 0, shader_location: 0, format: wgpu::VertexFormat::Float32x4 },
    wgpu::VertexAttribute { offset: 16, shader_location: 1, format: wgpu::VertexFormat::Float32x4 },
    wgpu::VertexAttribute { offset: 32, shader_location: 2, format: wgpu::VertexFormat::Float32 },
    wgpu::VertexAttribute { offset: 36, shader_location: 3, format: wgpu::VertexFormat::Float32x2 },
    wgpu::VertexAttribute { offset: 44, shader_location: 4, format: wgpu::VertexFormat::Float32 },
];

/// `ATTRIBUTES` plus `region` (`@location(5)`, the atlas rectangle in UV space) after them.
const REGION_ATTRIBUTES: [wgpu::VertexAttribute; 6] = [
    ATTRIBUTES[0],
    ATTRIBUTES[1],
    ATTRIBUTES[2],
    ATTRIBUTES[3],
    ATTRIBUTES[4],
    wgpu::VertexAttribute { offset: 48, shader_location: 5, format: wgpu::VertexFormat::Float32x4 },
];
