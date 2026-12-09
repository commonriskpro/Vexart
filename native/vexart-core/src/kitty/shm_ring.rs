// native/vexart-core/src/kitty/shm_ring.rs
// POSIX SHM ring buffer slot state machine and allocation lifecycle.

use std::ffi::CString;
use std::num::NonZeroUsize;
use std::os::fd::OwnedFd;
use std::sync::atomic::{AtomicU64, Ordering};

use nix::fcntl::OFlag;
use nix::sys::stat::Mode;

use super::shm_posix::{
    posix_ftruncate, posix_mmap_shared, posix_munmap, posix_shm_open, posix_shm_probe,
    posix_shm_unlink,
};
use crate::error::Error;

/// Number of slots in the fixed-pool ring buffer (N = 3).
pub(crate) const SHM_RING_SLOTS: usize = 3;

// Process-wide on purpose: ring segment names (`/vx-{pid}-s{slot}-g{gen}`) live in the
// kernel's process-wide SHM namespace, shared by every ring of the process. Every segment a
// ring creates takes the next value of this one counter, so no two segments of the process
// ever share a generation (until the 32 bits the name keeps wrap): a ring can never create,
// pre-unlink or reuse a name another ring (or its own earlier slot) still has in flight.
// Starting each ring at its own base with a fixed stride would collide once a ring outran the
// stride.
static NEXT_RING_GEN: AtomicU64 = AtomicU64::new(0);

/// A slot in the POSIX SHM ring buffer.
#[derive(Debug)]
pub(crate) struct ShmRingSlot {
    pub(crate) slot_index: usize,
    pub(crate) generation: u64,
    /// The segment's name while it awaits the terminal. The slot keeps no descriptor and no
    /// mapping: both are released as soon as the frame is written, because a descriptor or
    /// mapping on an unlinked segment would keep its pages alive after the terminal is done.
    pub(crate) name: Option<CString>,
    pub(crate) in_use: bool,
    pub(crate) handle: u64,
}

impl ShmRingSlot {
    #[cfg(test)]
    pub(crate) fn new(slot_index: usize) -> Self {
        Self::empty(slot_index)
    }

    fn empty(slot_index: usize) -> Self {
        Self {
            slot_index,
            generation: 0,
            name: None,
            in_use: false,
            handle: 0,
        }
    }
}

/// Fixed-pool Ring Buffer (N = 3 slots) for Kitty SHM segments.
pub(crate) struct ShmRingBuffer {
    slots: [ShmRingSlot; SHM_RING_SLOTS],
    current: usize,
}

impl ShmRingBuffer {
    pub(crate) fn new() -> Self {
        Self {
            slots: std::array::from_fn(ShmRingSlot::empty),
            current: SHM_RING_SLOTS.saturating_sub(1),
        }
    }

    #[cfg(test)]
    pub(crate) fn slots(&self) -> &[ShmRingSlot; SHM_RING_SLOTS] {
        &self.slots
    }

    /// Claim a free slot, copy `data` into a fresh segment and return the slot and its name.
    /// `next_handle` is the owning `ShmState`'s handle counter (one id space for ring slots
    /// and standalone handles).
    pub(crate) fn acquire(&mut self, data: &[u8], next_handle: &mut u64) -> Result<(usize, CString), Error> {
        self.acquire_with(data.len(), next_handle, |dst| dst.copy_from_slice(data))
    }

