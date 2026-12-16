// native/vexart-core/src/kitty/shm_posix.rs
// POSIX shared memory primitives, safe syscall wrappers, and handle registry.

use std::ffi::{c_void, CStr, CString};
use std::num::NonZeroUsize;
use std::os::fd::OwnedFd;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::LazyLock;
use std::time::{SystemTime, UNIX_EPOCH};

use nix::fcntl::OFlag;
use nix::sys::mman::{mmap, munmap, shm_open, shm_unlink, MapFlags, ProtFlags};
use nix::sys::stat::Mode;
use nix::unistd::ftruncate;


// ─── POSIX syscall wrappers ────────────────────────────────────────────────

pub(crate) fn posix_shm_open(
    name: &CStr,
    flags: OFlag,
    mode: Mode,
) -> Result<OwnedFd, nix::errno::Errno> {
    shm_open(name, flags, mode)
}

pub(crate) fn posix_shm_unlink(name: &CStr) -> Result<(), nix::errno::Errno> {
    shm_unlink(name)
}

pub(crate) fn posix_shm_probe(name: &CStr) -> Result<bool, nix::errno::Errno> {
    match shm_open(name, OFlag::O_RDONLY, Mode::empty()) {
        Ok(_) => Ok(true),
        Err(nix::errno::Errno::ENOENT) => Ok(false),
        Err(err) => Err(err),
    }
}

pub(crate) fn posix_ftruncate(fd: &OwnedFd, length: usize) -> Result<(), nix::errno::Errno> {
    ftruncate(fd, length as nix::libc::off_t)
}

pub(crate) unsafe fn posix_mmap_shared(
    size: NonZeroUsize,
    fd: &OwnedFd,
) -> Result<NonNull<c_void>, nix::errno::Errno> {
    // SAFETY: `addr` is `None`, so the kernel picks a fresh range and no existing mapping is
    // replaced; `fd` is a live descriptor owned by the caller; the new mapping's lifetime is
    // the caller's (it must `posix_munmap` it).
    unsafe {
        mmap(
            None,
            size,
            ProtFlags::PROT_READ | ProtFlags::PROT_WRITE,
            MapFlags::MAP_SHARED,
            fd,
            0,
        )
    }
}


pub(crate) unsafe fn posix_munmap(addr: NonNull<c_void>, size: usize) -> Result<(), nix::errno::Errno> {
    // SAFETY: the caller passes a mapping returned by `posix_mmap_shared` with its original
    // size, not yet unmapped, and no reference into it outlives this call.
    unsafe { munmap(addr, size) }
}

// ─── Handle registry ──────────────────────────────────────────────────────

/// A POSIX SHM segment this context created and has not released. Only the name is kept:
/// a descriptor held on an unlinked segment would keep its pages alive after the terminal
/// consumed it.
pub(crate) struct KittyShmHandle {
    pub(crate) name: CString,
}

// Process-wide on purpose: segment names live in the kernel's SHM namespace, which is shared by
// every context in the process, so the name counter must be too.
pub(crate) static NEXT_KITTY_SHM_NAME: LazyLock<AtomicU64> = LazyLock::new(|| {
    let seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos() as u64);
    AtomicU64::new(seed)
});

pub(crate) static REAPER_ONCE: std::sync::Once = std::sync::Once::new();

/// Clean up orphaned POSIX SHM segments left by terminated Vexart processes.
///
/// On platforms with /dev/shm (Linux), scans the directory for vx-* files,
/// extracts the PID, probes whether the process is still alive using kill(pid, 0),
/// and unlinks segments belonging to dead processes (ESRCH).
pub(crate) fn reap_orphaned_shm_segments() {
    let shm_dir = std::env::var("VEXART_SHM_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| std::path::PathBuf::from("/dev/shm"));
    reap_orphaned_shm_segments_in_dir(&shm_dir);
}

/// Helper that sweeps a specific directory for orphaned vx-* segments.
pub(crate) fn reap_orphaned_shm_segments_in_dir(dir: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };

    let current_pid = std::process::id();

    for entry in entries.flatten() {
        let name = entry.file_name();
        let filename = name.to_string_lossy();
        if !filename.starts_with("vx-") {
            continue;
        }

        let after_prefix = &filename["vx-".len()..];
        if !after_prefix.contains('-') {
            continue;
        }
        let pid_hex = after_prefix.split('-').next().unwrap_or("");
        let Ok(pid) = u32::from_str_radix(pid_hex, 16) else {
            continue;
        };

        if pid == 0 || pid == current_pid {
            continue;
        }

        let is_dead = unsafe {
            let res = nix::libc::kill(pid as nix::libc::pid_t, 0);
            if res == -1 {
                let errno = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
                errno == nix::libc::ESRCH
            } else {
                false
            }
        };

        if is_dead {
            if let Ok(cname) = CString::new(format!("/{}", filename)) {
                let _ = posix_shm_unlink(cname.as_c_str());
            }
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Ensures the orphaned SHM reaper runs at most once per process.
pub(crate) fn ensure_orphaned_shm_reaped() {
    REAPER_ONCE.call_once(|| {
        reap_orphaned_shm_segments();
    });
}

/// Generate a unique monotonic POSIX SHM name for a frame or layer segment.
/// Uses the pattern `/vx-{pid:x}-{counter:x}` which fits within the 31-byte
/// POSIX and Kitty limits and eliminates collision races between frames.
pub(crate) fn generate_shm_name() -> String {
    let counter = NEXT_KITTY_SHM_NAME.fetch_add(1, Ordering::Relaxed);
    format!("/vx-{pid:x}-{counter:x}", pid = std::process::id())
}

/// Best-effort cleanup on prepare error paths.
pub(crate) unsafe fn cleanup_on_error(
    name: &CString,
    _fd: OwnedFd, // dropped here → auto-closes
    mapped: Option<NonNull<c_void>>,
    size: usize,
) {
    if let Some(addr) = mapped {
        let _ = unsafe { munmap(addr, size) };
    }
    let _ = shm_unlink(name.as_c_str());
}

