// native/libvexart/src/ffi/context.rs
// Version, context lifecycle, and last error FFI exports.

use std::sync::atomic::{AtomicUsize, Ordering};

use crate::ffi::panic::{ERR_INVALID_ARG, OK};
use crate::ffi::{fail, with_context};
use crate::ffi_guard;

pub use super::error::{vexart_copy_last_error, vexart_get_last_error_length};

/// Atomic active context reference count across all active handles.
pub static CONTEXT_REF_COUNT: AtomicUsize = AtomicUsize::new(0);

/// Returns the Phase 2b version constant (0x00020B00).
/// TS mount path checks this against EXPECTED_BRIDGE_VERSION. Per design §12 rule 2.
/// Phase 2b Slice 1: target registry + compositing + real readback.
#[no_mangle]
pub extern "C" fn vexart_version() -> u32 {
    0x00020B00
}

/// Creates a Vexart rendering context.
///
/// The returned handle is an opaque identifier for API symmetry: every handle names the
/// one shared global `Context`, reference counted. The GPU is initialised eagerly so a
/// missing adapter fails here, not on the first frame.
///
/// # Safety
/// `out_ctx` must be a valid mutable pointer.
#[no_mangle]
pub unsafe extern "C" fn vexart_context_create(
    opts_ptr: *const u8,
    opts_len: u32,
    out_ctx: *mut u64,
) -> i32 {
    ffi_guard!({
        let _ = (opts_ptr, opts_len);
        if out_ctx.is_null() {
            return ERR_INVALID_ARG;
        }
        if let Err(error) = with_context(|ctx| ctx.ensure_gpu()) {
            return fail(error);
        }
        CONTEXT_REF_COUNT.fetch_add(1, Ordering::SeqCst);
        *out_ctx = 1;
        OK
    })
}

/// Releases a Vexart rendering context.
///
/// When the last reference goes, the shared `Context` is reset: GPU drained, atlas and
/// counters reset, SHM segments unlinked, frame caches cleared, zlib workers joined (see
/// `Context::reset` for the order).
#[no_mangle]
pub extern "C" fn vexart_context_destroy(ctx: u64) -> i32 {
    ffi_guard!({
        let _ = ctx;
        let count_after = CONTEXT_REF_COUNT
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |count| {
                Some(count.saturating_sub(1))
            })
            .map(|prev| prev.saturating_sub(1))
            .unwrap_or(0);

        if count_after > 0 {
            return OK;
        }

        with_context(|ctx| ctx.reset());
        OK
    })
}
