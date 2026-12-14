// native/vexart-core/src/kitty/shm.rs
// POSIX SHM transport facade: the per-context `ShmState` (handle registry + ring),
// and the process-level emergency cleanup that can reach it without any context lock.

#[path = "shm_posix.rs"]
pub(crate) mod shm_posix;
#[path = "shm_ring.rs"]
pub(crate) mod shm_ring;

use std::collections::HashMap;
use std::ffi::{c_void, CString};
use std::num::NonZeroUsize;
use std::os::fd::OwnedFd;
use std::ptr::NonNull;
use std::sync::{Arc, Mutex, MutexGuard, TryLockError, Weak};

use nix::fcntl::OFlag;
use nix::sys::mman::{mmap, munmap, shm_open, shm_unlink, MapFlags, ProtFlags};
use nix::sys::stat::Mode;
use nix::unistd::ftruncate;

use crate::error::{Error, Result};

pub(crate) use shm_posix::{ensure_orphaned_shm_reaped, generate_shm_name, KittyShmHandle};
#[cfg(test)]
pub(crate) use shm_posix::{reap_orphaned_shm_segments, reap_orphaned_shm_segments_in_dir};
pub(crate) use shm_ring::ShmRingBuffer;
#[cfg(test)]
pub(crate) use shm_ring::{ShmRingSlot, SHM_RING_SLOTS};

/// All POSIX SHM state of one context: standalone handles handed to the caller
/// (owned-frame and tmux presenters) and the fixed ring of the ring presenters.
///
/// Dropping the state unlinks every segment it still owns, so release is
/// symmetric with acquisition on every exit path (context reset, context drop,
/// and the emergency path below).
/// POSIX permission bits for a SHM segment the context creates (`shm_open` mode).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShmMode(u32);

impl ShmMode {
    /// Read and write for the owner only (`0o600`), what Kitty needs from a private frame.
    pub const OWNER_ONLY: ShmMode = ShmMode(0o600);

    /// Wrap raw permission bits; bits outside the permission mask are dropped.
    pub const fn from_bits(bits: u32) -> Self {
        Self(bits & 0o7777)
    }

    pub const fn bits(self) -> u32 {
        self.0
    }
}

pub(crate) struct ShmState {
    handles: HashMap<u64, KittyShmHandle>,
    /// One id space for standalone handles and ring slots.
    next_handle: u64,
    ring: ShmRingBuffer,
}

impl Default for ShmState {
    fn default() -> Self {
        Self::new()
    }
}

impl ShmState {
    pub(crate) fn new() -> Self {
        Self {
            handles: HashMap::new(),
            next_handle: 1,
            ring: ShmRingBuffer::new(),
        }
    }

    /// POSIX SHM prepare: shm_open → ftruncate → mmap → memcpy → munmap → register handle.
    pub(crate) fn prepare(&mut self, name: &[u8], data: &[u8], mode: u32) -> Result<u64> {
        self.prepare_with(name, data.len(), mode, |dst| dst.copy_from_slice(data))
    }

    /// `prepare` for a segment of `len` bytes whose contents `fill` writes through the
    /// temporary mapping.
    pub(crate) fn prepare_with(
        &mut self,
        name: &[u8],
        len: usize,
        mode: u32,
        fill: impl FnOnce(&mut [u8]),
    ) -> Result<u64> {
        ensure_orphaned_shm_reaped();

        // 1. Validate inputs.
        if name.is_empty() || len == 0 {
            return Err(Error::invalid("invalid arguments: null or zero-length pointer"));
        }

        // 2. Build CString from name bytes; reject embedded NUL bytes.
        let name = CString::new(name).map_err(|_| Error::invalid("invalid SHM name (contains NUL)"))?;

        // 3. Pre-cleanup: unlink any leftover segment with the same name (ignore errors).
        let _ = shm_unlink(name.as_c_str());

        // 4. Open: O_CREAT | O_EXCL | O_RDWR.
        let mode_bits = Mode::from_bits_truncate(mode as nix::libc::mode_t);
        let fd: OwnedFd = shm_open(
            name.as_c_str(),
            OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_RDWR,
            mode_bits,
        )
        .map_err(|e| Error::transport(format!("shm_open failed: {e}")))?;

        // 5. Resize the segment.
        if let Err(e) = ftruncate(&fd, len as nix::libc::off_t) {
            let _ = shm_unlink(name.as_c_str());
            return Err(Error::transport(format!("ftruncate failed: {e}")));
        }

        // 6. Map the segment into our address space.
        let Some(size) = NonZeroUsize::new(len) else {
            let _ = shm_unlink(name.as_c_str());
            return Err(Error::transport("data_len is zero after validation (internal error)"));
        };
        // SAFETY: `fd` is a freshly created segment of exactly `size` bytes.
        let mapped: NonNull<c_void> = match unsafe {
            mmap(
                None,
                size,
                ProtFlags::PROT_READ | ProtFlags::PROT_WRITE,
                MapFlags::MAP_SHARED,
                &fd,
                0,
            )
        } {
            Ok(ptr) => ptr,
            Err(e) => {
                // SAFETY: nothing is mapped; `cleanup_on_error` only unlinks and closes `fd`.
                unsafe { shm_posix::cleanup_on_error(&name, fd, None, len) };
                return Err(Error::transport(format!("mmap failed: {e}")));
            }
        };

        // 7. Let the caller write the segment's bytes.
        // SAFETY: the mapping is `len` bytes, writable, and nothing else references it.
        fill(unsafe { std::slice::from_raw_parts_mut(mapped.as_ptr().cast::<u8>(), len) });

        // 8. Unmap.
        // SAFETY: `mapped` came from the `mmap` above with this length.
        if let Err(e) = unsafe { munmap(mapped, len) } {
            // SAFETY: unmap failed, so the mapping is still ours to release with `cleanup_on_error`.
            unsafe { shm_posix::cleanup_on_error(&name, fd, None, len) };
            return Err(Error::transport(format!("munmap failed: {e}")));
        }

        // 9. Register the handle; the descriptor closes here, the name keeps the segment alive.
        drop(fd);
        let handle_id = self.next_handle;
        self.next_handle += 1;
        self.handles.insert(handle_id, KittyShmHandle { name });
        Ok(handle_id)
    }

