// native/libvexart/src/ffi/composite.rs
// Composite target management, layer operations, image filtering, and readback FFI exports.

use vexart_core::wire::{BridgeImageTransformInstance, BridgeLayerBatchItem};
use vexart_core::{FrameStats, ImageId, TargetId};
use crate::ffi::panic::{ERR_INVALID_ARG, OK};
use crate::ffi::{fail, status, with_context};
use crate::ffi_guard;

/// Write the new image handle to `out` on success and map the result to a status.
///
/// # Safety
/// `out` must be valid for writes.
unsafe fn emit_image(out: *mut u64, result: vexart_core::Result<ImageId>) -> i32 {
    match result {
        Ok(image) => {
            *out = image.raw();
            OK
        }
        Err(error) => fail(error),
    }
}

/// Create an offscreen RGBA8 render target. Returns handle in `*out_target`.
/// (REQ-2B-001)
///
/// # Safety
/// `out_target` must be a valid mutable pointer.
#[no_mangle]
pub unsafe extern "C" fn vexart_composite_target_create(
    _ctx: u64,
    width: u32,
    height: u32,
    out_target: *mut u64,
) -> i32 {
    ffi_guard!({
        if out_target.is_null() {
            return ERR_INVALID_ARG;
        }
        match with_context(|ctx| ctx.create_target(width, height)) {
            Ok(target) => {
                *out_target = target.raw();
                OK
            }
            Err(error) => fail(error),
        }
    })
}

/// Destroy an offscreen render target and release GPU memory.
/// (REQ-2B-001)
#[no_mangle]
pub extern "C" fn vexart_composite_target_destroy(_ctx: u64, target: u64) -> i32 {
    ffi_guard!({ status(with_context(|ctx| ctx.destroy_target(TargetId(target)))) })
}

/// Drop every texture held by the texture pool.
///
/// Pooled textures are keyed by size, so after the viewport changes the ones sized for the
/// superseded viewport can never be reused; the pool's frame TTL only advances on present, so
/// without this call they stay resident while the app is idle. The caller (the target manager)
/// invokes it once the frame that replaced the viewport-sized targets has released everything
/// it is going to release.
#[no_mangle]
pub extern "C" fn vexart_composite_pool_clear(_ctx: u64) -> i32 {
    ffi_guard!({ status(with_context(|ctx| ctx.clear_texture_pool())) })
}

/// Begin a render layer on the target. `load_mode=0` clears to `clear_rgba`.
/// (REQ-2B-002)
#[no_mangle]
pub extern "C" fn vexart_composite_target_begin_layer(
    _ctx: u64,
    target: u64,
    load_mode: u32,
    clear_rgba: u32,
) -> i32 {
    ffi_guard!({
        status(with_context(|ctx| ctx.begin_layer(TargetId(target), load_mode, clear_rgba)))
    })
}

/// End the active render layer and submit GPU work.
/// (REQ-2B-002)
#[no_mangle]
pub extern "C" fn vexart_composite_target_end_layer(_ctx: u64, target: u64) -> i32 {
    ffi_guard!({ status(with_context(|ctx| ctx.end_layer(TargetId(target)))) })
}

/// Set hardware scissor rectangle on an offscreen render target.
#[no_mangle]
pub extern "C" fn vexart_composite_target_set_scissor(
    _ctx: u64,
    target: u64,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
) -> i32 {
    ffi_guard!({
        status(with_context(|ctx| ctx.set_scissor(TargetId(target), x, y, width, height)))
    })
}

/// Reset/clear hardware scissor rectangle on an offscreen render target.
#[no_mangle]
pub extern "C" fn vexart_composite_target_reset_scissor(_ctx: u64, target: u64) -> i32 {
    ffi_guard!({ status(with_context(|ctx| ctx.reset_scissor(TargetId(target)))) })
}

/// Composite an image onto a target at (x,y,w,h) with the given z-order.
/// (REQ-2B-003)
#[no_mangle]
pub extern "C" fn vexart_composite_render_image_layer(
    _ctx: u64,
    target: u64,
    image: u64,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    z: u32,
    clear_rgba: u32,
) -> i32 {
    ffi_guard!({
        status(with_context(|ctx| {
            ctx.render_image_layer(TargetId(target), ImageId(image), x, y, w, h, z, clear_rgba)
        }))
    })
}

