use super::*;
use nix::sys::stat::fstat;
use std::os::fd::AsRawFd;

static TEST_MUTEX: Mutex<()> = Mutex::new(());

/// Unique name per test invocation using process ID + monotonic counter.
fn unique_shm_name() -> String {
    use std::sync::atomic::{AtomicU32, Ordering as O};
    static CTR: AtomicU32 = AtomicU32::new(1);
    let n = CTR.fetch_add(1, O::Relaxed);
    format!("/vexart_test_{}_{}", std::process::id(), n)
}

/// Cleanup guard: ensures `shm_unlink` is called on drop (even on panic).
struct ShmCleanup(CString);
impl Drop for ShmCleanup {
    fn drop(&mut self) {
        let _ = shm_unlink(self.0.as_c_str());
    }
}

/// `ShmRingBuffer::acquire` with a handle counter derived from the ring itself.
fn acquire(ring: &mut ShmRingBuffer, data: &[u8]) -> Result<(usize, CString)> {
    let mut next = ring.slots().iter().map(|slot| slot.handle).max().unwrap_or(0) + 1;
    ring.acquire(data, &mut next)
}

#[test]
fn test_shm_prepare_invalid_args_returns_err() {
    let mut state = ShmState::new();
    let data = [0u8; 4];

    let empty_name = state.prepare(b"", &data, 0o600).unwrap_err();
    assert!(matches!(empty_name, Error::InvalidArg(_)), "empty name is invalid");

    let empty_data = state.prepare(b"/vexart_test_invalid", &[], 0o600).unwrap_err();
    assert!(matches!(empty_data, Error::InvalidArg(_)), "empty data is invalid");
    assert_eq!(state.handle_count(), 0);
}

#[test]
fn test_shm_prepare_release_roundtrip() {
    let name_str = unique_shm_name();
    let _guard = ShmCleanup(CString::new(name_str.clone()).unwrap());
    let mut state = ShmState::new();

    let data = vec![0xabu8; 4096];
    let handle = state.prepare(name_str.as_bytes(), &data, 0o600).expect("prepare");
    assert_ne!(handle, 0, "handle should be non-zero");

    // Release with unlink.
    state.release(handle, true).expect("release with unlink");

    // Re-prepare with same name: should succeed (segment was cleaned up).
    let handle2 = state
        .prepare(name_str.as_bytes(), &data, 0o600)
        .expect("second prepare after release");
    assert_ne!(handle2, 0, "second handle should be non-zero");

    state.release(handle2, true).expect("second release");
}

#[test]
fn test_shm_release_unknown_handle_returns_ok() {
    let mut state = ShmState::new();
    assert!(
        state.release(999_999_999, false).is_ok(),
        "unknown handle is an idempotent soft-fail"
    );
}

#[test]
fn test_shm_prepare_invalid_name_returns_err() {
    // Name with embedded NUL byte.
    let mut state = ShmState::new();
    let err = state.prepare(b"/vexart\x00test", &[0u8; 4], 0o600).unwrap_err();
    assert!(matches!(err, Error::InvalidArg(_)), "embedded NUL is invalid");
}

#[test]
fn native_prepare_uses_unique_private_payload_and_consumption_probe() {
    let _lock = TEST_MUTEX.lock().unwrap();
    let mut state = ShmState::new();
    let first = state.prepare_native(&[1, 2, 3, 4]).unwrap();
    let second = state.prepare_native(&[5, 6, 7, 8]).unwrap();
    assert_ne!(first.1, second.1);
    assert!(first.1.as_bytes().len() <= 31);
    assert!(second.1.as_bytes().len() <= 31);

    let fd = shm_open(first.1.as_c_str(), OFlag::O_RDONLY, Mode::empty()).unwrap();
    let metadata = fstat(fd.as_raw_fd()).unwrap();
    assert_eq!(metadata.st_mode & 0o777, 0o600);
    let mapped = unsafe {
        mmap(
            None,
            NonZeroUsize::new(4).unwrap(),
            ProtFlags::PROT_READ,
            MapFlags::MAP_SHARED,
            &fd,
            0,
        )
        .unwrap()
    };
    // SAFETY: the mapping is valid for exactly four bytes until munmap.
    let bytes = unsafe { std::slice::from_raw_parts(mapped.as_ptr().cast::<u8>(), 4) };
    assert_eq!(bytes, [1, 2, 3, 4]);
    unsafe { munmap(mapped, 4).unwrap() };
    drop(fd);
    assert_eq!(state.is_consumed(first.0), Ok(false));

    // A terminal consumes the object by unlinking its name while the
    // producer's descriptor remains registered and open.
    shm_unlink(first.1.as_c_str()).unwrap();
    assert_eq!(state.is_consumed(first.0), Ok(true));
    state.release(first.0, true).unwrap();
    state.release(second.0, true).unwrap();
}

