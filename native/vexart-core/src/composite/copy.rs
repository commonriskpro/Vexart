// native/vexart-core/src/composite/copy.rs
// Region copy and GPU-to-CPU readback operations.

use crate::composite::readback;
use crate::error::{Error, Result};
use crate::paint::instances::ImageCopyInstance;
use crate::paint::PaintContext;
use bytemuck::bytes_of;

/// Copy a region from a target texture into a new image handle.
/// Creates a new GPU texture + view + bind group for the extracted region.
pub(crate) fn copy_region_to_image(
    pctx: &mut PaintContext,
    target: u64,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
) -> Result<u64> {
    if target == 0 || w == 0 || h == 0 {
        return Err(Error::invalid("region copy needs a non-zero target and size"));
    }

    let (tw, th) = {
        let rec = pctx.targets.get(target).ok_or(Error::InvalidHandle)?;
        (rec.width, rec.height)
    };

    // Clamp region to target bounds.
    let cx = x.min(tw);
    let cy = y.min(th);
    let cw = w.min(tw.saturating_sub(cx));
    let ch = h.min(th.saturating_sub(cy));

    if cw == 0 || ch == 0 {
        return Err(Error::invalid("region lies outside the target"));
    }

    let max_dim = pctx.wgpu.device.limits().max_texture_dimension_2d;
    if cw > max_dim || ch > max_dim {
        return Err(Error::invalid("region exceeds the maximum texture dimension"));
    }

    // Destination texture comes from the shared pool (exact-size key). The pass
    // below clears it to transparent and covers it with a full-NDC quad, so no
    // stale texel of a recycled texture is ever observable. When the image is
    // removed, `vexart_paint_remove_image` returns it to the pool.
    let current_frame = pctx.frame;
    let (dst_texture, dst_view) =
        pctx.texture_pool
            .acquire(&pctx.wgpu.device, cw, ch, current_frame);

    // Target render attachments use premultiplied storage after alpha
    // blending. Convert the cropped region back to straight RGBA before
    // registering it as an image: uploaded images use straight RGBA, and the
    // normal image compositor applies alpha exactly once.
    // The target's cached sample bind group (default view + cached sampler,
    // same layout) is reused instead of building a view and bind group per call.
    let source_bg_ptr: *const wgpu::BindGroup = {
        let rec = pctx.targets.get_mut(target).ok_or(Error::InvalidHandle)?;
        rec.ensure_sample_bind_group(
            &pctx.wgpu.device,
            &pctx.wgpu.image_bind_group_layout,
            &pctx.wgpu.cached_sampler,
        ) as *const wgpu::BindGroup
    };
    let instance = ImageCopyInstance {
        x: -1.0,
        y: 1.0,
        w: 2.0,
        h: -2.0,
        source_u0: cx as f32 / tw as f32,
        source_v0: cy as f32 / th as f32,
        source_u1: (cx + cw) as f32 / tw as f32,
        source_v1: (cy + ch) as f32 / th as f32,
    };
    let instance_bytes = bytes_of(&instance);
    let offset = pctx.alloc_vertex_space(instance_bytes.len());
    pctx.wgpu
        .queue
        .write_buffer(&pctx.vertex_buffer, offset as u64, instance_bytes);
    let mut encoder = pctx
        .wgpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("vexart-copy-region-encoder"),
        });

    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("vexart-region-copy-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &dst_view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
                depth_slice: None,
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&pctx.wgpu.pipelines.image_unpremultiply());
        pass.set_vertex_buffer(
            0,
            pctx.vertex_buffer
                .slice(offset as u64..(offset + instance_bytes.len()) as u64),
        );
        // SAFETY: the target record (and its cached bind group) is not mutated or
        // removed while this encoder is recorded.
        pass.set_bind_group(0, unsafe { &*source_bg_ptr }, &[]);
        pass.draw(0..6, 0..1);
    }

    pctx.wgpu.queue.submit(std::iter::once(encoder.finish()));

    // Create view + bind group and register as image.
    let view = dst_view;
    let bind_group = pctx
        .wgpu
        .device
        .create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vexart-region-bind-group"),
            layout: &pctx.wgpu.image_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&pctx.wgpu.cached_sampler),
                },
            ],
        });

    let handle = pctx.alloc_image_handle();
    pctx.images.insert(
        handle,
        crate::paint::ImageRecord {
            texture: dst_texture,
            view,
            bind_group,
            width: cw,
            height: ch,
            references: 1,
        },
    );

    Ok(handle)
}