/// Composite an image onto a target using an explicit transformed quad + opacity.
///
/// # Safety
/// `params_ptr` must point to a packed `BridgeImageTransformInstance` buffer (48 bytes).
#[no_mangle]
pub unsafe extern "C" fn vexart_composite_render_image_transform_layer(
    _ctx: u64,
    target: u64,
    image: u64,
    params_ptr: *const u8,
    clear_rgba: u32,
) -> i32 {
    ffi_guard!({
        if params_ptr.is_null() {
            return ERR_INVALID_ARG;
        }
        let params = std::slice::from_raw_parts(
            params_ptr,
            std::mem::size_of::<BridgeImageTransformInstance>(),
        );
        status(with_context(|ctx| {
            ctx.render_image_transform_layer(TargetId(target), ImageId(image), params, clear_rgba)
        }))
    })
}

/// Composite one retained source target onto another using only transform/opacity params.
///
/// # Safety
/// `params_ptr` must point to a packed `BridgeImageTransformInstance` buffer (48 bytes).
#[no_mangle]
pub unsafe extern "C" fn vexart_composite_update_uniform(
    _ctx: u64,
    target: u64,
    source_target: u64,
    params_ptr: *const u8,
    clear_rgba: u32,
) -> i32 {
    ffi_guard!({
        if params_ptr.is_null() {
            return ERR_INVALID_ARG;
        }
        let params = std::slice::from_raw_parts(
            params_ptr,
            std::mem::size_of::<BridgeImageTransformInstance>(),
        );
        status(with_context(|ctx| {
            ctx.update_uniform(TargetId(target), TargetId(source_target), params, clear_rgba)
        }))
    })
}

/// Composite a batch of layer items onto a target in a single render pass.
/// Each item is 56 bytes: `source_target: u64` (8 bytes) + `BridgeImageTransformInstance` (48 bytes).
///
/// # Safety
/// `items_ptr` must point to `count` consecutive `BridgeLayerBatchItem` structs (56 bytes each).
#[no_mangle]
pub unsafe extern "C" fn vexart_composite_layers_batch(
    _ctx: u64,
    target: u64,
    items_ptr: *const u8,
    count: u32,
) -> i32 {
    ffi_guard!({
        if count == 0 {
            return OK;
        }
        if items_ptr.is_null() {
            return ERR_INVALID_ARG;
        }
        let items: &[BridgeLayerBatchItem] =
            std::slice::from_raw_parts(items_ptr as *const BridgeLayerBatchItem, count as usize);
        status(with_context(|ctx| ctx.composite_layers(TargetId(target), items)))
    })
}

/// Extract a rectangular region from a target into a new image handle.
/// (REQ-2B-004)
///
/// # Safety
/// `out_image` must be a valid mutable pointer.
#[no_mangle]
pub unsafe extern "C" fn vexart_composite_copy_region_to_image(
    _ctx: u64,
    target: u64,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    out_image: *mut u64,
) -> i32 {
    ffi_guard!({
        if out_image.is_null() {
            return ERR_INVALID_ARG;
        }
        emit_image(
            out_image,
            with_context(|ctx| ctx.copy_region_to_image(TargetId(target), x, y, w, h)),
        )
    })
}

/// Apply backdrop blur + 7-op color filter chain to an image, returning new image handle.
/// `params_ptr` = 8 × f32: blur, brightness, contrast, saturate, grayscale, invert, sepia, hue_rotate_deg.
/// (REQ-2B-006)
///
/// # Safety
/// `params_ptr` must be valid for `params_len` bytes; `out_image` must be valid.
#[no_mangle]
pub unsafe extern "C" fn vexart_composite_image_filter_backdrop(
    _ctx: u64,
    image: u64,
    params_ptr: *const u8,
    params_len: u32,
    out_image: *mut u64,
) -> i32 {
    ffi_guard!({
        if out_image.is_null() {
            return ERR_INVALID_ARG;
        }
        if params_ptr.is_null() || params_len < 32 {
            return ERR_INVALID_ARG;
        }
        let params: [f32; 8] = std::ptr::read_unaligned(params_ptr as *const [f32; 8]);
        let result = with_context(|ctx| ctx.filter_backdrop(ImageId(image), &params));
        if result.is_err() {
            *out_image = 0;
        }
        emit_image(out_image, result)
    })
}