#[test]
fn consumption_probe_rejects_unknown_handles() {
    let state = ShmState::new();
    assert!(matches!(state.is_consumed(0).unwrap_err(), Error::InvalidArg(_)));
    assert!(matches!(state.is_consumed(u64::MAX).unwrap_err(), Error::InvalidArg(_)));
}

#[test]
fn test_generate_shm_name_monotonic_and_bounded() {
    let name1 = generate_shm_name();
    let name2 = generate_shm_name();
    assert_ne!(name1, name2);
    assert!(name1.starts_with("/vx-"));
    assert!(name2.starts_with("/vx-"));
    assert!(name1.len() <= 31);
    assert!(name2.len() <= 31);
}

#[test]
fn test_emergency_cleanup_unlinks_all_handles() {
    let _lock = TEST_MUTEX.lock().unwrap();
    let name_str = unique_shm_name();
    let data = vec![0x5au8; 64];
    // A registry of its own: the process-wide one holds every context alive in this test
    // binary, and unlinking their segments from here would break whichever tests run beside.
    let registry = EmergencyRegistry::new();
    let shared = registry.new_shared();
    let handle = lock_shm(&shared).prepare(name_str.as_bytes(), &data, 0o600).unwrap();
    assert_ne!(handle, 0);

    let c_name = CString::new(name_str).unwrap();
    let probe = shm_open(c_name.as_c_str(), OFlag::O_RDONLY, Mode::empty());
    assert!(probe.is_ok());
    drop(probe);

    registry.cleanup_all(true);

    let probe_after = shm_open(c_name.as_c_str(), OFlag::O_RDONLY, Mode::empty());
    assert!(matches!(probe_after, Err(nix::errno::Errno::ENOENT)));
}

#[test]
fn test_dropping_state_unlinks_owned_segments() {
    let _lock = TEST_MUTEX.lock().unwrap();
    let name_str = unique_shm_name();
    let mut state = ShmState::new();
    state.prepare(name_str.as_bytes(), &[7u8; 32], 0o600).unwrap();
    let (_, ring_name) = state.prepare_ring(&[9u8; 32]).unwrap();
    let c_name = CString::new(name_str).unwrap();
    assert!(shm_open(c_name.as_c_str(), OFlag::O_RDONLY, Mode::empty()).is_ok());
    assert!(shm_open(ring_name.as_c_str(), OFlag::O_RDONLY, Mode::empty()).is_ok());

    drop(state);

    assert!(matches!(
        shm_open(c_name.as_c_str(), OFlag::O_RDONLY, Mode::empty()),
        Err(nix::errno::Errno::ENOENT)
    ));
    assert!(matches!(
        shm_open(ring_name.as_c_str(), OFlag::O_RDONLY, Mode::empty()),
        Err(nix::errno::Errno::ENOENT)
    ));
}

