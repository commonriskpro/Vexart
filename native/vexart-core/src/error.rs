// native/vexart-core/src/error.rs
// Typed error for the safe `Context` API.
//
// The C ABI reports failures as `i32` codes plus a thread-local message
// (`libvexart`). The safe API reports them as `Error`; the FFI shims are the
// only place that maps one to the other (`Error::code` + `Error::to_string`).

use std::fmt;

use crate::status::{
    ERR_GPU_DEVICE_LOST, ERR_INVALID_ARG, ERR_INVALID_FONT, ERR_INVALID_HANDLE,
    ERR_KITTY_TRANSPORT, ERR_OUT_OF_BUDGET, ERR_PANIC, ERR_SHM_RING_FULL,
};

/// Result alias for the safe API.
pub type Result<T> = std::result::Result<T, Error>;

/// Every way a `Context` operation can fail.
///
/// Each variant has a stable C-ABI code (`Error::code`), so the FFI layer maps
/// errors with no information loss and existing callers keep seeing the same
/// codes.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// An argument was null-equivalent, out of range, malformed or too small.
    InvalidArg(String),
    /// A target or image handle does not name a live resource.
    InvalidHandle,
    /// A size computation overflowed the addressable budget.
    OutOfBudget,
    /// The GPU device is not available.
    GpuDeviceLost,
    /// The GPU could not be initialised (no adapter, device request failed).
    /// C code: `ERR_PANIC`, because the C ABI historically surfaced this as a
    /// panic caught at the boundary.
    GpuInit(String),
    /// Kitty transport failure (stdout write, SHM syscall, readback).
    Transport(String),
    /// Every SHM ring slot still awaits terminal consumption (backpressure).
    ShmRingFull,
    /// No usable font face.
    InvalidFont(String),
}

impl Error {
    /// The stable C-ABI error code for this error.
    pub fn code(&self) -> i32 {
        match self {
            Self::InvalidArg(_) => ERR_INVALID_ARG,
            Self::InvalidHandle => ERR_INVALID_HANDLE,
            Self::OutOfBudget => ERR_OUT_OF_BUDGET,
            Self::GpuDeviceLost => ERR_GPU_DEVICE_LOST,
            Self::GpuInit(_) => ERR_PANIC,
            Self::Transport(_) => ERR_KITTY_TRANSPORT,
            Self::ShmRingFull => ERR_SHM_RING_FULL,
            Self::InvalidFont(_) => ERR_INVALID_FONT,
        }
    }

    /// Rebuild an error from a legacy C-ABI code that carries no message.
    /// Returns `None` for `OK`. Used where internal code still reports `i32`.
    pub(crate) fn from_code(code: i32) -> Option<Self> {
        match code {
            0 => None,
            ERR_INVALID_HANDLE => Some(Self::InvalidHandle),
            ERR_OUT_OF_BUDGET => Some(Self::OutOfBudget),
            ERR_GPU_DEVICE_LOST => Some(Self::GpuDeviceLost),
            ERR_KITTY_TRANSPORT => Some(Self::Transport("transport failure".into())),
            ERR_SHM_RING_FULL => Some(Self::ShmRingFull),
            ERR_INVALID_FONT => Some(Self::InvalidFont("invalid font".into())),
            ERR_PANIC => Some(Self::GpuInit("internal failure".into())),
            _ => Some(Self::InvalidArg("invalid argument".into())),
        }
    }

    pub(crate) fn invalid(message: impl Into<String>) -> Self {
        Self::InvalidArg(message.into())
    }

    pub(crate) fn transport(message: impl Into<String>) -> Self {
        Self::Transport(message.into())
    }
}

/// Convert a legacy `i32` status into a `Result`.
pub(crate) fn check(code: i32) -> Result<()> {
    match Error::from_code(code) {
        None => Ok(()),
        Some(error) => Err(error),
    }
}

/// Test helper: the C code a result would have produced.
#[cfg(test)]
pub(crate) fn code_of<T>(result: Result<T>) -> i32 {
    result.map(|_| crate::status::OK).unwrap_or_else(|error| error.code())
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidArg(message) => f.write_str(message),
            Self::InvalidHandle => f.write_str("invalid handle"),
            Self::OutOfBudget => f.write_str("size exceeds the addressable budget"),
            Self::GpuDeviceLost => f.write_str("GPU device unavailable"),
            Self::GpuInit(message) => f.write_str(message),
            Self::Transport(message) => f.write_str(message),
            Self::ShmRingFull => f.write_str(
                "SHM ring is awaiting terminal consumption; use the owned frame presenter for asynchronous backpressure",
            ),
            Self::InvalidFont(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for Error {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::status::OK;

    #[test]
    fn test_every_variant_maps_to_its_c_code() {
        assert_eq!(Error::invalid("x").code(), ERR_INVALID_ARG);
        assert_eq!(Error::InvalidHandle.code(), ERR_INVALID_HANDLE);
        assert_eq!(Error::OutOfBudget.code(), ERR_OUT_OF_BUDGET);
        assert_eq!(Error::GpuDeviceLost.code(), ERR_GPU_DEVICE_LOST);
        assert_eq!(Error::GpuInit("x".into()).code(), ERR_PANIC);
        assert_eq!(Error::transport("x").code(), ERR_KITTY_TRANSPORT);
        assert_eq!(Error::ShmRingFull.code(), ERR_SHM_RING_FULL);
        assert_eq!(Error::InvalidFont("x".into()).code(), ERR_INVALID_FONT);
    }

    #[test]
    fn test_legacy_codes_round_trip() {
        assert!(Error::from_code(OK).is_none());
        for code in [
            ERR_INVALID_ARG,
            ERR_INVALID_HANDLE,
            ERR_OUT_OF_BUDGET,
            ERR_GPU_DEVICE_LOST,
            ERR_KITTY_TRANSPORT,
            ERR_SHM_RING_FULL,
            ERR_INVALID_FONT,
        ] {
            assert_eq!(Error::from_code(code).map(|e| e.code()), Some(code));
        }
        assert!(check(OK).is_ok());
        assert_eq!(check(ERR_INVALID_HANDLE), Err(Error::InvalidHandle));
    }

    #[test]
    fn test_display_carries_message() {
        assert_eq!(Error::invalid("bad width").to_string(), "bad width");
        assert!(Error::ShmRingFull.to_string().contains("awaiting terminal consumption"));
    }
}
