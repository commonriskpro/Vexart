// native/vexart-core/src/composite/clip_selftest.rs
// One-time GPU self-test that gates the `shape_rect` clip-chain emulation
// (cmd_kind 22, `fs_emul`). It renders every (colour, alpha) pair through both
// the real legacy chain and the emulation over random destinations and returns
// true only when every byte matches. On a GPU whose blender rounds differently
// the emulation stays disabled and clipped ops use the fused composite.

use crate::composite::{
    composite_render_image_layer, composite_render_image_transform_layer, copy_region_to_image,
    target_begin_layer, target_create, target_destroy, target_end_layer,
};
use crate::paint::instances::{BridgeImageTransformInstance, BridgeShapeRectInstance};
use crate::paint::pipelines::Variant;
use crate::paint::{Color, LoadMode, PaintContext};

const SIDE: u32 = 256;

fn next(state: &mut u64) -> u32 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    (*state >> 16) as u32
}

fn pixel_instances() -> Vec<BridgeShapeRectInstance> {
    let step = 2.0 / SIDE as f32;
    let mut out = Vec::with_capacity((SIDE * SIDE) as usize);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let c = x as u8;
            let channels = [c, c.wrapping_mul(7).wrapping_add(61), 255 - c];
            out.push(BridgeShapeRectInstance {
                x: (x as f32 / SIDE as f32) * 2.0 - 1.0,
                y: 1.0 - (y as f32 / SIDE as f32) * 2.0,
                w: step,
                h: -step,
                fill_r: channels[0] as f32 / 255.0,
                fill_g: channels[1] as f32 / 255.0,
                fill_b: channels[2] as f32 / 255.0,
                fill_a: y as f32 / 255.0,
                has_fill: 1.0,
                size_x: 1.0,
                size_y: 1.0,
                ..Default::default()
            });
        }
    }
    out
}

fn draw_pixels(
    pctx: &PaintContext,
    view: &wgpu::TextureView,
    pipeline: &wgpu::RenderPipeline,
    instances: &wgpu::Buffer,
    load: wgpu::LoadOp<wgpu::Color>,
) {
    let mut encoder = pctx.wgpu.device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("vexart-clip-selftest-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                resolve_target: None,
                ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
                depth_slice: None,
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(pipeline);
        pass.set_vertex_buffer(0, instances.slice(..));
        pass.draw(0..6, 0..SIDE * SIDE);
    }
    pctx.wgpu.queue.submit(std::iter::once(encoder.finish()));
}

fn read_texture(pctx: &PaintContext, texture: &wgpu::Texture) -> Option<Vec<u8>> {
    let bpr = SIDE * 4; // 256 * 4 is already 256-byte aligned
    let buf = pctx.wgpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("vexart-clip-selftest-readback"),
        size: (bpr * SIDE) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = pctx.wgpu.device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo { texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        wgpu::TexelCopyBufferInfo { buffer: &buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(bpr), rows_per_image: Some(SIDE) } },
        wgpu::Extent3d { width: SIDE, height: SIDE, depth_or_array_layers: 1 },
    );
    pctx.wgpu.queue.submit(std::iter::once(enc.finish()));
    let slice = buf.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    let _ = pctx.wgpu.device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv().ok()?.ok()?;
    let data = slice.get_mapped_range().unwrap().to_vec();
    buf.unmap();
    Some(data)
}

fn write_texture(pctx: &PaintContext, texture: &wgpu::Texture, data: &[u8]) {
    pctx.wgpu.queue.write_texture(
        wgpu::TexelCopyTextureInfo { texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        data,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(SIDE * 4), rows_per_image: Some(SIDE) },
        wgpu::Extent3d { width: SIDE, height: SIDE, depth_or_array_layers: 1 },
    );
}

/// Returns true when the `shape_rect` emulation is byte-identical to the
/// legacy offscreen chain on this GPU for every (colour, alpha) pair.
pub(crate) fn clip_chain_emulation_exact(pctx: &mut PaintContext) -> bool {
    use wgpu::util::DeviceExt;
    let instances = pixel_instances();
    let buffer = pctx.wgpu.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("vexart-clip-selftest-instances"),
        contents: bytemuck::cast_slice(&instances),
        usage: wgpu::BufferUsages::VERTEX,
    });
    let (Ok(src), Ok(crop), Ok(dest_ref), Ok(dest_emul)) = (
        target_create(pctx, SIDE, SIDE),
        target_create(pctx, SIDE, SIDE),
        target_create(pctx, SIDE, SIDE),
        target_create(pctx, SIDE, SIDE),
    ) else {
        return false;
    };
    let exact = (|| {
        // Legacy chain input: every pair painted through the plain pipeline onto transparent.
        // The self-test draws and reads with encoders of its own, outside the frame: before each
        // one, what the frame recorded is submitted, so the two stay in order.
        pctx.submit_recorded();
        let src_view = &pctx.targets.get(src)?.view;
        draw_pixels(pctx, src_view, &pctx.wgpu.pipelines.shape_rect(Variant::Interpolated), &buffer, wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT));
        let i1 = copy_region_to_image(pctx, src, 0, 0, SIDE, SIDE).ok()?;
        target_begin_layer(pctx, crop, LoadMode::Clear(Color::TRANSPARENT)).ok()?;
        composite_render_image_layer(pctx, crop, i1, 0.0, 0.0, SIDE as f32, SIDE as f32, 0, Color::TRANSPARENT).ok()?;
        target_end_layer(pctx, crop).ok()?;
        let i2 = copy_region_to_image(pctx, crop, 0, 0, SIDE, SIDE).ok()?;
        let quad = BridgeImageTransformInstance {
            p0x: -1.0, p0y: 1.0, p1x: 1.0, p1y: 1.0, p2x: -1.0, p2y: -1.0, p3x: 1.0, p3y: -1.0,
            opacity: 1.0, ..Default::default()
        };
        let mut seed = 0x9E3779B97F4A7C15u64;
        let mut all_equal = true;
        for _ in 0..2 {
            let dst: Vec<u8> = (0..SIDE * SIDE * 4).map(|_| next(&mut seed) as u8).collect();
            write_texture(pctx, &pctx.targets.get(dest_ref)?.texture, &dst);
            write_texture(pctx, &pctx.targets.get(dest_emul)?.texture, &dst);
            target_begin_layer(pctx, dest_ref, LoadMode::Load).ok()?;
            composite_render_image_transform_layer(pctx, dest_ref, i2, &quad, Color::TRANSPARENT).ok()?;
            target_end_layer(pctx, dest_ref).ok()?;
            pctx.submit_recorded();
            let emul_view = &pctx.targets.get(dest_emul)?.view;
            draw_pixels(pctx, emul_view, &pctx.wgpu.pipelines.shape_rect_emul(Variant::Interpolated), &buffer, wgpu::LoadOp::Load);
            let a = read_texture(pctx, &pctx.targets.get(dest_ref)?.texture)?;
            let b = read_texture(pctx, &pctx.targets.get(dest_emul)?.texture)?;
            all_equal &= a == b;
        }
        pctx.images.remove(&i1);
        pctx.images.remove(&i2);
        Some(all_equal)
    })()
    .unwrap_or(false);
    for t in [src, crop, dest_ref, dest_emul] {
        let _ = target_destroy(pctx, t);
    }
    pctx.submit_recorded();
    exact
}