    /// Prepare a native RGBA payload in a private, short-lived POSIX SHM object.
    pub(crate) fn prepare_native(&mut self, data: &[u8]) -> Result<(u64, CString)> {
        self.prepare_native_with(data.len(), |dst| dst.copy_from_slice(data))
    }

    /// `prepare_native` for `len` bytes written by `fill`.
    pub(crate) fn prepare_native_with(
        &mut self,
        len: usize,
        fill: impl FnOnce(&mut [u8]),
    ) -> Result<(u64, CString)> {
        if len == 0 {
            return Err(Error::invalid("native SHM payload must be non-empty"));
        }
        if len > u32::MAX as usize {
            return Err(Error::invalid("native SHM payload exceeds the u32 length bound"));
        }

        let name = CString::new(generate_shm_name())
            .map_err(|_| Error::invalid("native SHM name contains NUL"))?;
        if name.as_bytes().len() > 31 {
            return Err(Error::invalid("native SHM name exceeds the 31-byte Kitty bound"));
        }

        let handle = self.prepare_with(name.as_bytes(), len, 0o600, fill)?;
        Ok((handle, name))
    }

    /// Close a handle and optionally unlink its segment. Unknown handles are a no-op.
    pub(crate) fn release(&mut self, handle: u64, unlink: bool) -> Result<()> {
        if handle == 0 {
            return Ok(());
        }
        let Some(entry) = self.handles.remove(&handle) else {
            return Ok(());
        };
        if unlink {
            if let Err(e) = shm_unlink(entry.name.as_c_str()) {
                if e != nix::errno::Errno::ENOENT {
                    return Err(Error::transport(format!("shm_unlink failed: {e}")));
                }
            }
        }
        Ok(())
    }

    /// Whether the terminal has unlinked a registered segment.
    pub(crate) fn is_consumed(&self, handle: u64) -> Result<bool> {
        if handle == 0 {
            return Err(Error::invalid("invalid SHM handle"));
        }
        let Some(entry) = self.handles.get(&handle) else {
            return Err(Error::invalid(format!("unknown SHM handle {handle}")));
        };
        match shm_open(entry.name.as_c_str(), OFlag::O_RDONLY, Mode::empty()) {
            Ok(fd) => {
                drop(fd);
                Ok(false)
            }
            Err(nix::errno::Errno::ENOENT) => Ok(true),
            Err(error) => Err(Error::transport(format!("shm_open probe failed: {error}"))),
        }
    }

    /// Claim a ring slot and fill it with `data`.
    pub(crate) fn prepare_ring(&mut self, data: &[u8]) -> Result<(usize, CString)> {
        self.ring.acquire(data, &mut self.next_handle)
    }

    /// `prepare_ring` for `len` bytes written by `fill`.
    pub(crate) fn prepare_ring_with(
        &mut self,
        len: usize,
        fill: impl FnOnce(&mut [u8]),
    ) -> Result<(usize, CString)> {
        self.ring.acquire_with(len, &mut self.next_handle, fill)
    }

    /// Add a segment of `len` bytes, written by `fill`, to the presentation holding ring `slot`.
    pub(crate) fn append_ring_with(
        &mut self,
        slot: usize,
        len: usize,
        fill: impl FnOnce(&mut [u8]),
    ) -> Result<CString> {
        self.ring.append_with(slot, len, fill)
    }

