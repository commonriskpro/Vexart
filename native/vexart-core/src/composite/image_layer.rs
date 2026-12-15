// native/vexart-core/src/composite/image_layer.rs
// Image layer rendering and affine quad transforms.

use crate::composite::target;
use crate::error::{Error, Result};
use crate::paint::instances::{BridgeImageInstance, BridgeImageTransformInstance};
use crate::composite::ops::ClippedRegion;
use crate::paint::pipelines::Variant;
use crate::paint::{Color, PaintContext};
use bytemuck::bytes_of;

/// Binary item layout for batched layer composition (56 bytes: 8-byte source target handle + 48-byte instance).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct BridgeLayerBatchItem {
    pub source_target: u64,
    pub instance: BridgeImageTransformInstance,
}

/// Draw `instances` of the bound quad pipeline in `pass`, inside `scissor` (cut to the target)
/// when one is set. A scissor that leaves nothing draws nothing.
fn draw_in_scissor(pass: &mut wgpu::RenderPass<'_>, scissor: Option<[u32; 4]>, size: (u32, u32), instances: std::ops::Range<u32>) {
    match scissor {
        Some(s) => {
            if let Some([sx, sy, sw, sh]) = target::clamp_scissor(s, size.0, size.1) {
                pass.set_scissor_rect(sx, sy, sw, sh);
                pass.draw(0..6, instances);
            }
        }
        None => pass.draw(0..6, instances),
    }
}

/// The size and effective scissor of `target`: the open layer's, else the target's own.
fn target_size_and_scissor(pctx: &PaintContext, target: u64) -> Result<((u32, u32), Option<[u32; 4]>)> {
    let rec = pctx.targets.get(target).ok_or(Error::InvalidHandle)?;
    Ok(((rec.width, rec.height), rec.active_layer.as_ref().and_then(|l| l.scissor).or(rec.scissor)))
}

/// Composite a source image onto a target at the given position.
/// The image is rendered using the image pipeline (cmd_kind=9).
/// x, y, w, h are pixel coordinates within the target.
pub(crate) fn composite_render_image_layer(
    pctx: &mut PaintContext,
    target: u64,
    image: u64,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    _z: u32,
    clear: Color,
) -> Result<()> {
    if target == 0 {
        return Err(Error::invalid("target handle must be non-zero"));
    }
    let (size, scissor) = target_size_and_scissor(pctx, target)?;
    let (tw, th) = (size.0 as f32, size.1 as f32);

    // Convert pixel coords to NDC for the image instance.
    // NDC: x in [-1,1], y in [-1,1] (Y flipped).
    let ndc_x = (x / tw) * 2.0 - 1.0;
    let ndc_y = 1.0 - (y / th) * 2.0;
    let ndc_w = (w / tw) * 2.0;
    let ndc_h = (h / th) * 2.0;

    let instance = BridgeImageInstance {
        x: ndc_x,
        y: ndc_y, // top-left corner in NDC
        w: ndc_w,
        h: -ndc_h,
        opacity: 1.0,
        _pad0: 0.0,
        _pad1: 0.0,
        _pad2: 0.0,
    };
    let instance_bytes = bytes_of(&instance);
    let offset = pctx.alloc_vertex_space(instance_bytes.len());
    pctx.stage_upload(offset, instance_bytes);

    // The source image's bind group (the transparent fallback when it is missing).
    let PaintContext { targets, recorder, wgpu, images, fallback_bind_group, vertex_buffer, .. } = pctx;
    let bind_group = images.get(&image).map_or(&*fallback_bind_group, |img| &img.bind_group);
    let rec = targets.get_mut(target).ok_or(Error::InvalidHandle)?;
    let mut pass = rec.begin_pass(recorder, &wgpu.device, "vexart-composite-pass", wgpu::LoadOp::Clear(clear.to_wgpu()));
    pass.set_pipeline(wgpu.pipelines.image(Variant::Interpolated));
    pass.set_vertex_buffer(0, vertex_buffer.slice(offset as u64..(offset + instance_bytes.len()) as u64));
    pass.set_bind_group(0, bind_group, &[]);
    draw_in_scissor(&mut pass, scissor, size, 0..1);
    Ok(())
}

