// native/libvexart/src/ffi/status.rs
// The numeric status codes of the C ABI and the single mapping from the safe
// `vexart_core::Error` to one of them. The values are stable: C callers (the
// TypeScript engine through bun:ffi) see exactly these numbers.

use vexart_core::Error;

pub const OK: i32 = 0;
pub const ERR_PANIC: i32 = -1;
pub const ERR_INVALID_HANDLE: i32 = -2;
pub const ERR_OUT_OF_BUDGET: i32 = -3; // reserved — unused in Phase 2
pub const ERR_GPU_DEVICE_LOST: i32 = -4;
pub const ERR_LAYOUT_FAILED: i32 = -5;
pub const ERR_SHADER_COMPILE: i32 = -6;
pub const ERR_KITTY_TRANSPORT: i32 = -7;
pub const ERR_INVALID_FONT: i32 = -8; // reserved — unused in Phase 2 (stubs)
pub const ERR_INVALID_ARG: i32 = -9; // null pointer, out-of-range index, etc.
pub const ERR_SHM_RING_FULL: i32 = -100; // SHM ring buffer is saturated awaiting terminal consumption

/// The C-ABI status code of a core error.
pub fn code(error: &Error) -> i32 {
    match error {
        Error::InvalidArg(_) => ERR_INVALID_ARG,
        Error::InvalidHandle => ERR_INVALID_HANDLE,
        Error::OutOfBudget => ERR_OUT_OF_BUDGET,
        Error::GpuDeviceLost => ERR_GPU_DEVICE_LOST,
        // A GPU that cannot be initialised used to abort inside `ffi_guard!` as a panic.
        Error::GpuInit(_) => ERR_PANIC,
        Error::Transport(_) => ERR_KITTY_TRANSPORT,
        Error::ShmRingFull => ERR_SHM_RING_FULL,
        Error::InvalidFont(_) => ERR_INVALID_FONT,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_every_error_maps_to_its_c_code() {
        assert_eq!(code(&Error::InvalidArg("x".into())), ERR_INVALID_ARG);
        assert_eq!(code(&Error::InvalidHandle), ERR_INVALID_HANDLE);
        assert_eq!(code(&Error::OutOfBudget), ERR_OUT_OF_BUDGET);
        assert_eq!(code(&Error::GpuDeviceLost), ERR_GPU_DEVICE_LOST);
        assert_eq!(code(&Error::GpuInit("x".into())), ERR_PANIC);
        assert_eq!(code(&Error::Transport("x".into())), ERR_KITTY_TRANSPORT);
        assert_eq!(code(&Error::ShmRingFull), ERR_SHM_RING_FULL);
        assert_eq!(code(&Error::InvalidFont("x".into())), ERR_INVALID_FONT);
    }

    #[test]
    fn test_codes_are_the_published_values() {
        assert_eq!(
            [OK, ERR_PANIC, ERR_INVALID_HANDLE, ERR_OUT_OF_BUDGET, ERR_GPU_DEVICE_LOST, ERR_LAYOUT_FAILED,
             ERR_SHADER_COMPILE, ERR_KITTY_TRANSPORT, ERR_INVALID_FONT, ERR_INVALID_ARG, ERR_SHM_RING_FULL],
            [0, -1, -2, -3, -4, -5, -6, -7, -8, -9, -100]
        );
    }
}
