// native/vexart-core/src/composite/region.rs
// Recompositing part of a retained target: reset scissored rectangles to transparent and
// draw the layers over them again (partial emission, see `kitty::partial`).

use crate::composite::damage::PixelRect;
use crate::composite::target;
use crate::composite::BridgeLayerBatchItem;
use crate::error::{Error, Result};
use crate::paint::instances::BridgeImageTransformInstance;
use crate::paint::PaintContext;

/// The quad that resets a rectangle: the whole target, drawn through a pipeline that replaces
/// instead of blending, which the scissor cuts down to the rectangle (a render pass's own
/// `LoadOp::Clear` ignores the scissor).
const CLEAR_QUAD: BridgeImageTransformInstance = BridgeImageTransformInstance {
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

/// Redo every rectangle of `rects` on the target's active layer in one render pass: for each, the
/// rectangle is reset to transparent and `layers` are drawn again inside it, both through that
/// rectangle's scissor. The result is the same as resetting and recompositing the rectangles
/// one at a time, without a render pass (and so a load and a store of the whole target) per
/// step. Rectangles may overlap: the later one clears and redraws the shared
/// pixels, which come out the same.
///
/// The target needs an active layer (`begin_layer`); rectangles outside the target are skipped.
pub(crate) fn recompose_rects(
    pctx: &mut PaintContext,
    target: u64,
    rects: &[PixelRect],
    layers: &[BridgeLayerBatchItem],
) -> Result<()> {
    if target == 0 {
        return Err(Error::invalid("target handle must be non-zero"));
    }
    let (tw, th) = match pctx.targets.get(target) {
        Some(rec) if rec.active_layer.is_some() => (rec.width, rec.height),
        Some(_) => return Err(Error::invalid("region recompose needs an active layer")),
        None => return Err(Error::InvalidHandle),
    };
    let scissors: Vec<[u32; 4]> =
        rects.iter().filter_map(|rect| target::clamp_scissor([rect.x, rect.y, rect.w, rect.h], tw, th)).collect();
    if scissors.is_empty() {
        return Ok(());
    }
    // Instance 0 is the clearing quad, instances 1.. are the layers.
    let mut instances = Vec::with_capacity(layers.len() + 1);
    instances.push(CLEAR_QUAD);
    let mut bind_groups: Vec<*const wgpu::BindGroup> = Vec::with_capacity(layers.len());
    for item in layers {
        if item.source_target == 0 {
            return Err(Error::invalid("layer source target must be non-zero"));
        }
        let source = pctx.targets.get_mut(item.source_target).ok_or(Error::InvalidHandle)?;
        let group = source.ensure_sample_bind_group(
            &pctx.wgpu.device,
            &pctx.wgpu.image_bind_group_layout,
            &pctx.wgpu.cached_sampler,
        );
        bind_groups.push(group as *const wgpu::BindGroup);
        instances.push(item.instance);
    }
    let instance_bytes = bytemuck::cast_slice::<BridgeImageTransformInstance, u8>(&instances);
    let offset = pctx.alloc_vertex_space(instance_bytes.len());
    pctx.stage_upload(offset, instance_bytes);

    let PaintContext { targets, recorder, wgpu, fallback_bind_group, vertex_buffer, .. } = pctx;
    let dest = targets.get_mut(target).ok_or(Error::InvalidHandle)?;
    // The source targets' bind groups are cached in their own records and a layer never samples
    // its destination, so the pointers stay valid while this pass is recorded.
    let mut pass = dest.begin_pass(recorder, &wgpu.device, "vexart-region-recompose-pass", wgpu::LoadOp::Load);
    pass.set_vertex_buffer(0, vertex_buffer.slice(offset as u64..(offset + instance_bytes.len()) as u64));
    for [sx, sy, sw, sh] in scissors {
        pass.set_scissor_rect(sx, sy, sw, sh);
        pass.set_pipeline(wgpu.pipelines.image_transform_replace());
        pass.set_bind_group(0, &*fallback_bind_group, &[]);
        pass.draw(0..6, 0..1);
        pass.set_pipeline(wgpu.pipelines.image_transform_premultiplied());
        for (i, &group) in bind_groups.iter().enumerate() {
            // SAFETY: points at a bind group cached in a source target's record (see above).
            pass.set_bind_group(0, unsafe { &*group }, &[]);
            pass.draw(0..6, (i as u32 + 1)..(i as u32 + 2));
        }
    }
    Ok(())
}