/// Composite a source image onto a target using an explicit transformed quad + opacity.
/// The image is rendered using the image-transform pipeline (cmd_kind=10 equivalent),
/// but with the real source image bind group instead of the fallback dummy texture.
pub(crate) fn composite_render_image_transform_layer(
    pctx: &mut PaintContext,
    target: u64,
    image: u64,
    instance: &BridgeImageTransformInstance,
    clear: Color,
) -> Result<()> {
    if target == 0 {
        return Err(Error::invalid("target handle must be non-zero"));
    }
    if let Some(frame) = pctx.targets.frame(target).filter(|frame| frame.is_view) {
        return render_image_transform_into_view(pctx, frame, image, instance);
    }
    let (size, scissor) = target_size_and_scissor(pctx, target)?;
    let instance_bytes = bytes_of(instance);
    let offset = pctx.alloc_vertex_space(instance_bytes.len());
    pctx.stage_upload(offset, instance_bytes);

    let PaintContext { targets, recorder, wgpu, images, fallback_bind_group, vertex_buffer, .. } = pctx;
    let bind_group = images.get(&image).map_or(&*fallback_bind_group, |img| &img.bind_group);
    let rec = targets.get_mut(target).ok_or(Error::InvalidHandle)?;
    let mut pass = rec.begin_pass(recorder, &wgpu.device, "vexart-composite-transform-pass", wgpu::LoadOp::Clear(clear.to_wgpu()));
    pass.set_pipeline(wgpu.pipelines.image_transform(Variant::Interpolated));
    pass.set_vertex_buffer(0, vertex_buffer.slice(offset as u64..(offset + instance_bytes.len()) as u64));
    pass.set_bind_group(0, bind_group, &[]);
    draw_in_scissor(&mut pass, scissor, size, 0..1);
    Ok(())
}

/// `composite_render_image_transform_layer` into a view: the quad is in the view's clip space, the
/// draw goes into the open layer's shared pass (the view has no pass of its own, and a pass of its
/// own would close the one its neighbours share) under the view's scissor.
fn render_image_transform_into_view(
    pctx: &mut PaintContext,
    frame: target::Frame,
    image: u64,
    instance: &BridgeImageTransformInstance,
) -> Result<()> {
    if pctx.targets.get(frame.owner).is_none_or(|rec| rec.active_layer.is_none()) {
        return Err(Error::invalid("a view is drawn while its parent has an open layer: the parent has none"));
    }
    let instance_bytes = bytes_of(instance);
    let offset = pctx.alloc_vertex_space(instance_bytes.len());
    pctx.stage_upload(offset, instance_bytes);

    let PaintContext { targets, recorder, wgpu, images, fallback_bind_group, vertex_buffer, .. } = pctx;
    let bind_group = images.get(&image).map_or(&*fallback_bind_group, |img| &img.bind_group);
    let rec = targets.get_mut(frame.owner).ok_or(Error::InvalidHandle)?;
    let extent = (rec.width, rec.height);
    let Some(layer) = rec.active_layer.as_mut() else { return Err(Error::InvalidHandle) };
    let pass = recorder.shared_pass(&wgpu.device, frame.owner, &rec.view, extent, &frame, || layer.take_first_load_op());
    // A scissor that leaves nothing draws nothing.
    if let Some([sx, sy, sw, sh]) = frame.baseline() {
        pass.set_scissor_rect(sx, sy, sw, sh);
        pass.set_pipeline(wgpu.pipelines.image_transform(Variant::Exact));
        pass.set_vertex_buffer(0, vertex_buffer.slice(offset as u64..(offset + instance_bytes.len()) as u64));
        pass.set_bind_group(0, bind_group, &[]);
        pass.draw(0..6, 0..1);
    }
    Ok(())
}

