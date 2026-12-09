// native/libvexart/src/ffi/mod.rs
// The C ABI: argument parsing and error mapping only. Every export parses its raw
// arguments into safe types, locks the one global `Context`, calls a `Context` method,
// and maps the `Result` to the existing `i32` code plus last-error message.

use std::sync::Mutex;

use vexart_core::{Context, ContextConfig, Error, Gpu, Result};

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
pub mod status;

/// The one `Context` the C ABI shares (created on first use). Every export that touches
/// native state takes this lock for the whole call, exactly as the former paint lock was
/// held; see the `vexart_core::Context` docs for the lock order beneath it.
static CONTEXT: Mutex<Option<Context>> = Mutex::new(None);

/// Run `f` on the global context.
pub(crate) fn with_context<R>(f: impl FnOnce(&mut Context) -> R) -> R {
    let mut guard = lock_or_recover(&CONTEXT);
    f(guard.get_or_insert_with(new_context))
}

/// The global context: GPU created by the first call that needs it (so a missing adapter
/// is reported by that call, not by whichever export happened to run first), stdout output,
/// direct transport and the default budget.
fn new_context() -> Context {
    let config = ContextConfig { gpu: Gpu::Lazy, ..ContextConfig::from_env() };
    Context::new(config).expect("a context with a lazy GPU cannot fail to build")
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
    status::code(&error)
}

/// Map a unit result to a C status.
pub(crate) fn status(result: Result<()>) -> i32 {
    match result {
        Ok(()) => OK,
        Err(error) => fail(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use error::{clear_last_error, vexart_copy_last_error, vexart_get_last_error_length};

    fn last_error() -> String {
        let len = vexart_get_last_error_length();
        let mut buf = vec![0u8; len as usize];
        let copied = vexart_copy_last_error(buf.as_mut_ptr(), len);
        String::from_utf8(buf[..copied as usize].to_vec()).unwrap()
    }

    #[test]
    fn test_fail_maps_each_error_to_its_code_and_message() {
        let cases = [
            (Error::InvalidArg("bad width".into()), status::ERR_INVALID_ARG, "bad width"),
            (Error::InvalidHandle, status::ERR_INVALID_HANDLE, "invalid handle"),
            (Error::GpuDeviceLost, status::ERR_GPU_DEVICE_LOST, "GPU device unavailable"),
            (Error::Transport("pipe closed".into()), status::ERR_KITTY_TRANSPORT, "pipe closed"),
            (Error::InvalidFont("no face".into()), status::ERR_INVALID_FONT, "no face"),
            (Error::GpuInit("no adapter".into()), status::ERR_PANIC, "panic: no adapter"),
        ];
        for (error, code, message) in cases {
            clear_last_error();
            assert_eq!(fail(error), code);
            assert_eq!(last_error(), message);
        }
        clear_last_error();
        assert_eq!(fail(Error::ShmRingFull), status::ERR_SHM_RING_FULL);
        assert!(last_error().contains("awaiting terminal consumption"));
    }

    #[test]
    fn test_status_maps_results() {
        assert_eq!(status(Ok(())), OK);
        assert_eq!(status(Err(Error::InvalidHandle)), status::ERR_INVALID_HANDLE);
    }
}
