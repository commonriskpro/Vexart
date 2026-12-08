// native/libvexart/src/ffi/paint.rs
// Paint dispatch, image upload/remove, and batched text rendering FFI exports.

use vexart_core::{FrameStats, ImageId, TargetId};
use crate::ffi::error::set_last_error;
use crate::ffi::panic::{ERR_INVALID_ARG, OK};
use crate::ffi::{fail, status, with_context};
use crate::ffi_guard;

/// Execute paint graph from packed buffer. Phase 2 stub.
///
/// # Safety
/// `graph_ptr` must be valid for `graph_len` bytes; `stats_out` must be valid if non-null.
#[no_mangle]
pub unsafe extern "C" fn vexart_paint_dispatch(
    _ctx: u64,
    target: u64,
    graph_ptr: *const u8,
    graph_len: u32,
    stats_out: *mut FrameStats,
) -> i32 {
    ffi_guard!({
        let graph = if graph_ptr.is_null() || graph_len == 0 {
            &[][..]
        } else {
            std::slice::from_raw_parts(graph_ptr, graph_len as usize)
        };
        match with_context(|ctx| ctx.dispatch(TargetId::from_raw(target), graph)) {
            Ok(done) => {
                if done.truncated {
                    set_last_error("paint_dispatch: graph buffer truncated, partial commands skipped");
                }
                if !stats_out.is_null() {
                    *stats_out = done.stats;
                }
                OK
            }
            Err(error) => fail(error),
        }
    })
}

/// RGBA/BGRA → GPU texture; returns handle in `out_image`.
/// Per design §5.3, task 5a.17.
///
/// # Safety
/// `image_ptr` must be valid for `image_len` bytes; `out_image` must be valid if non-null.
#[no_mangle]
pub unsafe extern "C" fn vexart_paint_upload_image(
    _ctx: u64,
    image_ptr: *const u8,
    image_len: u32,
    width: u32,
    height: u32,
    _format: u32,
    out_image: *mut u64,
) -> i32 {
    ffi_guard!({
        if out_image.is_null() {
            return ERR_INVALID_ARG;
        }
        if image_ptr.is_null() || image_len == 0 || width == 0 || height == 0 {
            return ERR_INVALID_ARG;
        }
        let rgba = std::slice::from_raw_parts(image_ptr, image_len as usize);
        match with_context(|ctx| ctx.upload_image(rgba, width, height)) {
            Ok(image) => {
                *out_image = image.raw();
                OK
            }
            Err(error) => {
                *out_image = 0;
                fail(error)
            }
        }
    })
}

/// Free GPU texture. Per design §5.3, task 5a.17.
#[no_mangle]
pub extern "C" fn vexart_paint_remove_image(_ctx: u64, image: u64) -> i32 {
    ffi_guard!({ status(with_context(|ctx| ctx.remove_image(ImageId::from_raw(image)))) })
}

/// Render a batch of text items using the MSDF pipeline.
///
/// # Safety
/// All pointer args must be valid for their respective lengths.
#[no_mangle]
pub unsafe extern "C" fn vexart_font_render_batch(
    _ctx_handle: u64,
    target_handle: u64,
    batch_ptr: *const u8,
    batch_len: u32,
    stats_out: *mut u32,
) -> i32 {
    ffi_guard!({
        if !stats_out.is_null() {
            *stats_out = 0;
        }
        if batch_ptr.is_null() || batch_len < 16 {
            return ERR_INVALID_ARG;
        }
        let batch = std::slice::from_raw_parts(batch_ptr, batch_len as usize);
        match with_context(|ctx| ctx.render_text_batch_bytes(TargetId::from_raw(target_handle), batch)) {
            Ok(glyphs) => {
                if !stats_out.is_null() {
                    *stats_out = glyphs;
                }
                OK
            }
            Err(error) => fail(error),
        }
    })
}
