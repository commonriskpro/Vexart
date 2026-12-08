// native/libvexart/src/ffi/resource.rs
// Resource manager stats, budget control, and image asset lifecycle FFI exports.

use vexart_core::ImageId;
use crate::ffi::panic::{ERR_INVALID_ARG, OK};
use crate::ffi::{fail, status, with_context};
use crate::ffi_guard;

/// Retrieve current ResourceManager statistics as a JSON-encoded UTF-8 buffer.
///
/// The buffer is written to `out_ptr` (up to `out_cap` bytes).
/// `out_used` receives the number of bytes written (excluding NUL).
///
/// Returns:
///   OK (0)              — stats written successfully
///   ERR_INVALID_ARG (-9) — out_ptr is null or out_cap is 0
///
/// # Safety
/// `out_ptr` must be valid for `out_cap` bytes; `out_used` must be a valid mutable pointer.
///
/// (REQ-2B-704)
#[no_mangle]
pub unsafe extern "C" fn vexart_resource_get_stats(
    _ctx: u64,
    out_ptr: *mut u8,
    out_cap: u32,
    out_used: *mut u32,
) -> i32 {
    ffi_guard!({
        if out_ptr.is_null() || out_cap == 0 || out_used.is_null() {
            return ERR_INVALID_ARG;
        }
        let stats = match with_context(|ctx| ctx.resource_stats()) {
            Ok(stats) => stats,
            Err(error) => return fail(error),
        };
        let json = stats.to_json();
        let bytes = json.as_bytes();

        let write_len = bytes.len().min(out_cap as usize);
        let out_slice = std::slice::from_raw_parts_mut(out_ptr, write_len);
        out_slice.copy_from_slice(&bytes[..write_len]);
        *out_used = write_len as u32;
        OK
    })
}

/// Set the GPU memory budget.
#[no_mangle]
pub extern "C" fn vexart_resource_set_budget(_ctx: u64, budget_mb: u32) -> i32 {
    ffi_guard!({
        with_context(|ctx| ctx.set_budget_mb(budget_mb));
        OK
    })
}

/// Register or update a native image asset from decoded RGBA bytes.
///
/// # Safety
/// Every pointer must be valid for its length (`meta_ptr`: 8 bytes, width and height).
#[no_mangle]
pub unsafe extern "C" fn vexart_image_asset_register(
    _current_frame: u64,
    key_ptr: *const u8,
    key_len: u32,
    rgba_ptr: *const u8,
    rgba_len: u32,
    meta_ptr: *const u8,
    out_handle: *mut u64,
) -> i32 {
    ffi_guard!({
        if key_ptr.is_null()
            || key_len == 0
            || rgba_ptr.is_null()
            || rgba_len == 0
            || meta_ptr.is_null()
            || out_handle.is_null()
        {
            return ERR_INVALID_ARG;
        }
        let meta = std::slice::from_raw_parts(meta_ptr, 8);
        let width = u32::from_le_bytes(meta[0..4].try_into().unwrap_or([0; 4]));
        let height = u32::from_le_bytes(meta[4..8].try_into().unwrap_or([0; 4]));
        let rgba = std::slice::from_raw_parts(rgba_ptr, rgba_len as usize);

        match with_context(|ctx| ctx.register_image(rgba, width, height)) {
            Ok(image) => {
                *out_handle = image.raw();
                OK
            }
            Err(error) => {
                *out_handle = 0;
                fail(error)
            }
        }
    })
}

#[no_mangle]
pub extern "C" fn vexart_image_asset_touch(_current_frame: u64, handle: u64) -> i32 {
    ffi_guard!({ status(with_context(|ctx| ctx.touch_image(ImageId::from_raw(handle)))) })
}

/// Acquire an additional image owner; release it with vexart_image_asset_release.
#[no_mangle]
pub extern "C" fn vexart_image_asset_retain(handle: u64) -> i32 {
    ffi_guard!({ status(with_context(|ctx| ctx.retain_image(ImageId::from_raw(handle)))) })
}

#[no_mangle]
pub extern "C" fn vexart_image_asset_release(handle: u64) -> i32 {
    ffi_guard!({ status(with_context(|ctx| ctx.release_image(ImageId::from_raw(handle)))) })
}
