// native/libvexart/src/lib.rs
// libvexart: the C ABI (`vexart_*` exports) that the TypeScript engine loads through
// bun:ffi. This crate is only the shim: it parses raw arguments, locks one global
// `vexart_core::Context`, calls a method on it, and maps the `Result` to the `i32` code
// plus thread-local last-error message. All engine code lives in `vexart-core`.

pub mod ffi;

use std::sync::{Mutex, MutexGuard};

pub use ffi::panic::{
    ERR_GPU_DEVICE_LOST, ERR_INVALID_ARG, ERR_INVALID_HANDLE, ERR_OUT_OF_BUDGET, OK,
};
pub use ffi::{composite::*, context::*, font::*, kitty::*, paint::*, resource::*};

/// Lock a mutex, recovering from poison instead of panicking.
/// If a previous panic poisoned the mutex, the guard is recovered
/// so the renderer can continue operating instead of permanently failing.
pub(crate) fn lock_or_recover<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
