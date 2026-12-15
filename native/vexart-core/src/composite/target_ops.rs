// native/vexart-core/src/composite/target_ops.rs
// Target lifecycle and layer/scissor operations.

use crate::error::{Error, Result};
use crate::paint::{LoadMode, PaintContext};

/// Create an offscreen target in the registry and return its handle.
pub(crate) fn target_create(pctx: &mut PaintContext, width: u32, height: u32) -> Result<u64> {
    if width == 0 || height == 0 {
        return Err(Error::invalid("target size must be non-zero"));
    }

    let max_dim = pctx.wgpu.device.limits().max_texture_dimension_2d;
    if width > max_dim || height > max_dim {
        return Err(Error::invalid("target exceeds the maximum texture dimension"));
    }

    let current_frame = pctx.frame;
    let (texture, view) = pctx
        .texture_pool
        .acquire(&pctx.wgpu.device, width, height, current_frame);

    let mut handle = 0u64;
    let rec = pctx
        .targets
        .create_with_texture(width, height, texture, view, &mut handle)
        .ok_or_else(|| Error::invalid("target row size overflows the copy alignment"))?;
    pctx.targets.insert(handle, rec);
    Ok(handle)
}

/// Create a view of a rectangle of `parent` and return its handle. See `Context::create_target_view`.
pub(crate) fn target_create_view(pctx: &mut PaintContext, parent: u64, rect: [u32; 4]) -> Result<u64> {
    if parent == 0 {
        return Err(Error::invalid("target handle must be non-zero"));
    }
    pctx.targets.create_view(parent, rect)
}

/// Destroy an offscreen target, releasing GPU memory; for a view, forget the view (the parent's
/// texture is untouched). The views of a destroyed target go with it.
pub(crate) fn target_destroy(pctx: &mut PaintContext, handle: u64) -> Result<()> {
    if handle == 0 {
        return Err(Error::invalid("target handle must be non-zero"));
    }
    if pctx.targets.remove_view(handle) {
        return Ok(());
    }
    if let Some(rec) = pctx.targets.remove(handle) {
        // A pass of the frame that draws into the target ends before its texture goes to the pool.
        pctx.recorder.close_pass_of(handle);
        let (texture, view, width, height) = rec.into_texture_and_view();
        let current_frame = pctx.frame;
        pctx.texture_pool.release(
            texture,
            view,
            width,
            height,
            current_frame,
        );
        pctx.shrink_regional_pool();
        Ok(())
    } else {
        Err(Error::InvalidHandle)
    }
}

/// Begin a layer on a target: its draws are recorded into the frame's encoder until the layer ends.
pub(crate) fn target_begin_layer(
    pctx: &mut PaintContext,
    handle: u64,
    load: LoadMode,
) -> Result<()> {
    if handle == 0 {
        return Err(Error::invalid("target handle must be non-zero"));
    }
    pctx.targets.begin_layer(handle, load)
}

/// End a layer and return the target to rested state. The layer's work stays recorded in the
/// frame's encoder, which is submitted once, when the frame is presented (`submit_recorded`).
pub(crate) fn target_end_layer(pctx: &mut PaintContext, handle: u64) -> Result<()> {
    if handle == 0 {
        return Err(Error::invalid("target handle must be non-zero"));
    }
    let PaintContext { targets, recorder, wgpu, .. } = pctx;
    let ended = targets.end_layer(recorder, &wgpu.device, handle)?;
    let current_frame = pctx.frame;
    for rec in ended.retained {
        let (texture, view, width, height) = rec.into_texture_and_view();
        pctx.texture_pool
            .release(texture, view, width, height, current_frame);
    }
    // The passes recorded for the layer sampled the atlases of the backdrop sets it drew: a
    // release that asked to wait for the layer completes now.
    for set in ended.backdrop_sets {
        crate::composite::backdrop::layer_ended(pctx, set);
    }
    Ok(())
}

/// Set hardware scissor rectangle on an offscreen render target.
pub(crate) fn target_set_scissor(
    pctx: &mut PaintContext,
    target: u64,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
) -> Result<()> {
    if target == 0 {
        return Err(Error::invalid("target handle must be non-zero"));
    }
    if let Some(scissor) = pctx.targets.view_scissor_mut(target) {
        *scissor = Some([x, y, width, height]);
        return Ok(());
    }
    let rec = pctx.targets.get_mut(target).ok_or(Error::InvalidHandle)?;
    rec.set_scissor(x, y, width, height);
    Ok(())
}

/// Reset/clear hardware scissor rectangle on an offscreen render target.
pub(crate) fn target_reset_scissor(pctx: &mut PaintContext, target: u64) -> Result<()> {
    if target == 0 {
        return Err(Error::invalid("target handle must be non-zero"));
    }
    if let Some(scissor) = pctx.targets.view_scissor_mut(target) {
        *scissor = None;
        return Ok(());
    }
    let rec = pctx.targets.get_mut(target).ok_or(Error::InvalidHandle)?;
    rec.clear_scissor();
    Ok(())
}