/// A presentation of several segments (a frame of patches) is one slot: it stays claimed until
/// the terminal has unlinked every one of its segments, each segment has a name of its own, and
/// failing it unlinks all of them.
#[test]
fn test_ring_slot_holds_every_segment_of_a_presentation_until_all_are_read() {
    let mut ring = ShmRingBuffer::new();
    let mut next = 1u64;
    let (slot, first) = ring.acquire_with(8, &mut next, |dst| dst.fill(1)).expect("first segment");
    let second = ring.append_with(slot, 16, |dst| dst.fill(2)).expect("second segment");
    let third = ring.append_with(slot, 24, |dst| dst.fill(3)).expect("third segment");
    let names = [first.clone(), second.clone(), third.clone()];
    assert_eq!(ring.slots()[slot].names, names.to_vec());
    assert!(names.iter().enumerate().all(|(i, a)| names.iter().skip(i + 1).all(|b| a != b)), "distinct names");
    // Two more slots, claimed whole, leave the ring with one slot (this one) in flight and busy.
    let (other_a, _) = acquire(&mut ring, &[1, 2, 3, 4]).unwrap();
    let (other_b, _) = acquire(&mut ring, &[1, 2, 3, 4]).unwrap();
    assert_ne!(other_a, slot);
    assert_ne!(other_b, slot);
    for name in [&first, &second] {
        shm_unlink(name.as_c_str()).unwrap();
    }
    assert!(!ring.is_drained());
    // The third segment is still unread: this slot cannot be reused, and with the others claimed
    // there is no slot for a fourth presentation.
    shm_unlink(ring.slots()[other_a].names[0].as_c_str()).unwrap();
    shm_unlink(ring.slots()[other_b].names[0].as_c_str()).unwrap();
    assert!(!ring.is_drained(), "one unread segment keeps the ring undrained");
    let (reused, _) = acquire(&mut ring, &[9, 9, 9, 9]).expect("a drained slot is free");
    assert_ne!(reused, slot, "the slot with an unread segment is not reused");
    // Failing the presentation unlinks what is left of it.
    ring.fail_closed(slot);
    assert!(ring.slots()[slot].names.is_empty());
    assert!(shm_open(third.as_c_str(), OFlag::O_RDONLY, Mode::empty()).is_err(), "the unread segment was unlinked");
    ring.cleanup_all();
}

#[test]
fn test_ring_buffer_advances_and_recycles_slots() {
    let mut ring = ShmRingBuffer::new();
    let payload_a = [1u8, 2, 3, 4];
    let payload_b = [5u8, 6, 7, 8];
    let payload_c = [9u8, 10, 11, 12];
    let payload_d = [13u8, 14, 15, 16];

    // Slot 0
    let (s0, name0) = acquire(&mut ring, &payload_a).expect("acquire slot 0");
    assert_eq!(s0, 0);
    let g0 = ring.slots()[0].generation;
    assert!(name0.to_str().unwrap().contains(&format!("-s0-g{g0:x}")));
    assert!(shm_open(name0.as_c_str(), OFlag::O_RDONLY, Mode::empty()).is_ok());

    // Slot 1
    let (s1, name1) = acquire(&mut ring, &payload_b).expect("acquire slot 1");
    assert_eq!(s1, 1);
    let g1 = ring.slots()[1].generation;
    assert!(name1.to_str().unwrap().contains(&format!("-s1-g{g1:x}")));
    assert!(shm_open(name1.as_c_str(), OFlag::O_RDONLY, Mode::empty()).is_ok());

    // Slot 2
    let (s2, name2) = acquire(&mut ring, &payload_c).expect("acquire slot 2");
    assert_eq!(s2, 2);
    let g2 = ring.slots()[2].generation;
    assert!(name2.to_str().unwrap().contains(&format!("-s2-g{g2:x}")));
    assert!(shm_open(name2.as_c_str(), OFlag::O_RDONLY, Mode::empty()).is_ok());

    // All 3 exist simultaneously
    assert!(shm_open(name0.as_c_str(), OFlag::O_RDONLY, Mode::empty()).is_ok());
    assert!(shm_open(name1.as_c_str(), OFlag::O_RDONLY, Mode::empty()).is_ok());
    assert!(shm_open(name2.as_c_str(), OFlag::O_RDONLY, Mode::empty()).is_ok());

    // A fourth producer must leave all three pending names untouched.
    assert!(acquire(&mut ring, &payload_d).is_err());
    assert!(shm_open(name0.as_c_str(), OFlag::O_RDONLY, Mode::empty()).is_ok());
    assert!(shm_open(name1.as_c_str(), OFlag::O_RDONLY, Mode::empty()).is_ok());
    assert!(shm_open(name2.as_c_str(), OFlag::O_RDONLY, Mode::empty()).is_ok());
    // The real consumer reads then unlinks. Only now is slot 0 reusable.
    shm_unlink(name0.as_c_str()).unwrap();
    let (s3, name3) = acquire(&mut ring, &payload_d).expect("acquire slot 0 gen 2");
    assert_eq!(s3, 0);
    let g3 = ring.slots()[0].generation;
    assert!(g3 > g2, "a new segment takes a name no earlier segment of the process had");
    assert!(name3.to_str().unwrap().contains(&format!("-s0-g{g3:x}")));
    assert_ne!(name0, name3);

    // Name 0 must now be unlinked (ENOENT)!
    let probe_old = shm_open(name0.as_c_str(), OFlag::O_RDONLY, Mode::empty());
    assert!(matches!(probe_old, Err(nix::errno::Errno::ENOENT)));

    // Name 3 (new generation of slot 0) must exist!
    assert!(shm_open(name3.as_c_str(), OFlag::O_RDONLY, Mode::empty()).is_ok());

    // Slots 1 and 2 still exist
    assert!(shm_open(name1.as_c_str(), OFlag::O_RDONLY, Mode::empty()).is_ok());
    assert!(shm_open(name2.as_c_str(), OFlag::O_RDONLY, Mode::empty()).is_ok());

    // Cleanup all
    ring.cleanup_all();
    assert!(matches!(shm_open(name1.as_c_str(), OFlag::O_RDONLY, Mode::empty()), Err(nix::errno::Errno::ENOENT)));
    assert!(matches!(shm_open(name2.as_c_str(), OFlag::O_RDONLY, Mode::empty()), Err(nix::errno::Errno::ENOENT)));
    assert!(matches!(shm_open(name3.as_c_str(), OFlag::O_RDONLY, Mode::empty()), Err(nix::errno::Errno::ENOENT)));
}