/// Real full-target GPU→CPU readback. The stats describe the call: one compute dispatch
/// (`draw_calls`), the pixels read (`primitives`), the time until the GPU's result was
/// mapped (`gpu_time_us`, which includes waiting on work queued before it) and the whole
/// call including the copy into `dst` (`cpu_time_us`).
pub(crate) fn readback_rgba(pctx: &mut PaintContext, target: u64, dst: &mut [u8]) -> Result<crate::types::FrameStats> {
    let started = std::time::Instant::now();
    if target == 0 {
        return Err(Error::invalid("readback needs a non-zero target"));
    }
    let dst_cap = u32::try_from(dst.len()).unwrap_or(u32::MAX);
    let dst = dst.as_mut_ptr();

    let path = pctx.wgpu.readback_path;
    let rec = pctx.targets.get_mut(target).ok_or(Error::InvalidHandle)?;

    let needed = rec
        .width
        .checked_mul(rec.height)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| Error::invalid("readback size overflows"))?;

    if dst_cap < needed {
        return Err(Error::invalid("readback buffer is smaller than width*height*4"));
    }

    // Extract fields needed before the mutable borrow of pctx (for device/queue).
    let w = rec.width;
    let h = rec.height;
    rec.advance_staging_slot();
    let (storage_buf, staging_buf, bind_group) = rec
        .ensure_readback_buffers(&pctx.wgpu.device, &pctx.wgpu.pipelines.unpremultiply_bgl(), path)
        .ok_or_else(|| Error::invalid("readback buffers could not be allocated"))?;
    let storage_ptr: *const wgpu::Buffer = storage_buf;
    let readback_ptr: *const wgpu::Buffer = staging_buf;
    let bg_ptr: *const wgpu::BindGroup = bind_group;
    let pipeline_ptr: *const wgpu::ComputePipeline = pctx.wgpu.pipelines.unpremultiply_pack();

    // SAFETY: storage_ptr, readback_ptr, bg_ptr point into the TargetRecord in pctx.targets,
    // which is a stable heap allocation. pipeline_ptr points into pctx.wgpu.pipelines.
    // pctx.wgpu (device/queue) is a disjoint field.
    let mut gpu_us = 0u64;
    let dst_slice: &mut [u8] = unsafe { std::slice::from_raw_parts_mut(dst, dst_cap as usize) };
    let copied = readback::readback_full_with(
        &pctx.wgpu.device,
        &pctx.wgpu.queue,
        unsafe { &*pipeline_ptr },
        unsafe { &*bg_ptr },
        unsafe { &*storage_ptr },
        unsafe { &*readback_ptr },
        path,
        w,
        h,
        |mapped| {
            gpu_us = started.elapsed().as_micros() as u64;
            dst_slice[..needed as usize].copy_from_slice(&mapped[..needed as usize]);
        },
    );
    if copied.is_none() {
        return Err(Error::invalid("readback produced no pixels"));
    }
    Ok(crate::types::FrameStats {
        draw_calls: 1,
        primitives: w.saturating_mul(h),
        gpu_time_us: gpu_us,
        cpu_time_us: started.elapsed().as_micros() as u64,
    })
}

/// Real region GPU→CPU readback. No C export reaches it any more; the unit tests
/// keep the regional readback path exercised.
#[cfg(test)]
pub(crate) fn readback_region_rgba(
    pctx: &mut PaintContext,
    target: u64,
    rect: &[u8],
    dst: &mut [u8],
) -> Result<()> {
    if target == 0 {
        return Err(Error::invalid("readback needs a non-zero target"));
    }
    if rect.len() < 16 {
        return Err(Error::invalid("region rect needs 16 bytes"));
    }
    let dst_cap = u32::try_from(dst.len()).unwrap_or(u32::MAX);
    let dst = dst.as_mut_ptr();

    // Parse 4×u32 rect (x,y,w,h) from rect bytes.
    let rx = u32::from_le_bytes([rect[0], rect[1], rect[2], rect[3]]);
    let ry = u32::from_le_bytes([rect[4], rect[5], rect[6], rect[7]]);
    let rw = u32::from_le_bytes([rect[8], rect[9], rect[10], rect[11]]);
    let rh = u32::from_le_bytes([rect[12], rect[13], rect[14], rect[15]]);

    if rw == 0 || rh == 0 {
        return Err(Error::invalid("region has no area"));
    }

    let rec = pctx.targets.get(target).ok_or(Error::InvalidHandle)?;

    let tw = rec.width;
    let th = rec.height;

    let right = rx.checked_add(rw).ok_or_else(|| Error::invalid("region overflows"))?;
    let bottom = ry.checked_add(rh).ok_or_else(|| Error::invalid("region overflows"))?;
    if right > tw || bottom > th {
        return Err(Error::invalid("region lies outside the target"));
    }

    let needed = rw
        .checked_mul(rh)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| Error::invalid("readback size overflows"))?;
    if dst_cap < needed {
        return Err(Error::invalid("readback buffer is smaller than the region"));
    }

    let view_ptr: *const wgpu::TextureView = &rec.view;
    let pool = pctx.ensure_regional_pool() as *mut readback::RegionalReadbackPool;

    let written = readback::readback_region(
        unsafe { &mut *pool },
        &pctx.wgpu.device,
        &pctx.wgpu.queue,
        &pctx.wgpu.pipelines.unpremultiply_pack(),
        &pctx.wgpu.pipelines.unpremultiply_bgl(),
        // SAFETY: view_ptr points to rec.view in pctx.targets; device/queue/pool are disjoint fields.
        unsafe { &*view_ptr },
        tw,
        th,
        rx,
        ry,
        rw,
        rh,
        dst,
        dst_cap,
    );

    if written == 0 {
        Err(Error::invalid("readback produced no pixels"))
    } else {
        Ok(())
    }
}

