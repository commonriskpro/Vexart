// native/libvexart/src/ffi/mod.rs
// The C ABI: argument parsing and error mapping only. Every export parses its raw
// arguments into safe types, locks the one global `Context`, calls a `Context` method,
// and maps the `Result` to the existing `i32` code plus last-error message.

use std::sync::Mutex;

use vexart_core::{Context, Error, Result};

use crate::lock_or_recover;
use error::set_last_error;
use panic::OK;

pub mod composite;
pub mod context;
pub mod error;
pub mod font;
pub mod kitty;
pub mod paint;
pub mod panic;
pub mod resource;

/// The one `Context` the C ABI shares (created on first use). Every export that touches
/// native state takes this lock for the whole call, exactly as the former paint lock was
/// held; see the `vexart_core::Context` docs for the lock order beneath it.
static CONTEXT: Mutex<Option<Context>> = Mutex::new(None);

/// Run `f` on the global context.
pub(crate) fn with_context<R>(f: impl FnOnce(&mut Context) -> R) -> R {
    let mut guard = lock_or_recover(&CONTEXT);
    f(guard.get_or_insert_with(Context::without_gpu))
}

/// Record `error` as the thread's last error and return its C code.
pub(crate) fn fail(error: Error) -> i32 {
    // A GPU that cannot be initialised used to abort inside `ffi_guard!` as a panic; the
    // message keeps that shape so callers see the same text.
    let message = match &error {
        Error::GpuInit(message) => format!("panic: {message}"),
        other => other.to_string(),
    };
    set_last_error(message);
    error.code()
}

/// Map a unit result to a C status.
pub(crate) fn status(result: Result<()>) -> i32 {
    match result {
        Ok(()) => OK,
        Err(error) => fail(error),
    }
}
