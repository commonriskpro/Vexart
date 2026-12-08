// native/vexart-core/src/context/present.rs
// Terminal presentation of a `Context`: Kitty frame emission (direct, SHM ring, owned SHM,
// tmux placeholder) and the SHM handle API. Every byte goes through the context's sink.

use super::{Context, ShmHandle, TargetId};
use crate::error::{Error, Result};
pub use crate::kitty::placeholder::PlaceholderParams;
use crate::kitty::shm::{lock_shm, ShmMode};
use crate::kitty::transport::TransportMode;
use crate::types::NativePresentationStats;

impl Context {
    /// Select how frame pixels reach the terminal.
    pub fn set_transport_mode(&mut self, mode: TransportMode) {
        self.transport.set_mode(mode);
    }

    /// The active transport mode.
    pub fn transport_mode(&self) -> TransportMode {
        self.transport.mode()
    }

    /// Read back `target` and present it as Kitty image `image_id` using the active
    /// transport mode.
    pub fn emit_frame(&mut self, target: TargetId, image_id: u32) -> Result<NativePresentationStats> {
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        let mut stats = NativePresentationStats::default();
        self.transport.emit_frame_with_stats(paint, target.0, image_id, &mut stats)?;
        paint.advance_presentation_frame();
        Ok(stats)
    }

    /// Present `target` through a private SHM segment whose lifetime transfers to the caller:
    /// poll `shm_is_consumed`, then `shm_release` it.
    pub fn emit_frame_shm_owned(
        &mut self,
        target: TargetId,
        image_id: u32,
    ) -> Result<(ShmHandle, NativePresentationStats)> {
        if image_id == 0 {
            return Err(Error::invalid("kitty image id must be non-zero"));
        }
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        let mut handle = 0u64;
        let mut stats = NativePresentationStats::default();
        self.transport
            .emit_frame_shm_owned(paint, target.0, image_id, &mut handle, &mut stats)?;
        paint.advance_presentation_frame();
        Ok((ShmHandle(handle), stats))
    }

    /// Present `target` through the fixed SHM ring (`Error::ShmRingFull` under backpressure).
    pub fn emit_frame_shm_ring(
        &mut self,
        target: TargetId,
        image_id: u32,
    ) -> Result<NativePresentationStats> {
        if image_id == 0 {
            return Err(Error::invalid("kitty image id must be non-zero"));
        }
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        let mut stats = NativePresentationStats::default();
        self.transport.emit_frame_shm_ring(paint, target.0, image_id, &mut stats)?;
        paint.advance_presentation_frame();
        Ok(stats)
    }

    /// Delete a Kitty image by id.
    pub fn delete_layer(&mut self, image_id: u32) -> Result<NativePresentationStats> {
        let mut stats = NativePresentationStats::default();
        self.transport.delete_layer(image_id, &mut stats)?;
        Ok(stats)
    }

    /// Present `target` through tmux as a Unicode-placeholder grid with one SHM upload whose
    /// lifetime transfers to the caller (see `emit_frame_shm_owned`).
    pub fn emit_placeholder_shm_frame(
        &mut self,
        target: TargetId,
        params: &PlaceholderParams,
    ) -> Result<(ShmHandle, NativePresentationStats)> {
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        let mut stats = NativePresentationStats::default();
        let handle = self
            .transport
            .emit_placeholder_shm_frame(paint, target.0, params, &mut stats)?;
        Ok((ShmHandle(handle), stats))
    }

    /// Present `target` through tmux using the fixed SHM ring.
    pub fn emit_placeholder_shm_ring(
        &mut self,
        target: TargetId,
        params: &PlaceholderParams,
    ) -> Result<NativePresentationStats> {
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        let mut stats = NativePresentationStats::default();
        self.transport
            .emit_placeholder_shm_ring(paint, target.0, params, &mut stats)?;
        paint.advance_presentation_frame();
        Ok(stats)
    }

    /// Delete a tmux placeholder image this context uploaded (unknown ids are a no-op).
    pub fn delete_placeholder(&mut self, image_id: u32) -> Result<()> {
        self.transport.delete_placeholder(image_id)
    }

    /// Create a named POSIX SHM segment holding `data` and return its handle.
    pub fn shm_prepare(&mut self, name: &[u8], data: &[u8], mode: ShmMode) -> Result<ShmHandle> {
        let shm = self.transport.shm().clone();
        let handle = lock_shm(&shm).prepare(name, data, mode.bits())?;
        Ok(ShmHandle(handle))
    }

    /// Close a SHM handle, optionally unlinking its segment. Unknown handles are a no-op.
    pub fn shm_release(&mut self, handle: ShmHandle, unlink: bool) -> Result<()> {
        match self.transport.shm_if_used() {
            Some(shm) => lock_shm(shm).release(handle.0, unlink),
            None => Ok(()),
        }
    }

    /// Whether the terminal has unlinked the segment behind `handle`.
    pub fn shm_is_consumed(&mut self, handle: ShmHandle) -> Result<bool> {
        match self.transport.shm_if_used() {
            Some(shm) => lock_shm(shm).is_consumed(handle.0),
            None if handle.0 == 0 => Err(Error::invalid("invalid SHM handle")),
            None => Err(Error::invalid(format!("unknown SHM handle {}", handle.0))),
        }
    }

    /// Whether every slot of the SHM ring has been consumed by the terminal.
    pub fn shm_ring_is_drained(&self) -> bool {
        match self.transport.shm_if_used() {
            Some(shm) => lock_shm(shm).ring_is_drained(),
            None => true,
        }
    }

    /// Unlink every SHM segment, forget what the terminal shows and join the zlib workers.
    pub fn cleanup_shm(&mut self) {
        self.transport.cleanup();
    }
}
