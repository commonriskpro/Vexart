// native/libvexart/src/ffi/composite.rs
// Composite target management, layer operations, image filtering, and readback FFI exports.

use vexart_core::{
    BackdropFilter, ClippedRegion, Color, CornerRadii, FrameStats, ImageId, ImageQuad, LayerQuad,
    LoadMode, Radii, Rect, RoundedMask, TargetId,
};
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
    ffi_guard!({ status(with_context(|ctx| ctx.destroy_target(TargetId::from_raw(target)))) })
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

/// Release the memory that only makes the next frame cheaper (pooled textures, readback buffers,
/// text-run cache, compression workers). For an application that has been idle; the next frame
/// rebuilds what it needs. See `Context::trim`.
#[no_mangle]
pub extern "C" fn vexart_context_trim(_ctx: u64) -> i32 {
    ffi_guard!({
        status(with_context(|ctx| {
            ctx.trim();
            Ok(())
        }))
    })
}

/// The wire encodes a layer's first-pass load as `0` = clear to the packed colour,
/// anything else = keep the contents.
fn load_mode_of(load_mode: u32, clear_rgba: u32) -> LoadMode {
    match load_mode {
        0 => LoadMode::Clear(Color::from_rgba_u32(clear_rgba)),
        _ => LoadMode::Load,
    }
}

/// View the caller's batch bytes as `LayerQuad`s: in place when they are 8-byte aligned (the
/// usual case), copied when they are not, rather than read through a misaligned reference.
fn layer_quads(bytes: &[u8]) -> std::borrow::Cow<'_, [LayerQuad]> {
    match bytemuck::try_cast_slice::<u8, LayerQuad>(bytes) {
        Ok(items) => std::borrow::Cow::Borrowed(items),
        Err(_) => std::borrow::Cow::Owned(bytemuck::pod_collect_to_vec::<u8, LayerQuad>(bytes)),
    }
}

/// The mask words are `radius_uniform, tl, tr, br, bl, mode`: mode below 0.5 applies the
/// uniform radius to every corner, anything else (NaN included) the four corner radii.
fn mask_radii(words: [f32; 6]) -> Radii {
    let [uniform, tl, tr, br, bl, mode] = words;
    if mode < 0.5 {
        return Radii::Uniform(uniform);
    }
    Radii::PerCorner(CornerRadii { tl, tr, br, bl })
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
        status(with_context(|ctx| ctx.begin_layer(TargetId::from_raw(target), load_mode_of(load_mode, clear_rgba))))
    })
}

/// End the active render layer and submit GPU work.
/// (REQ-2B-002)
#[no_mangle]
pub extern "C" fn vexart_composite_target_end_layer(_ctx: u64, target: u64) -> i32 {
    ffi_guard!({ status(with_context(|ctx| ctx.end_layer(TargetId::from_raw(target)))) })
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
        status(with_context(|ctx| ctx.set_scissor(TargetId::from_raw(target), x, y, width, height)))
    })
}

