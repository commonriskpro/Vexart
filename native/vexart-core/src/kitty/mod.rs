// native/vexart-core/src/kitty/mod.rs
// Kitty graphics protocol — POSIX SHM + direct + file transport.
// Phase 2b Slice 3: encoder, writer, transport modules added.

pub(crate) mod band_zlib;
mod diacritics;
pub(crate) mod encoder;
pub(crate) mod partial;
pub(crate) mod placeholder;
pub(crate) mod shm;
pub(crate) mod transport;
pub(crate) mod writer;
