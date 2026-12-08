// native/vexart-core/src/status.rs
// The numeric status codes of the engine's error contract. `Error::code` maps every
// failure to one of these, and internal modules that still report `i32` use them
// directly. They are stable: C callers (the `libvexart` ABI) see exactly these values.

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