/// Apply rounded-rect SDF mask to an image, returning new image handle.
/// `rect_ptr` = 6 × f32: radius_uniform, tl, tr, br, bl, mode.
/// (REQ-2B-006)
///
/// # Safety
/// `rect_ptr` must be valid for 24 bytes; `out_image` must be valid.
#[no_mangle]
pub unsafe extern "C" fn vexart_composite_image_mask_rounded_rect(
    _ctx: u64,
    image: u64,
    rect_ptr: *const u8,
    out_image: *mut u64,
) -> i32 {
    ffi_guard!({
        if out_image.is_null() || rect_ptr.is_null() {
            return ERR_INVALID_ARG;
        }
        let rect: [f32; 6] = std::ptr::read_unaligned(rect_ptr as *const [f32; 6]);
        emit_image(
            out_image,
            with_context(|ctx| ctx.mask_rounded_rect(ImageId(image), &rect)),
        )
    })
}

/// Apply a rounded-rect SDF mask with an explicit source-box region.
/// `rect_ptr` = 10 × f32: six radius/mode values followed by mask_x, mask_y,
/// mask_w, mask_h in output NDC. This internal companion keeps radius
/// geometry in the original image box when the source has been cropped.
///
/// # Safety
/// `rect_ptr` must be valid for 40 bytes; `out_image` must be valid.
#[no_mangle]
pub unsafe extern "C" fn vexart_composite_image_mask_rounded_rect_region(
    _ctx: u64,
    image: u64,
    rect_ptr: *const u8,
    out_image: *mut u64,
) -> i32 {
    ffi_guard!({
        if out_image.is_null() || rect_ptr.is_null() {
            return ERR_INVALID_ARG;
        }
        let rect: [f32; 10] = std::ptr::read_unaligned(rect_ptr as *const [f32; 10]);
        emit_image(
            out_image,
            with_context(|ctx| ctx.mask_rounded_rect_region(ImageId(image), &rect)),
        )
    })
}

/// Blocking GPU→CPU readback of full target.
///
/// # Safety
/// `dst` must be valid for `dst_cap` bytes if non-null.
#[no_mangle]
pub unsafe extern "C" fn vexart_composite_readback_rgba(
    _ctx: u64,
    target: u64,
    dst: *mut u8,
    dst_cap: u32,
    stats_out: *mut FrameStats,
) -> i32 {
    ffi_guard!({
        if target == 0 || dst.is_null() {
            return ERR_INVALID_ARG;
        }
        let dst = std::slice::from_raw_parts_mut(dst, dst_cap as usize);
        match with_context(|ctx| ctx.readback_rgba(TargetId(target), dst)) {
            Ok(stats) => {
                if !stats_out.is_null() {
                    *stats_out = stats;
                }
                OK
            }
            Err(error) => fail(error),
        }
    })
}

/// Fused clipped-region composite (see `composite::composite_render_clipped_region`).
/// Consumes `src` on success: it returns to the texture pool when `dest`'s layer ends.
///
/// # Safety
/// `params_ptr` must point to 6 packed u32: dest_x, dest_y, w, h, src_x, src_y.
#[no_mangle]
pub unsafe extern "C" fn vexart_composite_render_clipped_region(
    _ctx: u64,
    dest: u64,
    src: u64,
    params_ptr: *const u32,
) -> i32 {
    ffi_guard!({
        if params_ptr.is_null() {
            return ERR_INVALID_ARG;
        }
        let params = std::ptr::read_unaligned(params_ptr as *const [u32; 6]);
        status(with_context(|ctx| {
            ctx.render_clipped_region(TargetId(dest), TargetId(src), &params)
        }))
    })
}

/// One-time self-test gating the `shape_rect` clip-chain emulation (cmd_kind 22).
/// Writes 1 to `*out_exact` when the emulation is byte-identical to the legacy
/// offscreen chain on this GPU for every (colour, alpha) pair, else 0.
///
/// # Safety
/// `out_exact` must be a valid mutable pointer to a u32.
#[no_mangle]
pub unsafe extern "C" fn vexart_composite_clip_emulation_selftest(_ctx: u64, out_exact: *mut u32) -> i32 {
    ffi_guard!({
        if out_exact.is_null() {
            return ERR_INVALID_ARG;
        }
        match with_context(|ctx| ctx.clip_emulation_exact()) {
            Ok(exact) => {
                *out_exact = u32::from(exact);
                OK
            }
            Err(error) => fail(error),
        }
    })
}