#[test]
fn test_ring_buffer_bounds_total_files_to_n() {
    let mut ring = ShmRingBuffer::new();
    let mut all_names: Vec<CString> = Vec::new();

    // Run through 15 acquisitions (5 cycles of N=3)
    for i in 0..15 {
        let data = vec![i as u8; 64];
        if i >= SHM_RING_SLOTS {
            // A terminal acknowledges this older generation by unlinking.
            shm_unlink(all_names[i - SHM_RING_SLOTS].as_c_str()).unwrap();
        }
        let (slot, name) = acquire(&mut ring, &data).expect("acquire");
        assert_eq!(slot, i % SHM_RING_SLOTS);
        all_names.push(name);

        // Count how many files currently exist in SHM across all generated names
        let mut existing_count = 0;
        for n in &all_names {
            if let Ok(fd) = shm_open(n.as_c_str(), OFlag::O_RDONLY, Mode::empty()) {
                existing_count += 1;
                drop(fd);
            }
        }
        assert!(
            existing_count <= SHM_RING_SLOTS,
            "SHM files ({existing_count}) exceeded ring slots ({SHM_RING_SLOTS}) at step {i}"
        );
    }

    // Cleanup all
    ring.cleanup_all();
    let remaining = all_names
        .iter()
        .filter(|n| shm_open(n.as_c_str(), OFlag::O_RDONLY, Mode::empty()).is_ok())
        .count();
    assert_eq!(
        remaining, 0,
        "All ring buffer segments should be unlinked after cleanup"
    );
}

#[test]
fn test_ring_buffer_fail_closed_unlinks_immediately() {
    let mut ring = ShmRingBuffer::new();
    let data = [42u8; 16];
    let (slot, name) = acquire(&mut ring, &data).expect("acquire");
    assert!(shm_open(name.as_c_str(), OFlag::O_RDONLY, Mode::empty()).is_ok());
    assert!(ring.slots()[slot].in_use);

    ring.fail_closed(slot);
    let probe = shm_open(name.as_c_str(), OFlag::O_RDONLY, Mode::empty());
    assert!(matches!(probe, Err(nix::errno::Errno::ENOENT)));
    assert!(!ring.slots()[slot].in_use);
}

#[test]
fn test_state_ring_prepare_and_cleanup_all() {
    let _lock = TEST_MUTEX.lock().unwrap();
    let data = [99u8; 32];
    let mut state = ShmState::new();
    let (slot0, name0) = state.prepare_ring(&data).expect("acquire 0");
    state.ring_mark_in_flight(slot0);
    assert!(shm_open(name0.as_c_str(), OFlag::O_RDONLY, Mode::empty()).is_ok());

    let (slot1, name1) = state.prepare_ring(&data).expect("acquire 1");
    state.ring_mark_in_flight(slot1);
    assert!(shm_open(name1.as_c_str(), OFlag::O_RDONLY, Mode::empty()).is_ok());

    state.cleanup_all();

    assert!(matches!(
        shm_open(name0.as_c_str(), OFlag::O_RDONLY, Mode::empty()),
        Err(nix::errno::Errno::ENOENT)
    ));
    assert!(matches!(
        shm_open(name1.as_c_str(), OFlag::O_RDONLY, Mode::empty()),
        Err(nix::errno::Errno::ENOENT)
    ));
}