    /// Claim a free slot and a fresh `len`-byte segment, let `fill` write its bytes through
    /// a temporary mapping, then release the mapping and the descriptor. The segment lives
    /// on under its name until the terminal unlinks it.
    pub(crate) fn acquire_with(
        &mut self,
        len: usize,
        next_handle: &mut u64,
        fill: impl FnOnce(&mut [u8]),
    ) -> Result<(usize, CString), Error> {
        if len == 0 {
            return Err(Error::invalid("SHM payload must be non-empty"));
        }
        if len > u32::MAX as usize {
            return Err(Error::invalid("SHM payload exceeds u32 bound"));
        }

        let mut available = None;
        for offset in 1..=SHM_RING_SLOTS {
            let index = (self.current + offset) % SHM_RING_SLOTS;
            let slot = &self.slots[index];
            if let Some(name) = &slot.name {
                match posix_shm_probe(name.as_c_str()) {
                    Ok(true) => continue,
                    Ok(false) => {},
                    Err(error) => {
                        return Err(Error::transport(format!("SHM consumption probe failed: {error}")));
                    }
                }
            }
            available = Some(index);
            break;
        }
        let Some(slot_idx) = available else {
            return Err(Error::ShmRingFull);
        };
        self.current = slot_idx;
        let slot = &mut self.slots[slot_idx];
        slot.name = None;
        slot.in_use = false;

        slot.generation = NEXT_RING_GEN.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        let pid = std::process::id();
        let name_str = format!(
            "/vx-{pid:x}-s{:x}-g{:x}",
            slot.slot_index,
            (slot.generation & 0xffff_ffff) as u32
        );
        if name_str.len() > 31 {
            return Err(Error::transport("SHM ring buffer name exceeds 31 bytes"));
        }
        let c_name = match CString::new(name_str) {
            Ok(s) => s,
            Err(_) => {
                return Err(Error::transport("SHM ring buffer name contains NUL"));
            }
        };

        let _ = posix_shm_unlink(c_name.as_c_str());

        let mode_bits = Mode::from_bits_truncate(0o600);
        let fd: OwnedFd = match posix_shm_open(
            c_name.as_c_str(),
            OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_RDWR,
            mode_bits,
        ) {
            Ok(fd) => fd,
            Err(nix::errno::Errno::EEXIST) => {
                let _ = posix_shm_unlink(c_name.as_c_str());
                match posix_shm_open(
                    c_name.as_c_str(),
                    OFlag::O_CREAT | OFlag::O_RDWR,
                    mode_bits,
                ) {
                    Ok(fd) => fd,
                    Err(e) => {
                        return Err(Error::transport(format!("shm_open retry failed: {e}")));
                    }
                }
            }
            Err(e) => {
                return Err(Error::transport(format!("shm_open failed: {e}")));
            }
        };

        if let Err(e) = posix_ftruncate(&fd, len) {
            let _ = posix_shm_unlink(c_name.as_c_str());
            return Err(Error::transport(format!("ftruncate failed: {e}")));
        }

        let Some(size) = NonZeroUsize::new(len) else {
            let _ = posix_shm_unlink(c_name.as_c_str());
            return Err(Error::transport("data_len is zero after validation"));
        };
        let mapped = match unsafe { posix_mmap_shared(size, &fd) } {
            Ok(ptr) => ptr,
            Err(e) => {
                let _ = posix_shm_unlink(c_name.as_c_str());
                return Err(Error::transport(format!("mmap failed: {e}")));
            }
        };

        // SAFETY: `mapped` is a fresh read-write mapping of exactly `len` bytes that nothing
        // else references until it is unmapped below.
        fill(unsafe { std::slice::from_raw_parts_mut(mapped.as_ptr().cast::<u8>(), len) });

        // Release the mapping and the descriptor now: the name alone keeps the segment alive
        // for the terminal, and nothing of ours may outlive its consumption.
        // SAFETY: `mapped` came from the `posix_mmap_shared` above with this length.
        if let Err(e) = unsafe { posix_munmap(mapped, len) } {
            let _ = posix_shm_unlink(c_name.as_c_str());
            return Err(Error::transport(format!("munmap failed: {e}")));
        }
        drop(fd);

        let handle_id = *next_handle;
        *next_handle += 1;
        slot.handle = handle_id;
        slot.name = Some(c_name.clone());
        slot.in_use = true;

        Ok((slot_idx, c_name))
    }

    pub(crate) fn mark_in_flight(&mut self, slot_index: usize) {
        if let Some(slot) = self.slots.get_mut(slot_index) {
            slot.in_use = true;
        }
    }

    pub(crate) fn fail_closed(&mut self, slot_index: usize) {
        if let Some(slot) = self.slots.get_mut(slot_index) {
            if let Some(ref name) = slot.name.take() {
                let _ = posix_shm_unlink(name.as_c_str());
            }
            slot.in_use = false;
        }
    }

    pub(crate) fn cleanup_all(&mut self) {
        for slot in &mut self.slots {
            if let Some(ref name) = slot.name.take() {
                let _ = posix_shm_unlink(name.as_c_str());
            }
            slot.in_use = false;
        }
    }

    pub(crate) fn is_drained(&self) -> bool {
        for slot in &self.slots {
            if let Some(ref name) = slot.name {
                match posix_shm_probe(name.as_c_str()) {
                    Ok(true) => return false,
                    Ok(false) => continue,
                    Err(_) => return false,
                }
            }
        }
        true
    }
}

impl Drop for ShmRingBuffer {
    fn drop(&mut self) {
        self.cleanup_all();
    }
}

impl Default for ShmRingBuffer {
    fn default() -> Self {
        Self::new()
    }
}
