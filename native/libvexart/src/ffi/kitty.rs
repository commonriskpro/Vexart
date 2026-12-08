// native/libvexart/src/ffi/kitty.rs
// Kitty graphics protocol transport, SHM buffers, and frame emission FFI exports.

use vexart_core::{Error, NativePresentationStats, PlaceholderParams, ShmHandle, TargetId};
use crate::ffi::panic::{ERR_INVALID_ARG, OK};
use crate::ffi::{fail, status, with_context};
use crate::ffi_guard;

/// Run `emit` with a working copy of the caller's stats struct (zeroed when the caller
/// passed null), then copy it back, so fields an emitter leaves alone keep the caller's
/// values exactly as when the emitters wrote through the pointer.
///
/// # Safety
/// `stats_out` must be null or valid for reads and writes.
unsafe fn with_stats<R>(
    stats_out: *mut NativePresentationStats,
    emit: impl FnOnce(&mut NativePresentationStats) -> R,
) -> R {
    let mut stats = if stats_out.is_null() {
        NativePresentationStats::default()
    } else {
        *stats_out
    };
    let result = emit(&mut stats);
    if !stats_out.is_null() {
        *stats_out = stats;
    }
    result
}

/// Emit a complete frame with native presentation stats.
///
/// Writes timing and byte-count stats to `*stats_out`.
/// Pass null for `stats_out` if stats are not needed.
///
/// # Safety
/// `stats_out` must be a valid mutable pointer to `NativePresentationStats` or null.
/// Phase 2b — native presentation path.
#[no_mangle]
pub unsafe extern "C" fn vexart_kitty_emit_frame_with_stats(
    _ctx: u64,
    target: u64,
    image_id: u32,
    stats_out: *mut NativePresentationStats,
) -> i32 {
    ffi_guard!({
        status(with_stats(stats_out, |stats| {
            with_context(|ctx| ctx.emit_frame(TargetId(target), image_id, stats))
        }))
    })
}

/// Emit a regular Kitty SHM frame and transfer its lifetime to the caller.
/// # Safety
/// out_handle must be writable; stats_out must be writable when non-null.
#[no_mangle]
pub unsafe extern "C" fn vexart_kitty_emit_frame_shm_owned(
    _ctx: u64,
    target: u64,
    image_id: u32,
    out_handle: *mut u64,
    stats_out: *mut NativePresentationStats,
) -> i32 {
    ffi_guard!({
        if out_handle.is_null() || image_id == 0 {
            return ERR_INVALID_ARG;
        }
        *out_handle = 0;
        let emitted = with_stats(stats_out, |stats| {
            with_context(|ctx| ctx.emit_frame_shm_owned(TargetId(target), image_id, stats))
        });
        match emitted {
            Ok(handle) => {
                *out_handle = handle.raw();
                OK
            }
            Err(error) => fail(error),
        }
    })
}

/// Emit a complete frame using the fixed POSIX SHM ring buffer with backpressure.
/// # Safety
/// stats_out must be writable when non-null.
#[no_mangle]
pub unsafe extern "C" fn vexart_kitty_emit_frame_shm_ring(
    _ctx: u64,
    target: u64,
    image_id: u32,
    stats_out: *mut NativePresentationStats,
) -> i32 {
    ffi_guard!({
        status(with_stats(stats_out, |stats| {
            with_context(|ctx| ctx.emit_frame_shm_ring(TargetId(target), image_id, stats))
        }))
    })
}

/// Delete a Kitty image by ID natively.
///
/// # Safety
/// `stats_out` must be valid if non-null.
/// Phase 2b — native layer deletion.
#[no_mangle]
pub unsafe extern "C" fn vexart_kitty_delete_layer(
    _ctx: u64,
    image_id: u32,
    stats_out: *mut NativePresentationStats,
) -> i32 {
    ffi_guard!({
        status(with_stats(stats_out, |stats| {
            with_context(|ctx| ctx.delete_layer(image_id, stats))
        }))
    })
}

/// Select the Kitty transport mode for this context.
///
/// `mode`: 0=direct (base64 inline), 2=shm (POSIX shared memory).
/// Default is direct (0). The mode belongs to the context.
/// (REQ-2B-102)
#[no_mangle]
pub extern "C" fn vexart_kitty_set_transport(_ctx: u64, mode: u32) -> i32 {
    ffi_guard!({ status(with_context(|ctx| ctx.set_transport_mode(mode))) })
}

/// POSIX SHM prepare (shm_open + ftruncate + mmap + memcpy + munmap). Phase 2 Slice 2.
///
/// # Safety
/// All pointer args must be valid for their respective lengths.
#[no_mangle]
pub unsafe extern "C" fn vexart_kitty_shm_prepare(
    name_ptr: *const u8,
    name_len: u32,
    data_ptr: *const u8,
    data_len: u32,
    mode: u32,
    out_handle: *mut u64,
) -> i32 {
    ffi_guard!({
        let invalid = name_ptr.is_null()
            || name_len == 0
            || data_ptr.is_null()
            || data_len == 0
            || out_handle.is_null();
        if invalid {
            return fail(Error::InvalidArg("invalid arguments: null or zero-length pointer".into()));
        }
        let name = std::slice::from_raw_parts(name_ptr, name_len as usize);
        let data = std::slice::from_raw_parts(data_ptr, data_len as usize);
        match with_context(|ctx| ctx.shm_prepare(name, data, mode)) {
            Ok(handle) => {
                *out_handle = handle.raw();
                OK
            }
            Err(error) => fail(error),
        }
    })
}

