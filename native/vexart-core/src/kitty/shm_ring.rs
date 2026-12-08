// native/vexart-core/src/kitty/shm_ring.rs
// POSIX SHM ring buffer slot state machine and allocation lifecycle.

use std::ffi::CString;
use std::num::NonZeroUsize;
use std::os::fd::OwnedFd;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU64, Ordering};

use nix::fcntl::OFlag;
use nix::sys::stat::Mode;

use super::shm_posix::{
    posix_ftruncate, posix_mmap_fixed, posix_mmap_shared, posix_munmap, posix_shm_open,
    posix_shm_probe, posix_shm_unlink,
};
use crate::error::Error;

/// Number of slots in the fixed-pool ring buffer (N = 3).
pub(crate) const SHM_RING_SLOTS: usize = 3;

// Process-wide on purpose: ring segment names (`/vx-{pid}-s{slot}-g{gen}`) live in the
// kernel's process-wide SHM namespace, so two rings in one process must start from
// distinct generations to never collide.
static NEXT_RING_GEN: AtomicU64 = AtomicU64::new(0);

/// A slot in the POSIX SHM ring buffer.
#[derive(Debug)]
pub(crate) struct ShmRingSlot {
    pub(crate) slot_index: usize,
    pub(crate) generation: u64,
    pub(crate) name: Option<CString>,
    pub(crate) fd: Option<OwnedFd>,
    pub(crate) mapped_ptr: Option<NonNull<u8>>,
    pub(crate) mapped_capacity: usize,
    pub(crate) capacity: usize,
    pub(crate) in_use: bool,
    pub(crate) handle: u64,
}

unsafe impl Send for ShmRingSlot {}
unsafe impl Sync for ShmRingSlot {}

impl ShmRingSlot {
    #[cfg(test)]
    pub(crate) fn new(slot_index: usize) -> Self {
        Self::with_generation(slot_index, 0)
    }

    pub(crate) fn with_generation(slot_index: usize, start_gen: u64) -> Self {
        Self {
            slot_index,
            generation: start_gen,
            name: None,
            fd: None,
            mapped_ptr: None,
            mapped_capacity: 0,
            capacity: 0,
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
        let base_gen = NEXT_RING_GEN.fetch_add(1000, Ordering::Relaxed);
        Self {
            slots: std::array::from_fn(|i| ShmRingSlot::with_generation(i, base_gen)),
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
        if data.is_empty() {
            return Err(Error::invalid("SHM payload must be non-empty"));
        }
        if data.len() > u32::MAX as usize {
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
        slot.fd = None;
        slot.capacity = 0;
        slot.in_use = false;

        slot.generation = slot.generation.wrapping_add(1);
        if slot.generation == 0 {
            slot.generation = 1;
        }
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

        let data_len = data.len();
        if let Err(e) = posix_ftruncate(&fd, data_len) {
            let _ = posix_shm_unlink(c_name.as_c_str());
            return Err(Error::transport(format!("ftruncate failed: {e}")));
        }
        slot.capacity = data_len;

        let size = match NonZeroUsize::new(data_len) {
            Some(s) => s,
            None => {
                let _ = posix_shm_unlink(c_name.as_c_str());
                return Err(Error::transport("data_len is zero after validation"));
            }
        };

        let mapped = if let Some(existing_ptr) = slot.mapped_ptr {
            if data_len <= slot.mapped_capacity {
                match unsafe { posix_mmap_fixed(existing_ptr, size, &fd) } {
                    Ok(ptr) => ptr,
                    Err(e) => {
                        let _ = posix_shm_unlink(c_name.as_c_str());
                        return Err(Error::transport(format!("mmap fixed failed: {e}")));
                    }
                }
            } else {
                unsafe {
                    let _ = posix_munmap(existing_ptr.cast(), slot.mapped_capacity);
                }
                match unsafe { posix_mmap_shared(size, &fd) } {
                    Ok(ptr) => {
                        slot.mapped_capacity = data_len;
                        ptr
                    }
                    Err(e) => {
                        slot.mapped_ptr = None;
                        slot.mapped_capacity = 0;
                        let _ = posix_shm_unlink(c_name.as_c_str());
                        return Err(Error::transport(format!("mmap realloc failed: {e}")));
                    }
                }
            }
        } else {
            match unsafe { posix_mmap_shared(size, &fd) } {
                Ok(ptr) => {
                    slot.mapped_capacity = data_len;
                    ptr
                }
                Err(e) => {
                    let _ = posix_shm_unlink(c_name.as_c_str());
                    return Err(Error::transport(format!("mmap initial failed: {e}")));
                }
            }
        };

        slot.mapped_ptr = Some(mapped.cast());

        unsafe {
            std::ptr::copy_nonoverlapping(data.as_ptr(), mapped.as_ptr() as *mut u8, data_len);
        }

        let handle_id = *next_handle;
        *next_handle += 1;
        slot.handle = handle_id;
        slot.name = Some(c_name.clone());
        slot.fd = Some(fd);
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
            if let Some(ptr) = slot.mapped_ptr.take() {
                unsafe {
                    let _ = posix_munmap(ptr.cast(), slot.mapped_capacity);
                }
            }
            slot.fd = None;
            slot.capacity = 0;
            slot.mapped_capacity = 0;
            slot.in_use = false;
        }
    }

    pub(crate) fn cleanup_all(&mut self) {
        for slot in &mut self.slots {
            if let Some(ref name) = slot.name.take() {
                let _ = posix_shm_unlink(name.as_c_str());
            }
            if let Some(ptr) = slot.mapped_ptr.take() {
                unsafe {
                    let _ = posix_munmap(ptr.cast(), slot.mapped_capacity);
                }
            }
            slot.fd = None;
            slot.capacity = 0;
            slot.mapped_capacity = 0;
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
