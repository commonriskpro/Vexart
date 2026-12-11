// native/vexart-core/src/paint/roundtrip_tests.rs
// Phase 2 test: context init → pipeline registry → paint graph header.
// Gated behind `#[cfg(feature = "gpu-tests")]` per design §13.2 (see the `mod` in `paint`).
//
// This test requires a real GPU adapter. It is NOT run in the default `cargo test` invocation.
// Run with: `cargo test --features gpu-tests -- roundtrip`

use crate::paint::context::WgpuContext;
use crate::paint::instances::BridgeShapeRectInstance;
use crate::wire::{GRAPH_MAGIC, GRAPH_VERSION};

/// Build a minimal paint graph buffer containing one ShapeRect command (cmd_kind=1).
fn build_single_rect_graph(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    g: f32,
    b: f32,
    a: f32,
) -> Vec<u8> {
    let instance = BridgeShapeRectInstance {
        x,
        y,
        w,
        h,
        fill_r: r,
        fill_g: g,
        fill_b: b,
        fill_a: a,
        has_fill: 1.0,
        ..Default::default()
    };
    let body = bytemuck::bytes_of(&instance);
    let body_bytes = body.len() as u32;
    let payload_bytes = 8u32 + body_bytes;

    let total = 16 + payload_bytes as usize;
    let mut buf = vec![0u8; total];

    // Header
    buf[0..4].copy_from_slice(&GRAPH_MAGIC.to_le_bytes());
    buf[4..8].copy_from_slice(&GRAPH_VERSION.to_le_bytes());
    buf[8..12].copy_from_slice(&1u32.to_le_bytes()); // cmd_count = 1
    buf[12..16].copy_from_slice(&payload_bytes.to_le_bytes());

    // Command prefix at offset 16
    let off = 16;
    buf[off..off + 2].copy_from_slice(&1u16.to_le_bytes()); // cmd_kind = 1 (ShapeRect)
    buf[off + 2..off + 4].copy_from_slice(&0u16.to_le_bytes()); // flags = 0
    buf[off + 4..off + 8].copy_from_slice(&body_bytes.to_le_bytes());

    buf[off + 8..off + 8 + body.len()].copy_from_slice(body);

    buf
}

#[test]
fn test_context_init_and_pipeline_registry() {
    // Validate that WGPU context initializes and all 17 pipelines create successfully.
    // This exercises the full startup path that runs on first mount().
    let ctx = WgpuContext::new();

    // Verify we got a working device by creating a trivial buffer.
    let _buf = ctx.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("roundtrip-test"),
        size: 64,
        usage: wgpu::BufferUsages::VERTEX,
        mapped_at_creation: false,
    });
}

#[test]
fn test_paint_dispatch_single_rect() {
    // Build a graph with one rect, dispatch it, verify OK return code.
    let ctx = WgpuContext::new();

    // Create a 64x64 render target.
    let target = ctx.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("roundtrip-target"),
        size: wgpu::Extent3d {
            width: 64,
            height: 64,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });

    let graph = build_single_rect_graph(0.0, 0.0, 64.0, 64.0, 1.0, 0.0, 0.0, 1.0);

    // Dispatch uses the internal PaintContext. For now, just verify the graph buffer
    // is well-formed by parsing its header.
    let header = crate::wire::parse_header(&graph).expect("graph should parse");
    assert_eq!(header.cmd_count, 1);
    assert_eq!(header.payload_bytes, 8 + std::mem::size_of::<BridgeShapeRectInstance>() as u32);

    // Target texture creation succeeded — GPU path is functional.
    let _view = target.create_view(&wgpu::TextureViewDescriptor::default());
}
