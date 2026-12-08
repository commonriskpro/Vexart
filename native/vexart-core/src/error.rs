// native/vexart-core/src/error.rs
// Typed error for the safe `Context` API. The C ABI (`libvexart`) is the only place
// that maps an `Error` to a numeric status code plus a message.

use std::fmt;

/// Result alias for the safe API.
pub type Result<T> = std::result::Result<T, Error>;

/// Every way a `Context` operation can fail.
#[derive(Debug, Clone, PartialEq, Eq)]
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
    GpuInit(String),
    /// Kitty transport failure (stdout write, SHM syscall, readback).
    Transport(String),
    /// Every SHM ring slot still awaits terminal consumption (backpressure).
    ShmRingFull,
    /// No usable font face.
    InvalidFont(String),
}

impl Error {
    pub(crate) fn invalid(message: impl Into<String>) -> Self {
        Self::InvalidArg(message.into())
    }

    pub(crate) fn transport(message: impl Into<String>) -> Self {
        Self::Transport(message.into())
    }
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

    #[test]
    fn test_display_carries_message() {
        assert_eq!(Error::invalid("bad width").to_string(), "bad width");
        assert!(Error::ShmRingFull.to_string().contains("awaiting terminal consumption"));
    }
}
