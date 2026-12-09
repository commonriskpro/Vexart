// native/vexart-core/src/composite/region.rs
// Recompositing part of a retained target: reset a scissored rectangle to transparent and
// draw the layers over it again (partial emission, see `kitty::partial`).

use crate::composite::target;
use crate::error::{Error, Result};
use crate::paint::instances::BridgeImageTransformInstance;
use crate::paint::PaintContext;

/// Overwrite the target's current scissor rectangle with transparent black `(0, 0, 0, 0)`.
///
/// A render pass's `LoadOp::Clear` ignores the scissor, so the rectangle is cleared by
/// drawing a full-target quad of the transparent fallback texture through a pipeline that
/// replaces instead of blending; the scissor limits the write to the rectangle. The result
/// is exactly what clearing the whole target and then drawing nothing there would leave.
///
/// The target needs an active layer (`begin_layer`).
pub(crate) fn clear_region(pctx: &mut PaintContext, target: u64) -> Result<()> {
    if target == 0 {
        return Err(Error::invalid("target handle must be non-zero"));
    }
    let (tw, th, scissor) = match pctx.targets.get(target) {
        Some(rec) => match rec.active_layer.as_ref() {
            Some(layer) => (rec.width, rec.height, layer.scissor.or(rec.scissor)),
            None => return Err(Error::invalid("region clear needs an active layer")),
        },
        None => return Err(Error::InvalidHandle),
    };
    let Some([sx, sy, sw, sh]) = scissor.and_then(|rect| target::clamp_scissor(rect, tw, th)) else {
        // No scissor means "the whole target", which is a plain clear's job, not this one's.
        return match scissor {
            None => Err(Error::invalid("region clear needs a scissor rectangle")),
            Some(_) => Ok(()), // the rectangle lies outside the target: nothing to clear
        };
    };
    let instance = BridgeImageTransformInstance {
        p0x: -1.0,
        p0y: 1.0,
        p1x: 1.0,
        p1y: 1.0,
        p2x: -1.0,
        p2y: -1.0,
        p3x: 1.0,
        p3y: -1.0,
        opacity: 1.0,
        fit_x: 0.0,
        fit_y: 0.0,
        radius: 0.0,
    };
    let instance_bytes = bytemuck::bytes_of(&instance);
    let offset = pctx.alloc_vertex_space(instance_bytes.len());
    pctx.wgpu.queue.write_buffer(&pctx.vertex_buffer, offset as u64, instance_bytes);

    let rec_ptr: *mut target::TargetRecord = pctx.targets.get_mut(target).ok_or(Error::InvalidHandle)?;
    // SAFETY: `view` and `active_layer` are disjoint fields of the same record, which the
    // registry keeps alive and in place for the duration of this call.
    let view_ref: &wgpu::TextureView = unsafe { &(*rec_ptr).view };
    let layer = unsafe { (*rec_ptr).active_layer.as_mut().expect("checked above") };
    let load = layer.take_first_load_op();
    layer.finish_pass();
    let mut pass = layer.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("vexart-region-clear-pass"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: view_ref,
            resolve_target: None,
            ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
            depth_slice: None,
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(pctx.wgpu.pipelines.image_transform_replace());
    pass.set_vertex_buffer(0, pctx.vertex_buffer.slice(offset as u64..(offset + instance_bytes.len()) as u64));
    pass.set_bind_group(0, &pctx.fallback_bind_group, &[]);
    pass.set_scissor_rect(sx, sy, sw, sh);
    pass.draw(0..6, 0..1);
    Ok(())
}