/// Composite a retained source target onto another target using an explicit transformed quad + opacity.
/// This is the retained compositor-path uniform update primitive for transform/opacity-only frames.
pub(crate) fn composite_update_uniform(
    pctx: &mut PaintContext,
    target: u64,
    source_target: u64,
    instance: &BridgeImageTransformInstance,
    clear: Color,
) -> Result<()> {
    if target == 0 || source_target == 0 {
        return Err(Error::invalid("target handles must be non-zero"));
    }
    if pctx.targets.get(target).is_none() {
        return Err(Error::InvalidHandle);
    }
    let instance_bytes = bytes_of(instance);
    let offset = pctx.alloc_vertex_space(instance_bytes.len());
    pctx.stage_upload(offset, instance_bytes);

    let PaintContext { targets, recorder, wgpu, vertex_buffer, .. } = pctx;
    let bind_group = targets
        .get_mut(source_target)
        .ok_or(Error::InvalidHandle)?
        .ensure_sample_bind_group(&wgpu.device, &wgpu.image_bind_group_layout, &wgpu.cached_sampler)
        .clone();
    let rec = targets.get_mut(target).ok_or(Error::InvalidHandle)?;
    let mut pass = rec.begin_pass(recorder, &wgpu.device, "vexart-composite-uniform-pass", wgpu::LoadOp::Clear(clear.to_wgpu()));
    // The source is another render target, whose RGB is already premultiplied by alpha. Use the
    // matching blend factors so this retained-compositor path does not premultiply it twice.
    pass.set_pipeline(wgpu.pipelines.image_transform_premultiplied());
    pass.set_vertex_buffer(0, vertex_buffer.slice(offset as u64..(offset + instance_bytes.len()) as u64));
    pass.set_bind_group(0, &bind_group, &[]);
    pass.draw(0..6, 0..1);
    Ok(())
}

/// Composite a batch of layers onto a target in a single render pass.
/// Loads the `image_transform_premultiplied` pipeline once, uploads all vertex instances
/// in a single slice, and draws each layer with its cached bind group.
pub(crate) fn composite_layers_batch(
    pctx: &mut PaintContext,
    target: u64,
    items: &[BridgeLayerBatchItem],
) -> Result<()> {
    if target == 0 {
        return Err(Error::invalid("target handle must be non-zero"));
    }
    if items.is_empty() {
        return Ok(());
    }
    let (size, scissor) = target_size_and_scissor(pctx, target)?;

    // Ensure sample bind groups for all source targets and collect them.
    let mut bind_groups = Vec::with_capacity(items.len());
    let mut instances = Vec::with_capacity(items.len());
    for item in items {
        if item.source_target == 0 {
            return Err(Error::invalid("layer source target must be non-zero"));
        }
        let source_rec = pctx.targets.get_mut(item.source_target).ok_or(Error::InvalidHandle)?;
        let bg = source_rec.ensure_sample_bind_group(
            &pctx.wgpu.device,
            &pctx.wgpu.image_bind_group_layout,
            &pctx.wgpu.cached_sampler,
        );
        bind_groups.push(bg.clone());
        instances.push(item.instance);
    }

    let instance_bytes = bytemuck::cast_slice::<BridgeImageTransformInstance, u8>(&instances);
    let offset = pctx.alloc_vertex_space(instance_bytes.len());
    pctx.stage_upload(offset, instance_bytes);

    let PaintContext { targets, recorder, wgpu, vertex_buffer, .. } = pctx;
    let rec = targets.get_mut(target).ok_or(Error::InvalidHandle)?;
    // A target without a layer composes over what it holds.
    let mut pass = rec.begin_pass(recorder, &wgpu.device, "vexart-composite-layers-batch-pass", wgpu::LoadOp::Load);
    pass.set_pipeline(wgpu.pipelines.image_transform_premultiplied());
    pass.set_vertex_buffer(0, vertex_buffer.slice(offset as u64..(offset + instance_bytes.len()) as u64));
    let window = match scissor {
        Some(s) => target::clamp_scissor(s, size.0, size.1),
        None => Some([0, 0, size.0, size.1]),
    };
    if let Some([sx, sy, sw, sh]) = window {
        // An unscissored target keeps the pass's full-target default: only a scissor is set.
        if scissor.is_some() {
            pass.set_scissor_rect(sx, sy, sw, sh);
        }
        for (i, bind_group) in bind_groups.iter().enumerate() {
            pass.set_bind_group(0, bind_group, &[]);
            pass.draw(0..6, i as u32..(i as u32 + 1));
        }
    }
    Ok(())
}

