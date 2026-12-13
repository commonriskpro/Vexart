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

/// Destroy an offscreen target, releasing GPU memory.
pub(crate) fn target_destroy(pctx: &mut PaintContext, handle: u64) -> Result<()> {
    if handle == 0 {
        return Err(Error::invalid("target handle must be non-zero"));
    }
    if let Some(rec) = pctx.targets.remove(handle) {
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

/// Begin a layer on a target: create CommandEncoder for subsequent dispatch calls.
pub(crate) fn target_begin_layer(
    pctx: &mut PaintContext,
    handle: u64,
    load: LoadMode,
) -> Result<()> {
    if handle == 0 {
        return Err(Error::invalid("target handle must be non-zero"));
    }
    // Extract device pointer before borrowing pctx.targets.
    // SAFETY: pctx.wgpu.device is stable; the raw pointer is valid for this call.
    let device_ptr: *const wgpu::Device = &pctx.wgpu.device as *const wgpu::Device;
    pctx.targets
        .begin_layer(unsafe { &*device_ptr }, handle, load)
}

/// End a layer: submit the encoder to the queue and return the target to rested state.
pub(crate) fn target_end_layer(pctx: &mut PaintContext, handle: u64) -> Result<()> {
    if handle == 0 {
        return Err(Error::invalid("target handle must be non-zero"));
    }
    // Extract queue pointer before borrowing pctx.targets.
    // SAFETY: pctx.wgpu.queue is stable; the raw pointer is valid for this call.
    let queue_ptr: *const wgpu::Queue = &pctx.wgpu.queue as *const wgpu::Queue;
    let res = pctx.targets.end_layer(unsafe { &*queue_ptr }, handle).map(|ended| {
        let current_frame = pctx.frame;
        for rec in ended.retained {
            let (texture, view, width, height) = rec.into_texture_and_view();
            pctx.texture_pool
                .release(texture, view, width, height, current_frame);
        }
        // The submission samples the atlases of the backdrop sets it drew: a release that
        // asked to wait for it completes now.
        for set in ended.backdrop_sets {
            crate::composite::backdrop::layer_ended(pctx, set);
        }
    });
    pctx.on_frame_complete();
    res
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
    let rec = pctx.targets.get_mut(target).ok_or(Error::InvalidHandle)?;
    rec.set_scissor(x, y, width, height);
    Ok(())
}

/// Reset/clear hardware scissor rectangle on an offscreen render target.
pub(crate) fn target_reset_scissor(pctx: &mut PaintContext, target: u64) -> Result<()> {
    if target == 0 {
        return Err(Error::invalid("target handle must be non-zero"));
    }
    let rec = pctx.targets.get_mut(target).ok_or(Error::InvalidHandle)?;
    rec.clear_scissor();
    Ok(())
}