#[test]
fn test_ring_buffer_name_under_31_bytes_for_large_values() {
    let mut slot = ShmRingSlot::new(2);
    slot.generation = 0xffff_ffff_u64;
    let pid = std::process::id();
    let name_str = format!(
        "/vx-{pid:x}-s{:x}-g{:x}",
        slot.slot_index,
        (slot.generation & 0xffff_ffff) as u32
    );
    assert!(name_str.len() <= 31);
}

#[test]
fn test_ring_buffer_saturation_returns_err_shm_ring_full() {
    let mut ring = ShmRingBuffer::new();
    assert!(ring.is_drained());

    let p0 = [1u8; 16];
    let p1 = [2u8; 16];
    let p2 = [3u8; 16];
    let p3 = [4u8; 16];

    let (_, name0) = acquire(&mut ring, &p0).expect("slot 0");
    let (_, name1) = acquire(&mut ring, &p1).expect("slot 1");
    let (_, name2) = acquire(&mut ring, &p2).expect("slot 2");

    assert!(!ring.is_drained());

    // Saturated: all 3 slots still awaiting terminal consumption
    let err = acquire(&mut ring, &p3);
    assert_eq!(err.unwrap_err(), Error::ShmRingFull);

    // Terminal unlinks slot 0
    shm_unlink(name0.as_c_str()).unwrap();
    assert!(!ring.is_drained()); // slots 1 and 2 still active

    // Now acquire succeeds into slot 0
    let (slot_recycled, name_recycled) = acquire(&mut ring, &p3).expect("recycled slot 0");
    assert_eq!(slot_recycled, 0);

    // Clean up remaining
    shm_unlink(name1.as_c_str()).unwrap();
    shm_unlink(name2.as_c_str()).unwrap();
    shm_unlink(name_recycled.as_c_str()).unwrap();
    assert!(ring.is_drained());
}

#[test]
fn test_ring_segment_outlives_the_acquire_with_nothing_of_ours_attached() {
    // A slot keeps only the segment's name: no descriptor and no mapping, so once the
    // terminal unlinks the segment its pages are free (a lingering fd or mapping would pin them).
    let mut ring = ShmRingBuffer::new();
    let payload: Vec<u8> = (0..64u8).collect();
    let (slot, name) = acquire(&mut ring, &payload).expect("acquire");

    // The segment is readable by name after acquire returned.
    let fd = shm_open(name.as_c_str(), OFlag::O_RDONLY, Mode::empty()).expect("segment persists by name");
    let size = std::mem::size_of::<u8>() * payload.len();
    let mapped = unsafe {
        mmap(
            None,
            std::num::NonZeroUsize::new(size).unwrap(),
            ProtFlags::PROT_READ,
            MapFlags::MAP_SHARED,
            &fd,
            0,
        )
    }
    .expect("map segment");
    let seen = unsafe { std::slice::from_raw_parts(mapped.as_ptr() as *const u8, size) }.to_vec();
    unsafe { munmap(mapped, size) }.unwrap();
    drop(fd);
    assert_eq!(seen, payload);
    assert_eq!(ring.slots()[slot].names, vec![name.clone()]);

    shm_unlink(name.as_c_str()).unwrap();
    // Reusing the slot with a different size works without any remap bookkeeping.
    let bigger = vec![0x99u8; 4096];
    let (_s1, n1) = acquire(&mut ring, &bigger).unwrap();
    let (_s2, n2) = acquire(&mut ring, &bigger).unwrap();
    shm_unlink(n1.as_c_str()).unwrap();
    shm_unlink(n2.as_c_str()).unwrap();
    let (reused, n3) = acquire(&mut ring, &bigger).unwrap();
    assert_eq!(reused, slot);
    shm_unlink(n3.as_c_str()).unwrap();
    ring.cleanup_all();
    assert!(ring.is_drained());
}

