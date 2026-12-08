// native/libvexart/src/ffi/panic.rs
// Error code constants and ffi_guard! macro for panic safety at FFI boundary.
// See design §7 and REQ-NB-003.

// The codes are defined once, in `vexart_core::status`; this module is where the C ABI
// (and its tests) name them.
pub use vexart_core::status::{
    ERR_GPU_DEVICE_LOST, ERR_INVALID_ARG, ERR_INVALID_FONT, ERR_INVALID_HANDLE,
    ERR_KITTY_TRANSPORT, ERR_LAYOUT_FAILED, ERR_OUT_OF_BUDGET, ERR_PANIC, ERR_SHADER_COMPILE,
    ERR_SHM_RING_FULL, OK,
};

/// Wraps an FFI export body in `catch_unwind` to prevent panics from crossing the C boundary.
/// On panic, stores the panic message in `LAST_ERROR` and returns `ERR_PANIC`.
#[macro_export]
macro_rules! ffi_guard {
    ($body:block) => {{
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || $body)) {
            Ok(code) => code,
            Err(payload) => {
                let msg = if let Some(s) = payload.downcast_ref::<&'static str>() {
                    (*s).to_string()
                } else if let Some(s) = payload.downcast_ref::<String>() {
                    s.clone()
                } else {
                    "unknown panic payload".to_string()
                };
                $crate::ffi::error::set_last_error(format!("panic: {msg}"));
                $crate::ffi::panic::ERR_PANIC
            }
        }
    }};
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ffi::error::{
        clear_last_error, vexart_copy_last_error, vexart_get_last_error_length,
    };

    #[test]
    fn test_ffi_guard_success() {
        let code: i32 = ffi_guard!({ OK });
        assert_eq!(code, OK);
    }

    #[test]
    fn test_ffi_guard_catches_panic() {
        clear_last_error();
        let code: i32 = ffi_guard!({
            panic!("test panic message");
        });
        assert_eq!(code, ERR_PANIC);
        let len = vexart_get_last_error_length();
        assert!(len > 0, "expected non-empty last_error after panic");
        let mut buf = vec![0u8; len as usize];
        let n = vexart_copy_last_error(buf.as_mut_ptr(), len);
        assert_eq!(n, len);
        let msg = std::str::from_utf8(&buf[..n as usize]).unwrap();
        assert!(
            msg.contains("test panic message"),
            "expected panic message in error: {msg}"
        );
        clear_last_error();
    }

    #[test]
    fn test_ffi_guard_returns_custom_code() {
        let code: i32 = ffi_guard!({ ERR_INVALID_ARG });
        assert_eq!(code, ERR_INVALID_ARG);
    }
}