/// Fused clipped-region composite.
///
/// `src` is a premultiplied target holding one op painted at its full size.
/// The window starting at (`src_x`,`src_y`) is blended onto `dest` at
/// (`dest_x`,`dest_y`) with size `w` x `h`, reproducing the 8-bit quantisation
/// steps of the legacy chain (copy to straight image, crop onto a transparent
/// target, copy again, straight-alpha composite) so the bytes are identical.
///
/// Ownership: on success `src` is CONSUMED. It moves into the destination
/// layer's `retained_sources` and returns to the texture pool when the layer ends
/// (`target_end_layer`), because the pass recorded here samples it. The caller must
/// not destroy `src` after OK; on error `src` is left untouched and still owned by
/// the caller.
pub(crate) fn composite_render_clipped_region(
    pctx: &mut PaintContext,
    dest: u64,
    src: u64,
    region: ClippedRegion,
) -> Result<()> {
    let ClippedRegion { dest_x, dest_y, w, h, src_x, src_y } = region;
    if dest == 0 || src == 0 || dest == src || w == 0 || h == 0 {
        return Err(Error::invalid("clipped region needs distinct non-zero targets and a non-empty size"));
    }
    let (size, scissor) = match pctx.targets.get(dest) {
        Some(r) if r.active_layer.is_some() => ((r.width, r.height), r.active_layer.as_ref().and_then(|l| l.scissor).or(r.scissor)),
        Some(_) => return Err(Error::invalid("clipped region destination has no active layer")),
        None => return Err(Error::InvalidHandle),
    };
    let (tw, th) = size;
    match pctx.targets.get(src) {
        Some(r) if r.active_layer.is_none() => {
            if src_x.saturating_add(w) > r.width || src_y.saturating_add(h) > r.height {
                return Err(Error::invalid("clipped region window lies outside the source target"));
            }
        }
        Some(_) => return Err(Error::invalid("clipped region source has an active layer")),
        None => return Err(Error::InvalidHandle),
    }
    let src_bind_group = {
        let rec = pctx.targets.get_mut(src).ok_or(Error::InvalidHandle)?;
        rec.ensure_sample_bind_group(
            &pctx.wgpu.device,
            &pctx.wgpu.image_bind_group_layout,
            &pctx.wgpu.cached_sampler,
        )
        .clone()
    };
    let instance = BridgeImageInstance {
        x: (dest_x as f32 / tw as f32) * 2.0 - 1.0,
        y: 1.0 - (dest_y as f32 / th as f32) * 2.0,
        w: (w as f32 / tw as f32) * 2.0,
        h: -((h as f32 / th as f32) * 2.0),
        // destination pixel -> source texel offset
        opacity: src_x as f32 - dest_x as f32,
        _pad0: src_y as f32 - dest_y as f32,
        _pad1: 0.0,
        _pad2: 0.0,
    };
    let instance_bytes = bytes_of(&instance);
    let offset = pctx.alloc_vertex_space(instance_bytes.len());
    pctx.stage_upload(offset, instance_bytes);

    {
        let PaintContext { targets, recorder, wgpu, vertex_buffer, .. } = &mut *pctx;
        let rec = targets.get_mut(dest).ok_or(Error::InvalidHandle)?;
        let mut pass = rec.begin_pass(recorder, &wgpu.device, "vexart-clip-fuse-pass", wgpu::LoadOp::Load);
        pass.set_pipeline(wgpu.pipelines.clip_fuse());
        pass.set_vertex_buffer(0, vertex_buffer.slice(offset as u64..(offset + instance_bytes.len()) as u64));
        pass.set_bind_group(0, &src_bind_group, &[]);
        draw_in_scissor(&mut pass, scissor, size, 0..1);
    }
    // Consume the source: the layer holds it until it ends.
    if let Some(record) = pctx.targets.remove(src) {
        if let Some(layer) = pctx
            .targets
            .get_mut(dest)
            .and_then(|r| r.active_layer.as_mut())
        {
            layer.retained_sources.push(record);
        }
    }
    Ok(())
}