#[test]
fn test_reap_orphaned_shm_segments() {
    let _lock = TEST_MUTEX.lock().unwrap();

    let orphan_pid = 9_999_999u32;
    let orphan_name = format!("/vx-{orphan_pid:x}-1");
    let orphan_cname = CString::new(orphan_name.clone()).unwrap();

    let orphan_fd = shm_open(
        orphan_cname.as_c_str(),
        OFlag::O_CREAT | OFlag::O_RDWR,
        Mode::from_bits_truncate(0o600),
    )
    .expect("shm_open orphan segment");
    drop(orphan_fd);

    let my_pid = std::process::id();
    let my_name = format!("/vx-{my_pid:x}-1");
    let my_cname = CString::new(my_name.clone()).unwrap();

    let my_fd = shm_open(
        my_cname.as_c_str(),
        OFlag::O_CREAT | OFlag::O_RDWR,
        Mode::from_bits_truncate(0o600),
    )
    .expect("shm_open current process segment");
    drop(my_fd);

    let temp_dir_opt = if !std::path::Path::new("/dev/shm").exists() {
        let temp_dir = std::env::temp_dir().join(format!("vexart_test_reaper_{}", my_pid));
        let _ = std::fs::create_dir_all(&temp_dir);
        let orphan_file = temp_dir.join(format!("vx-{orphan_pid:x}-1"));
        let my_file = temp_dir.join(format!("vx-{my_pid:x}-1"));
        std::fs::write(&orphan_file, b"").unwrap();
        std::fs::write(&my_file, b"").unwrap();
        std::env::set_var("VEXART_SHM_DIR", &temp_dir);
        Some((temp_dir, orphan_file, my_file))
    } else {
        None
    };

    reap_orphaned_shm_segments();

    if let Some((temp_dir, orphan_file, my_file)) = temp_dir_opt {
        std::env::remove_var("VEXART_SHM_DIR");
        assert!(!orphan_file.exists(), "Orphan file in directory should be unlinked");
        assert!(my_file.exists(), "Current process file in directory should be preserved");
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    // Verify orphan segment was unlinked from SHM
    let probe_orphan = shm_open(orphan_cname.as_c_str(), OFlag::O_RDONLY, Mode::empty());
    assert!(
        matches!(probe_orphan, Err(nix::errno::Errno::ENOENT)),
        "Orphaned SHM segment should have been unlinked"
    );

    // Verify current process segment was NOT unlinked
    let probe_my = shm_open(my_cname.as_c_str(), OFlag::O_RDONLY, Mode::empty());
    assert!(
        probe_my.is_ok(),
        "Current process SHM segment must NOT be unlinked"
    );

    // Clean up current process segment
    let _ = shm_unlink(my_cname.as_c_str());
}

#[test]
fn test_reap_orphaned_shm_preserves_live_external_pid() {
    let temp_dir = std::env::temp_dir().join(format!("vexart_test_reaper_live_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&temp_dir);

    // PID 1 is always alive on POSIX systems (launchd on macOS, init/systemd on Linux)
    let live_file = temp_dir.join("vx-1-1");
    std::fs::write(&live_file, b"live").unwrap();

    let invalid_format_file = temp_dir.join("vx-nothex-1");
    std::fs::write(&invalid_format_file, b"invalid").unwrap();

    let non_vx_file = temp_dir.join("unrelated.txt");
    std::fs::write(&non_vx_file, b"unrelated").unwrap();

    reap_orphaned_shm_segments_in_dir(&temp_dir);

    assert!(live_file.exists(), "Segment from live PID 1 must NOT be reaped");
    assert!(invalid_format_file.exists(), "Invalid format file must NOT be reaped");
    assert!(non_vx_file.exists(), "Unrelated file must NOT be reaped");

    let _ = std::fs::remove_dir_all(&temp_dir);
}

/// The names two rings of one process create never meet, however far either runs: a ring that
/// outran a fixed per-ring stride of generations used to reach the names of a ring created
/// later and unlink its in-flight segment before creating its own.
#[test]
fn test_rings_of_one_process_never_share_a_segment_name() {
    let mut first = ShmRingBuffer::new();
    let mut second = ShmRingBuffer::new();
    let (_, held) = acquire(&mut second, &[2u8; 16]).expect("the second ring's frame");
    let mut seen = std::collections::HashSet::new();
    seen.insert(held.clone());
    for round in 0..4000 {
        let (_, name) = acquire(&mut first, &[1u8; 16]).expect("the first ring's frame");
        assert!(seen.insert(name.clone()), "round {round}: {name:?} was already a segment name of this process");
        assert!(
            shm_open(held.as_c_str(), OFlag::O_RDONLY, Mode::empty()).is_ok(),
            "round {round}: the second ring's segment vanished while the first ring ran"
        );
        // The terminal consumes the frame at once.
        shm_unlink(name.as_c_str()).unwrap();
    }
    second.cleanup_all();
}