/// Reset/clear hardware scissor rectangle on an offscreen render target.
#[no_mangle]
pub extern "C" fn vexart_composite_target_reset_scissor(_ctx: u64, target: u64) -> i32 {
    ffi_guard!({ status(with_context(|ctx| ctx.reset_scissor(TargetId::from_raw(target)))) })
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
            ctx.render_image_layer(TargetId::from_raw(target), ImageId::from_raw(image), x, y, w, h, z, Color::from_rgba_u32(clear_rgba))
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
        let quad = std::ptr::read_unaligned(params_ptr as *const ImageQuad);
        status(with_context(|ctx| {
            ctx.render_image_transform_layer(
                TargetId::from_raw(target),
                ImageId::from_raw(image),
                &quad,
                Color::from_rgba_u32(clear_rgba),
            )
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
        let quad = std::ptr::read_unaligned(params_ptr as *const ImageQuad);
        status(with_context(|ctx| {
            ctx.update_uniform(
                TargetId::from_raw(target),
                TargetId::from_raw(source_target),
                &quad,
                Color::from_rgba_u32(clear_rgba),
            )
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
        let bytes = std::slice::from_raw_parts(
            items_ptr,
            count as usize * std::mem::size_of::<LayerQuad>(),
        );
        let items = layer_quads(bytes);
        status(with_context(|ctx| ctx.composite_layers(TargetId::from_raw(target), &items)))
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
            with_context(|ctx| ctx.copy_region_to_image(TargetId::from_raw(target), x, y, w, h)),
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
        let [blur, brightness, contrast, saturate, grayscale, invert, sepia, hue_rotate_deg] =
            std::ptr::read_unaligned(params_ptr as *const [f32; 8]);
        let filter = BackdropFilter {
            blur,
            brightness,
            contrast,
            saturate,
            grayscale,
            invert,
            sepia,
            hue_rotate_deg,
        };
        let result = with_context(|ctx| ctx.filter_backdrop(ImageId::from_raw(image), filter));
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
        let words: [f32; 6] = std::ptr::read_unaligned(rect_ptr as *const [f32; 6]);
        let mask = RoundedMask { radii: mask_radii(words), region: None };
        emit_image(
            out_image,
            with_context(|ctx| ctx.mask_rounded_rect(ImageId::from_raw(image), &mask)),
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
        let words: [f32; 10] = std::ptr::read_unaligned(rect_ptr as *const [f32; 10]);
        let mask = RoundedMask {
            radii: mask_radii([words[0], words[1], words[2], words[3], words[4], words[5]]),
            region: Some(Rect { x: words[6], y: words[7], w: words[8], h: words[9] }),
        };
        emit_image(
            out_image,
            with_context(|ctx| ctx.mask_rounded_rect(ImageId::from_raw(image), &mask)),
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
        match with_context(|ctx| ctx.readback_rgba(TargetId::from_raw(target), dst)) {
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
        let [dest_x, dest_y, w, h, src_x, src_y] =
            std::ptr::read_unaligned(params_ptr as *const [u32; 6]);
        let region = ClippedRegion { dest_x, dest_y, w, h, src_x, src_y };
        status(with_context(|ctx| {
            ctx.render_clipped_region(TargetId::from_raw(dest), TargetId::from_raw(src), region)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mask_words_select_uniform_or_per_corner_radii() {
        assert_eq!(mask_radii([8.0, 1.0, 2.0, 3.0, 4.0, 0.0]), Radii::Uniform(8.0));
        assert_eq!(mask_radii([8.0, 1.0, 2.0, 3.0, 4.0, 0.49]), Radii::Uniform(8.0));
        let corners = Radii::PerCorner(CornerRadii { tl: 1.0, tr: 2.0, br: 3.0, bl: 4.0 });
        assert_eq!(mask_radii([8.0, 1.0, 2.0, 3.0, 4.0, 1.0]), corners);
        // The shader branches on `mode < 0.5`, so NaN takes the per-corner side.
        assert_eq!(mask_radii([8.0, 1.0, 2.0, 3.0, 4.0, f32::NAN]), corners);
    }

    #[test]
    fn test_load_mode_word_zero_clears_and_anything_else_loads() {
        assert_eq!(load_mode_of(0, 0x10203040), LoadMode::Clear(Color::rgba(0x10, 0x20, 0x30, 0x40)));
        assert_eq!(load_mode_of(1, 0x10203040), LoadMode::Load);
        assert_eq!(load_mode_of(7, 0), LoadMode::Load);
    }

    #[test]
    fn test_layer_batches_are_viewed_in_place_when_aligned_and_copied_when_not() {
        let quads = [
            LayerQuad { source: TargetId::from_raw(3), quad: ImageQuad { opacity: 0.5, ..Default::default() } },
            LayerQuad { source: TargetId::from_raw(9), quad: ImageQuad { radius: 4.0, ..Default::default() } },
        ];
        let aligned: &[u8] = bytemuck::cast_slice(&quads);
        assert_eq!(aligned.len(), 112, "a layer item is 56 bytes on the wire");
        let view = layer_quads(aligned);
        assert!(matches!(view, std::borrow::Cow::Borrowed(_)));
        assert_eq!(&*view, &quads);

        // The same bytes one byte off an 8-byte boundary.
        let mut backing = vec![0u8; aligned.len() + 16];
        let start = (1..9).find(|at| (backing.as_ptr() as usize + at) % 8 != 0).unwrap();
        backing[start..start + aligned.len()].copy_from_slice(aligned);
        let view = layer_quads(&backing[start..start + aligned.len()]);
        assert!(matches!(view, std::borrow::Cow::Owned(_)));
        assert_eq!(&*view, &quads);
    }
}

/// Recompose the final `target` from `count` layer quads (56 bytes each, as
/// `vexart_composite_layers_batch`), redoing only the damaged rectangles when partial
/// emission is on. EXPERIMENTAL.
///
/// `rects_ptr` points to `rect_count` rectangles of four u32 (x, y, width, height) in the
/// target's pixels; `rect_count == u32::MAX` (or a null pointer) means the damage is
/// unknown and the whole target is recomposed. `*out_kind` (nullable) receives 0 for a full
/// recomposition, 1 for a damaged one, 2 when nothing needed to change.
///
/// # Safety
/// `items_ptr` and `rects_ptr` must be valid for their counts; `out_kind` null or writable.
#[no_mangle]
pub unsafe extern "C" fn vexart_composite_recompose(
    _ctx: u64,
    target: u64,
    items_ptr: *const u8,
    count: u32,
    rects_ptr: *const u32,
    rect_count: u32,
    out_kind: *mut u32,
) -> i32 {
    ffi_guard!({
        if count == 0 || items_ptr.is_null() {
            return ERR_INVALID_ARG;
        }
        let bytes = std::slice::from_raw_parts(items_ptr, count as usize * std::mem::size_of::<LayerQuad>());
        let items = layer_quads(bytes);
        let rects: Option<Vec<vexart_core::PixelRect>> = if rect_count == u32::MAX || (rect_count > 0 && rects_ptr.is_null()) {
            None
        } else {
            let words = if rect_count == 0 { &[][..] } else { std::slice::from_raw_parts(rects_ptr, rect_count as usize * 4) };
            Some(words.chunks_exact(4).map(|r| vexart_core::PixelRect::new(r[0], r[1], r[2], r[3])).collect())
        };
        match with_context(|ctx| ctx.recompose(TargetId::from_raw(target), &items, rects.as_deref())) {
            Ok(kind) => {
                if !out_kind.is_null() {
                    *out_kind = match kind {
                        vexart_core::Recomposed::Full => 0,
                        vexart_core::Recomposed::Damaged => 1,
                        vexart_core::Recomposed::Unchanged => 2,
                    };
                }
                OK
            }
            Err(error) => fail(error),
        }
    })
}