    pub(crate) fn ring_mark_in_flight(&mut self, slot: usize) {
        self.ring.mark_in_flight(slot);
    }

    pub(crate) fn ring_fail_closed(&mut self, slot: usize) {
        self.ring.fail_closed(slot);
    }

    pub(crate) fn ring_is_drained(&self) -> bool {
        self.ring.is_drained()
    }

    #[cfg(test)]
    pub(crate) fn handle_count(&self) -> usize {
        self.handles.len()
    }

    /// Unlink and release every handle and every ring slot.
    pub(crate) fn cleanup_all(&mut self) {
        for (_, handle) in self.handles.drain() {
            let _ = shm_unlink(handle.name.as_c_str());
            // handle.fd is closed when dropped
        }
        self.ring.cleanup_all();
    }
}

impl Drop for ShmState {
    fn drop(&mut self) {
        self.cleanup_all();
    }
}

/// A context's SHM state, shared with the emergency registry below.
///
/// Lock order: the owning context, then this mutex. Nothing holding this mutex
/// ever takes the context lock or another `SharedShm`.
pub(crate) type SharedShm = Arc<Mutex<ShmState>>;

/// Lock `shm`, recovering from poison (a panic elsewhere must not wedge cleanup).
pub(crate) fn lock_shm(shm: &SharedShm) -> MutexGuard<'_, ShmState> {
    shm.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Every live `SharedShm` of one process, weakly: what `atexit` and the abort-path panic hook
/// reach, since they have no context in hand. It owns nothing; a context that drops removes
/// itself by dropping its `Arc`. The process has exactly one (`EMERGENCY`); the type exists so a
/// test can exercise the same code over a registry of its own, without reaching the segments of
/// every other context alive in the test binary.
pub(crate) struct EmergencyRegistry {
    live: Mutex<Vec<Weak<Mutex<ShmState>>>>,
}

impl EmergencyRegistry {
    pub(crate) const fn new() -> Self {
        Self { live: Mutex::new(Vec::new()) }
    }

    /// Create a SHM state and make it reachable through this registry.
    pub(crate) fn new_shared(&self) -> SharedShm {
        let shared: SharedShm = Arc::new(Mutex::new(ShmState::new()));
        let mut live = self.live.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        live.retain(|weak| weak.strong_count() > 0);
        live.push(Arc::downgrade(&shared));
        shared
    }

    /// Unlink and release everything every state of this registry still owns.
    ///
    /// `blocking` is true at process exit (no panicking thread can hold a lock) and false
    /// from the panic hook, which must not wait on a lock its own thread may hold.
    pub(crate) fn cleanup_all(&self, blocking: bool) {
        let live: Vec<SharedShm> = {
            let live = self.live.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            live.iter().filter_map(Weak::upgrade).collect()
        };
        for shm in live {
            if blocking {
                lock_shm(&shm).cleanup_all();
                continue;
            }
            match shm.try_lock() {
                Ok(mut state) => state.cleanup_all(),
                Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner().cleanup_all(),
                Err(TryLockError::WouldBlock) => {}
            }
        }
    }
}

// The process-wide registry: process-wide by nature, `atexit` and the panic hook have no context.
static EMERGENCY: EmergencyRegistry = EmergencyRegistry::new();

/// Create a context's SHM state and make it reachable to emergency cleanup.
pub(crate) fn new_shared() -> SharedShm {
    ensure_emergency_cleanup_registered();
    EMERGENCY.new_shared()
}

static EMERGENCY_CLEANUP_INIT: std::sync::Once = std::sync::Once::new();

extern "C" fn atexit_shm_cleanup() {
    EMERGENCY.cleanup_all(true);
}

/// Ensures the emergency C atexit handler and, where a panic ends the process, the panic hook
/// are registered. Thread-safe and executes exactly once per process.
pub(crate) fn ensure_emergency_cleanup_registered() {
    shm_posix::ensure_orphaned_shm_reaped();
    EMERGENCY_CLEANUP_INIT.call_once(|| {
        unsafe {
            nix::libc::atexit(atexit_shm_cleanup);
        }

        // `panic = "abort"` ends the process without unwinding and without running `atexit`,
        // so the hook is the last chance to unlink what the process owns. Where panics unwind
        // (tests, and the workspace's profiles) a panic is not the end: contexts
        // drop their segments as the stack unwinds, a caught panic must not unlink segments
        // that other contexts still have in flight, and `atexit` covers the actual exit.
        #[cfg(panic = "abort")]
        {
            let prev_hook = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |info| {
                // The panicking thread may itself hold a SHM lock: never block on it.
                EMERGENCY.cleanup_all(false);
                prev_hook(info);
            }));
        }
    });
}

#[cfg(test)]
#[path = "shm_tests.rs"]
mod tests;