/// POSIX SHM release (close + optional shm_unlink). Phase 2 Slice 2.
#[no_mangle]
pub extern "C" fn vexart_kitty_shm_release(handle: u64, unlink_flag: u32) -> i32 {
    ffi_guard!({
        status(with_context(|ctx| ctx.shm_release(ShmHandle(handle), unlink_flag != 0)))
    })
}

/// Read the five packed placeholder parameters, or `None` for a null pointer or a wrong byte length.
///
/// # Safety
/// A non-null `params` must point to `params_len` readable bytes.
unsafe fn placeholder_params<'a>(params: *const u32, params_len: u32) -> Option<&'a [u32; 5]> {
    let expected = (PlaceholderParams::WORDS * std::mem::size_of::<u32>()) as u32;
    if params.is_null() || params_len != expected {
        return None;
    }
    // SAFETY: non-null, exactly 20 bytes, as the FFI contract requires.
    Some(&*(params as *const [u32; 5]))
}

/// Emit a full target through tmux using a native POSIX-SHM Kitty upload.
/// `params_len` is measured in bytes and must be 20 (`image_id`,
/// `placement_id`, `cols`, `rows`, `emit_grid`).
///
/// # Safety
/// `params` must point to 20 readable bytes, `out_handle` must be writable,
/// and `stats_out` must be writable when non-null.
#[no_mangle]
pub unsafe extern "C" fn vexart_kitty_emit_placeholder_shm_frame(
    ctx: u64,
    target: u64,
    params: *const u32,
    params_len: u32,
    out_handle: *mut u64,
    stats_out: *mut NativePresentationStats,
) -> i32 {
    let _ = ctx;
    let rc = ffi_guard!({
        if !out_handle.is_null() {
            // SAFETY: a non-null output pointer is required to be writable by
            // this FFI contract.
            *out_handle = 0;
        }
        if out_handle.is_null() {
            return fail(Error::InvalidArg("placeholder SHM output handle pointer is null".into()));
        }
        let parsed = match PlaceholderParams::from_words(placeholder_params(params, params_len)) {
            Ok(parsed) => parsed,
            Err(error) => return fail(error),
        };
        let emitted = with_stats(stats_out, |stats| {
            with_context(|ctx| ctx.emit_placeholder_shm_frame(TargetId(target), &parsed, stats))
        });
        match emitted {
            Ok(handle) => {
                *out_handle = handle.raw();
                OK
            }
            Err(error) => fail(error),
        }
    });
    if rc != OK && !out_handle.is_null() {
        // SAFETY: the pointer was checked above and remains part of the FFI
        // contract on every non-null error path.
        *out_handle = 0;
    }
    rc
}

/// Emit a full target through tmux using the fixed POSIX SHM ring buffer with backpressure.
/// # Safety
/// params must point to 20 readable bytes, stats_out must be writable when non-null.
#[no_mangle]
pub unsafe extern "C" fn vexart_kitty_emit_placeholder_shm_ring(
    ctx: u64,
    target: u64,
    params: *const u32,
    params_len: u32,
    stats_out: *mut NativePresentationStats,
) -> i32 {
    let _ = ctx;
    ffi_guard!({
        let parsed = match PlaceholderParams::from_words(placeholder_params(params, params_len)) {
            Ok(parsed) => parsed,
            Err(error) => return fail(error),
        };
        status(with_stats(stats_out, |stats| {
            with_context(|ctx| ctx.emit_placeholder_shm_ring(TargetId(target), &parsed, stats))
        }))
    })
}

/// FFI entry point for deleting an owned tmux placeholder image.
#[no_mangle]
pub extern "C" fn vexart_kitty_delete_placeholder(ctx: u64, image_id: u32) -> i32 {
    let _ = ctx;
    ffi_guard!({ status(with_context(|ctx| ctx.delete_placeholder(image_id))) })
}

/// Report whether the terminal has unlinked a native Kitty SHM object.
#[no_mangle]
pub extern "C" fn vexart_kitty_shm_is_consumed(handle: u64) -> i32 {
    ffi_guard!({
        match with_context(|ctx| ctx.shm_is_consumed(ShmHandle(handle))) {
            Ok(consumed) => i32::from(consumed),
            Err(error) => fail(error),
        }
    })
}

/// Report whether all slots in the fixed SHM ring buffer are drained.
#[no_mangle]
pub extern "C" fn vexart_kitty_shm_is_drained() -> i32 {
    ffi_guard!({ i32::from(with_context(|ctx| ctx.shm_ring_is_drained())) })
}

/// Unlink all active Kitty SHM objects and close their descriptors.
#[no_mangle]
pub extern "C" fn vexart_kitty_shm_cleanup_all() -> i32 {
    ffi_guard!({
        with_context(|ctx| ctx.cleanup_shm());
        OK
    })
}
