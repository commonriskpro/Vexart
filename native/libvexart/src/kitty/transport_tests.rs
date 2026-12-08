use super::*;
use std::mem;
use std::sync::{Mutex, MutexGuard};

// The SHM ring and its cleanup are process-global; tests that emit through it
// or reset it run one at a time.
static RING_TEST_LOCK: Mutex<()> = Mutex::new(());

fn ring_guard() -> MutexGuard<'static, ()> {
    RING_TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn force_write_failure(value: bool) {
    FORCE_WRITE_FAILURE.with(|failure| failure.set(value));
}

fn force_animation_support(value: Option<bool>) {
    FORCE_ANIMATION_SUPPORT.with(|c| c.set(value));
}

fn reset_hash_scan_count() {
    RGBA_HASH_SCANS.with(|scans| scans.set(0));
}

fn hash_scan_count() -> usize {
    RGBA_HASH_SCANS.with(|scans| scans.get())
}

#[test]
fn test_set_transport_mode_valid() {
    assert_eq!(set_transport_mode(0), OK);
    assert_eq!(set_transport_mode(2), OK);
}

#[test]
fn test_set_transport_mode_invalid() {
    assert_eq!(set_transport_mode(1), ERR_INVALID_ARG);
    assert_eq!(set_transport_mode(3), ERR_INVALID_ARG);
    assert_eq!(set_transport_mode(99), ERR_INVALID_ARG);
}

#[test]
fn test_transport_mode_thread_local() {
    // Set to shm (2), verify it reads back correctly.
    set_transport_mode(2);
    let mode = TRANSPORT_MODE.with(|c| c.get());
    assert_eq!(mode, 2);
    // Reset to direct.
    set_transport_mode(0);
    let mode = TRANSPORT_MODE.with(|c| c.get());
    assert_eq!(mode, 0);
}

#[test]
fn test_shm_compression_defaults_to_raw() {
    assert!(!shm_compression_enabled_value(None));
}

#[test]
fn test_shm_compression_can_be_forced() {
    assert!(shm_compression_enabled_value(Some("1".to_string())));
    assert!(shm_compression_enabled_value(Some("true".to_string())));
    assert!(shm_compression_enabled_value(Some("on".to_string())));
}

#[test]
fn test_shm_compression_rejects_disabled_values() {
    assert!(!shm_compression_enabled_value(Some("0".to_string())));
    assert!(!shm_compression_enabled_value(Some("false".to_string())));
    assert!(!shm_compression_enabled_value(Some("off".to_string())));
}

#[test]
fn test_failed_output_does_not_advance_frame() {
    let image_id = 40_004;
    let rgba = [0x10, 0x20, 0x30, 0xff];
    force_write_failure(true);

    assert_eq!(
        emit_direct_rgba_at(&rgba, 1, 1, image_id, 0, 0, 0),
        ERR_KITTY_TRANSPORT
    );
    assert!(image_frame(image_id).is_none());

    force_write_failure(false);
    forget_image_frame(image_id);
}

#[test]
fn test_shm_write_failure_unlinks_segment_fail_closed() {
    let _guard = ring_guard();
    let image_id = 40_010;
    let rgba = [0x10, 0x20, 0x30, 0xff];
    force_write_failure(true);

    let (rc, _) = emit_shm_rgba_at_with_stats(&rgba, 1, 1, image_id, 0, 0, 0);
    assert_eq!(rc, ERR_KITTY_TRANSPORT);

    // Region in SHM mode (mode 2)
    let (rc_region, _) = emit_region_rgba_with_stats(&rgba, image_id, 0, 0, 1, 1, 2);
    assert_eq!(rc_region, ERR_KITTY_TRANSPORT);

    force_write_failure(false);
    forget_image_frame(image_id);
    cleanup_shm_on_shutdown();
}

#[test]
fn test_delete_clears_frame_and_geometry() {
    let image_id = 40_005;
    let rgba = [0x10, 0x20, 0x30, 0xff];
    let digest = payload_hash(&rgba, 1, 1, 0, 0, 0);
    record_image_frame(image_id, None);
    record_image_geometry(image_id, 1, 1);
    record_payload(image_id, digest);

    forget_image_frame(image_id);

    assert!(image_frame(image_id).is_none());
    assert!(!payload_unchanged(image_id, digest));
    assert!(image_geometry(image_id).is_none());
}

#[test]
fn test_identical_payload_skips_direct_output() {
    let image_id = 40_001;
    let rgba = [0x10, 0x20, 0x30, 0xff];
    let digest = payload_hash(&rgba, 1, 1, 2, 3, 4);
    force_write_failure(true);
    record_image_frame(image_id, None);
    record_image_geometry(image_id, 1, 1);
    record_payload(image_id, digest);

    assert_eq!(emit_direct_rgba_at(&rgba, 1, 1, image_id, 2, 3, 4), OK);

    force_write_failure(false);
    forget_image_frame(image_id);
}

#[test]
fn test_changed_pixels_attempt_output_and_keep_previous_digest_on_failure() {
    let image_id = 40_002;
    let previous = [0x10, 0x20, 0x30, 0xff];
    let changed = [0x11, 0x20, 0x30, 0xff];
    let previous_digest = payload_hash(&previous, 1, 1, 2, 3, 4);
    let changed_digest = payload_hash(&changed, 1, 1, 2, 3, 4);
    record_image_frame(image_id, None);
    record_image_geometry(image_id, 1, 1);
    record_payload(image_id, previous_digest);
    force_write_failure(true);

    assert_eq!(
        emit_direct_rgba_at(&changed, 1, 1, image_id, 2, 3, 4),
        ERR_KITTY_TRANSPORT
    );
    assert!(!payload_unchanged(image_id, changed_digest));
    assert!(payload_unchanged(image_id, previous_digest));

    force_write_failure(false);
    forget_image_frame(image_id);
}

#[test]
fn test_changed_metadata_attempts_output() {
    let image_id = 40_003;
    let rgba = [0x10, 0x20, 0x30, 0xff];
    let previous_digest = payload_hash(&rgba, 1, 1, 2, 3, 4);
    let changed_digest = payload_hash(&rgba, 1, 1, 2, 4, 4);
    record_image_frame(image_id, None);
    record_image_geometry(image_id, 1, 1);
    record_payload(image_id, previous_digest);
    force_write_failure(true);

    assert_eq!(
        emit_direct_rgba_at(&rgba, 1, 1, image_id, 2, 4, 4),
        ERR_KITTY_TRANSPORT
    );
    assert!(!payload_unchanged(image_id, changed_digest));
    assert!(payload_unchanged(image_id, previous_digest));

    force_write_failure(false);
    forget_image_frame(image_id);
}

#[test]
fn test_failed_output_does_not_commit_digest() {
    let image_id = 40_004;
    let rgba = [0x10, 0x20, 0x30, 0xff];
    let digest = payload_hash(&rgba, 1, 1, 0, 0, 0);
    force_write_failure(true);

    assert_eq!(
        emit_direct_rgba_at(&rgba, 1, 1, image_id, 0, 0, 0),
        ERR_KITTY_TRANSPORT
    );
    assert!(!payload_unchanged(image_id, digest));
    assert!(image_frame(image_id).is_none());

    force_write_failure(false);
    forget_image_frame(image_id);
}

#[test]
fn test_payload_cache_consumes_one_rgba_scan_per_attempt() {
    let _guard = ring_guard();
    let image_id = 40_006;
    let previous = [0x10, 0x20, 0x30, 0xff];
    let changed = [0x11, 0x20, 0x30, 0xff];
    let previous_digest = payload_hash(&previous, 1, 1, 0, 0, 0);
    record_image_frame(image_id, None);
    record_image_geometry(image_id, 1, 1);
    record_payload(image_id, previous_digest);
    reset_hash_scan_count();
    force_write_failure(false);

    assert_eq!(emit_direct_rgba_at(&changed, 1, 1, image_id, 0, 0, 0), OK);
    assert_eq!(hash_scan_count(), 1);

    // SHM mode hashes the RGBA buffer exactly once per emit attempt.
    reset_hash_scan_count();
    let _ = emit_shm_rgba_at_with_stats(&changed, 1, 1, image_id, 0, 0, 0);
    assert_eq!(hash_scan_count(), 1);

    forget_image_frame(image_id);
    cleanup_shm_on_shutdown();
}

#[test]
fn test_dimension_change_requires_full_transmit() {
    let image_id = 40_007;
    force_animation_support(Some(true));
    record_image_frame(image_id, None);
    record_image_geometry(image_id, 200, 120);

    assert!(!needs_full_transmit(image_id, 200, 120));
    assert!(needs_full_transmit(image_id, 320, 180));

    forget_image_frame(image_id);
    force_animation_support(None);
}

#[test]
fn test_animation_disabled_by_default_requires_full_transmit() {
    let image_id = 40_011;
    record_image_frame(image_id, None);
    record_image_geometry(image_id, 200, 120);

    assert!(needs_full_transmit(image_id, 200, 120));

    forget_image_frame(image_id);
}

#[test]
fn test_failed_resize_transmit_preserves_previous_geometry() {
    let image_id = 40_008;
    let previous = [0x10, 0x20, 0x30, 0xff];
    let previous_digest = payload_hash(&previous, 1, 1, 0, 0, 0);
    record_image_frame(image_id, None);
    record_image_geometry(image_id, 1, 1);
    record_payload(image_id, previous_digest);
    force_write_failure(true);

    assert_eq!(
        emit_direct_rgba_at(
            &[0x11, 0x20, 0x30, 0xff, 0x11, 0x20, 0x30, 0xff,],
            2,
            1,
            image_id,
            0,
            0,
            0,
        ),
        ERR_KITTY_TRANSPORT
    );
    assert_eq!(image_frame(image_id), Some(1));
    assert_eq!(image_geometry(image_id), Some((1, 1)));
    assert!(payload_unchanged(image_id, previous_digest));

    force_write_failure(false);
    forget_image_frame(image_id);
}

#[test]
fn test_region_patch_does_not_replace_root_geometry() {
    let image_id = 40_009;
    record_image_frame(image_id, None);
    record_image_geometry(image_id, 200, 120);
    force_write_failure(false);

    let result =
        emit_region_rgba_with_stats(&[0x10, 0x20, 0x30, 0xff], image_id, 8, 4, 1, 1, 0);
    assert_eq!(result.0, OK);
    assert_eq!(image_geometry(image_id), Some((200, 120)));

    forget_image_frame(image_id);
}

// ── SHM identical-frame coalescing ─────────────────────────────────────

/// Present `rgba` through the SHM emitter, then release the ring slot the way
/// a consuming terminal would so later assertions see only the next emit.
fn present_shm(rgba: &[u8], w: u32, h: u32, id: u32, col: i32, row: i32) {
    force_write_failure(false);
    let (rc, _) = emit_shm_rgba_at_with_stats(rgba, w, h, id, col, row, 0);
    assert_eq!(rc, OK);
    crate::kitty::shm::cleanup_all_shm_handles();
}

/// With writes forced to fail, OK means the emitter skipped; an error means it
/// tried to send. Neither may leave a ring slot in flight.
fn shm_would_skip(rgba: &[u8], w: u32, h: u32, id: u32, col: i32, row: i32) -> bool {
    force_write_failure(true);
    let (rc, stats) = emit_shm_rgba_at_with_stats(rgba, w, h, id, col, row, 0);
    force_write_failure(false);
    assert!(crate::kitty::shm::shm_ring_is_drained());
    if rc == OK {
        assert_eq!((stats.raw_bytes, stats.payload_bytes, stats.shm_prepare_us), (0, 0, 0));
    }
    rc == OK
}

#[test]
fn test_shm_identical_payload_skips_without_ring_slot() {
    let _guard = ring_guard();
    let id = 40_020;
    let rgba = [0x10, 0x20, 0x30, 0xff];
    present_shm(&rgba, 1, 1, id, 2, 3);
    assert!(shm_would_skip(&rgba, 1, 1, id, 2, 3));
    forget_image_frame(id);
    cleanup_shm_on_shutdown();
}

#[test]
fn test_shm_changed_pixels_placement_or_size_are_sent() {
    let _guard = ring_guard();
    let id = 40_021;
    let rgba = [0x10, 0x20, 0x30, 0xff, 0x10, 0x20, 0x30, 0xff];
    present_shm(&rgba, 2, 1, id, 0, 0);
    assert!(!shm_would_skip(&[0x11, 0x20, 0x30, 0xff, 0x10, 0x20, 0x30, 0xff], 2, 1, id, 0, 0));
    assert!(!shm_would_skip(&rgba, 2, 1, id, 1, 0));
    assert!(!shm_would_skip(&rgba, 2, 1, id, 0, 1));
    // Same bytes, different geometry (resize) must be re-sent.
    assert!(!shm_would_skip(&rgba, 1, 2, id, 0, 0));
    // A failed attempt kept the previous digest: the original still skips.
    assert!(shm_would_skip(&rgba, 2, 1, id, 0, 0));
    forget_image_frame(id);
    cleanup_shm_on_shutdown();
}

#[test]
fn test_shm_frame_after_skip_is_sent_and_then_deduped_again() {
    let _guard = ring_guard();
    let id = 40_022;
    let a = [0x10, 0x20, 0x30, 0xff];
    let b = [0x40, 0x20, 0x30, 0xff];
    present_shm(&a, 1, 1, id, 0, 0);
    assert!(shm_would_skip(&a, 1, 1, id, 0, 0));
    present_shm(&b, 1, 1, id, 0, 0);
    assert!(!shm_would_skip(&a, 1, 1, id, 0, 0));
    assert!(shm_would_skip(&b, 1, 1, id, 0, 0));
    forget_image_frame(id);
    cleanup_shm_on_shutdown();
}

#[test]
fn test_shm_delete_and_shutdown_force_resend() {
    let _guard = ring_guard();
    let id = 40_023;
    let rgba = [0x10, 0x20, 0x30, 0xff];
    present_shm(&rgba, 1, 1, id, 0, 0);
    forget_image_frame(id);
    assert!(!shm_would_skip(&rgba, 1, 1, id, 0, 0));

    present_shm(&rgba, 1, 1, id, 0, 0);
    cleanup_shm_on_shutdown();
    assert!(!shm_would_skip(&rgba, 1, 1, id, 0, 0));
    forget_image_frame(id);
}

#[test]
fn test_shm_failed_first_send_is_not_remembered() {
    let _guard = ring_guard();
    let id = 40_024;
    let rgba = [0x10, 0x20, 0x30, 0xff];
    assert!(!shm_would_skip(&rgba, 1, 1, id, 0, 0));
    assert!(!shm_would_skip(&rgba, 1, 1, id, 0, 0));
    forget_image_frame(id);
    cleanup_shm_on_shutdown();
}

#[test]
fn test_shm_owned_transfer_never_skips_and_invalidates_digest() {
    let _guard = ring_guard();
    let id = 40_025;
    let rgba = [0x10, 0x20, 0x30, 0xff];
    present_shm(&rgba, 1, 1, id, 0, 0);
    let mut handle = 0u64;
    force_write_failure(false);
    let (rc, _) = emit_shm_rgba_with_owner(&rgba, 1, 1, id, 0, 0, 0, Some(&mut handle));
    assert_eq!(rc, OK);
    assert_ne!(handle, 0);
    crate::kitty::shm::shm_release(handle, 1);
    // The owned transfer replaced the terminal image, so the old digest is stale.
    assert!(!shm_would_skip(&rgba, 1, 1, id, 0, 0));
    forget_image_frame(id);
    cleanup_shm_on_shutdown();
}

// ── NativePresentationStats struct tests (task 1.3) ────────────────────

/// Stats struct must be exactly 96 bytes for stable FFI across versions.
/// Layout: v1 64 bytes + phase-10 4×u64 native transfer metrics.
#[test]
fn test_native_presentation_stats_size() {
    assert_eq!(
        mem::size_of::<NativePresentationStats>(),
        96,
        "NativePresentationStats must be exactly 96 bytes"
    );
}

/// Stats struct must be C-repr (no padding holes that break alignment).
#[test]
fn test_native_presentation_stats_alignment() {
    // repr(C) + u32/u64 fields: align must be 8 (largest field is u64)
    assert_eq!(
        mem::align_of::<NativePresentationStats>(),
        8,
        "NativePresentationStats must have alignment 8"
    );
}

/// VERSION constant must be 2 after adding Phase 10 native transfer metrics.
#[test]
fn test_native_presentation_stats_version_constant() {
    assert_eq!(NativePresentationStats::VERSION, 2);
}

/// Mode constants have distinct values.
#[test]
fn test_native_presentation_stats_mode_constants() {
    assert_eq!(NativePresentationStats::MODE_UNKNOWN, 0);
    assert_eq!(NativePresentationStats::MODE_FINAL_FRAME, 1);
    assert_eq!(NativePresentationStats::MODE_LAYER, 2);
    assert_eq!(NativePresentationStats::MODE_REGION, 3);
    assert_eq!(NativePresentationStats::MODE_DELETE, 4);
}

/// Transport constants have distinct values matching set_transport_mode.
#[test]
fn test_native_presentation_stats_transport_constants() {
    assert_eq!(NativePresentationStats::TRANSPORT_DIRECT, 0);
    assert_eq!(NativePresentationStats::TRANSPORT_SHM, 2);
}

/// Flag constants are distinct bit positions.
#[test]
fn test_native_presentation_stats_flag_constants() {
    assert_eq!(NativePresentationStats::FLAG_NATIVE_USED, 1);
    assert_eq!(NativePresentationStats::FLAG_FALLBACK, 2);
    assert_eq!(NativePresentationStats::FLAG_VALID, 4);
    assert_eq!(NativePresentationStats::FLAG_COMPRESSED, 8);
}

/// Default stats have version=0 (uninitialized sentinel).
#[test]
fn test_native_presentation_stats_default() {
    let stats = NativePresentationStats::default();
    assert_eq!(stats.version, 0);
    assert_eq!(stats.rgba_bytes_read, 0);
    assert_eq!(stats.flags, 0);
}

/// delete_layer_native with null stats_out succeeds without crash.
#[test]
fn test_delete_layer_native_null_stats() {
    // Resetting transport to direct mode first.
    set_transport_mode(0);
    // delete_layer_native writes to stdout — in test env stdout may not exist.
    // We only verify it doesn't panic/segfault with null stats_out.
    // (Actual write may fail — that's OK in test.)
    let _ = unsafe { delete_layer_native(1, std::ptr::null_mut()) };
}

/// emit_region_native with null rgba returns ERR_KITTY_TRANSPORT.
#[test]
fn test_emit_region_native_null_rgba() {
    let rc =
        unsafe { emit_region_native(1, std::ptr::null(), 0, 0, 0, 0, 0, std::ptr::null_mut()) };
    assert_eq!(rc, ERR_KITTY_TRANSPORT);
}

#[test]
fn test_next_animation_frame_and_ping_pong_cycle() {
    assert_eq!(next_animation_frame(None), (1, 1, false));
    assert_eq!(next_animation_frame(Some(1)), (2, 1, false));
    assert_eq!(next_animation_frame(Some(2)), (1, 2, true));
    assert_eq!(next_animation_frame(Some(3)), (2, 1, true));

    let image_id = 99_001;
    // 1. Initial full transmit records None -> frame 1
    record_image_frame(image_id, None);
    assert_eq!(image_frame(image_id), Some(1));

    // 2. First update: existing=1 -> target=2, compose=1, is_replacement=false
    let (target, compose, is_replacement) = next_animation_frame(image_frame(image_id));
    assert_eq!((target, compose, is_replacement), (2, 1, false));
    record_image_frame(image_id, Some(target));
    assert_eq!(image_frame(image_id), Some(2));

    // 3. Second update: existing=2 -> target=1, compose=2, is_replacement=true
    let (target, compose, is_replacement) = next_animation_frame(image_frame(image_id));
    assert_eq!((target, compose, is_replacement), (1, 2, true));
    record_image_frame(image_id, Some(target));
    assert_eq!(image_frame(image_id), Some(3));

    // 4. Third update: existing=3 -> target=2, compose=1, is_replacement=true
    let (target, compose, is_replacement) = next_animation_frame(image_frame(image_id));
    assert_eq!((target, compose, is_replacement), (2, 1, true));
    record_image_frame(image_id, Some(target));
    assert_eq!(image_frame(image_id), Some(2));

    // 5. Fourth update: existing=2 -> target=1, compose=2, is_replacement=true
    let (target, compose, is_replacement) = next_animation_frame(image_frame(image_id));
    assert_eq!((target, compose, is_replacement), (1, 2, true));
    record_image_frame(image_id, Some(target));
    assert_eq!(image_frame(image_id), Some(3));

    forget_image_frame(image_id);
}

#[test]
fn test_animation_supported_detection() {
    assert!(animation_supported_from_env(Some("1")));
    assert!(!animation_supported_from_env(Some("0")));
    assert!(!animation_supported_from_env(None));
    assert!(!animation_supported_from_env(Some("true")));
    assert!(!animation_supported_from_env(Some("ghostty")));
    assert!(!animation_supported_from_env(Some("xterm-kitty")));
}

// ─── Direct stream: what the terminal decodes ──────────────────────────────

fn capture_writes<R>(run: impl FnOnce() -> R) -> (R, Vec<Vec<u8>>) {
    CAPTURED_WRITES.with(|writes| *writes.borrow_mut() = Some(Vec::new()));
    let result = run();
    let writes = CAPTURED_WRITES.with(|writes| writes.borrow_mut().take()).unwrap();
    (result, writes)
}

/// Decode every image transmitted in `stream` the way a terminal does: join the
/// base64 chunks of each image, decode, and (for `o=z`) inflate as zlib.
fn decode_transmitted_images(stream: &[u8]) -> Vec<Vec<u8>> {
    use base64::engine::general_purpose::STANDARD as B64;
    use base64::Engine as _;
    use std::io::Read;
    let text = std::str::from_utf8(stream).expect("escape stream is ASCII");
    let mut images = Vec::new();
    let mut joined = String::new();
    let mut compressed = false;
    for apc in text.split("\x1b_G").skip(1) {
        let apc = apc.split("\x1b\\").next().unwrap();
        let (control, payload) = apc.split_once(';').unwrap_or((apc, ""));
        if control.starts_with("a=d") || control.starts_with("a=a") {
            continue;
        }
        compressed |= control.contains("o=z");
        joined.push_str(payload);
        if control.contains("m=0") {
            let bytes = B64.decode(&joined).expect("valid base64");
            images.push(if compressed {
                let mut out = Vec::new();
                flate2::read::ZlibDecoder::new(&bytes[..]).read_to_end(&mut out).expect("valid zlib");
                out
            } else {
                bytes
            });
            joined.clear();
            compressed = false;
        }
    }
    images
}

fn ui_like_frame(width: u32, height: u32, seed: u32) -> Vec<u8> {
    let mut rgba = vec![0u8; (width * height * 4) as usize];
    for y in 0..height {
        for x in 0..width {
            let at = ((y * width + x) * 4) as usize;
            let panel = ((x / 40 + y / 30 + seed) % 5) as u8 * 20;
            rgba[at..at + 4].copy_from_slice(&[panel, 30, 46 + (x % 3) as u8 * (seed as u8 % 2), 255]);
        }
    }
    rgba
}

#[test]
fn direct_stream_decodes_to_the_input_across_hits_misses_and_resizes() {
    for animation in [false, true] {
        force_animation_support(Some(animation));
        let image_id = 40_100 + animation as u32;
        let (width, height) = (300u32, 450u32); // 1200-byte rows, 109 rows per band: partial last band
        let mut frames = vec![ui_like_frame(width, height, 0)];
        // A change confined to a few rows, then back to an earlier frame (band cache hit).
        let mut touched = frames[0].clone();
        for byte in touched[1200 * 200..1200 * 203].iter_mut() {
            *byte = byte.wrapping_add(9);
        }
        frames.push(touched);
        frames.push(frames[0].clone());
        frames.push(ui_like_frame(width, height, 3));
        let (rcs, writes) = capture_writes(|| {
            frames
                .iter()
                .map(|frame| emit_direct_rgba_at(frame, width, height, image_id, 2, 3, 1))
                .collect::<Vec<_>>()
        });
        assert!(rcs.iter().all(|&rc| rc == OK));
        let images = decode_transmitted_images(&writes.concat());
        assert_eq!(images.len(), frames.len());
        for (decoded, frame) in images.iter().zip(&frames) {
            assert!(decoded == frame, "animation={animation}: decoded image differs from input");
        }
        // The same frame at the same placement is skipped (dedup unchanged)...
        let (rc, writes) = capture_writes(|| emit_direct_rgba_at(&frames[3], width, height, image_id, 2, 3, 1));
        assert_eq!(rc, OK);
        assert!(writes.is_empty());
        // ...but not at another placement.
        let (_, writes) = capture_writes(|| emit_direct_rgba_at(&frames[3], width, height, image_id, 4, 3, 1));
        assert_eq!(writes.len(), 1);
        // A resized target retransmits in full.
        let small = ui_like_frame(37, 11, 1);
        let (_, writes) = capture_writes(|| emit_direct_rgba_at(&small, 37, 11, image_id, 0, 0, 0));
        assert_eq!(decode_transmitted_images(&writes.concat()), vec![small]);
        forget_image_frame(image_id);
    }
    force_animation_support(None);
}

#[test]
fn direct_emit_reports_compression_stats_and_zeroes_for_skipped_frames() {
    let image_id = 40_110;
    let (width, height) = (200u32, 120u32);
    let frame = ui_like_frame(width, height, 2);
    let ((rc, stats), writes) =
        capture_writes(|| emit_direct_rgba_at_with_stats(&frame, width, height, image_id, 0, 0, 0));
    assert_eq!(rc, OK);
    assert_eq!(writes.len(), 1);
    assert_eq!(stats.raw_bytes, frame.len() as u64);
    assert!(stats.compressed);
    assert!(stats.payload_bytes > 0 && stats.payload_bytes < stats.raw_bytes);
    // The payload is exactly the zlib stream that was base64-transmitted.
    let ((rc, again), writes) =
        capture_writes(|| emit_direct_rgba_at_with_stats(&frame, width, height, image_id, 0, 0, 0));
    assert_eq!(rc, OK);
    assert!(writes.is_empty());
    assert_eq!((again.raw_bytes, again.payload_bytes, again.compress_us, again.write_us), (0, 0, 0, 0));
    assert!(!again.compressed);
    forget_image_frame(image_id);
}

#[test]
fn dedup_digest_is_unchanged_by_how_the_pixels_are_banded() {
    // Same pixels and placement: equal digest. Any pixel or placement difference: different.
    let frame = ui_like_frame(300, 450, 0);
    let digest = payload_hash(&frame, 300, 450, 2, 3, 1);
    assert_eq!(digest, payload_hash(&frame.clone(), 300, 450, 2, 3, 1));
    for (col, row, z) in [(3, 3, 1), (2, 4, 1), (2, 3, 2)] {
        assert_ne!(digest, payload_hash(&frame, 300, 450, col, row, z));
    }
    assert_ne!(digest, payload_hash(&frame, 300, 449, 2, 3, 1));
    let mut last_pixel = frame.clone();
    *last_pixel.last_mut().unwrap() ^= 1;
    assert_ne!(digest, payload_hash(&last_pixel, 300, 450, 2, 3, 1));
    // The emit path records exactly this digest, so it is what dedup compares.
    let image_id = 40_120;
    let (rc, _) = capture_writes(|| emit_direct_rgba_at(&frame, 300, 450, image_id, 2, 3, 1));
    assert_eq!(rc, OK);
    assert!(payload_unchanged(image_id, digest));
    forget_image_frame(image_id);
}

/// Full pipeline on the real GPU: texture -> readback (both paths) -> direct
/// emit -> captured escape stream -> decoded image == the readback bytes.
#[test]
fn direct_frame_from_gpu_readback_decodes_to_the_readback_bytes_on_both_paths() {
    use crate::composite::readback::ReadbackPath;
    use crate::composite::{readback_rgba, target_create, target_destroy};
    use crate::paint::PaintContext;
    force_animation_support(Some(true));
    let mut pctx = PaintContext::new();
    let paths = if pctx.wgpu.readback_path == ReadbackPath::Mappable {
        vec![ReadbackPath::Staged, ReadbackPath::Mappable]
    } else {
        vec![ReadbackPath::Staged]
    };
    let (width, height) = (333u32, 211u32);
    for (index, path) in paths.into_iter().enumerate() {
        pctx.wgpu.force_readback_path(path);
        let mut target = 0u64;
        assert_eq!(target_create(&mut pctx, width, height, &mut target), OK);
        let mut state = 0x5151_u64 + index as u64;
        let mut upload = |pctx: &PaintContext, seed: u32| {
            let mut pixels = ui_like_frame(width, height, seed);
            for pixel in pixels.chunks_exact_mut(4) {
                // Premultiplied-valid translucency exercises the unpremultiply pass.
                state ^= state << 13; state ^= state >> 7; state ^= state << 17;
                let alpha = 128 + (state >> 40) as u8 % 128;
                pixel[3] = alpha;
                for channel in &mut pixel[..3] { *channel = (*channel as u32 * alpha as u32 / 255) as u8; }
            }
            let rec = pctx.targets.get(target).unwrap();
            pctx.wgpu.queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture: &rec.texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                &pixels,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 4), rows_per_image: Some(height) },
                wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            );
        };
        let image_id = 40_130 + index as u32;
        set_transport_mode(0);
        for seed in [0u32, 1, 1, 0, 2] {
            upload(&pctx, seed);
            let mut expected = vec![0u8; (width * height * 4) as usize];
            assert_eq!(readback_rgba(&mut pctx, target, expected.as_mut_ptr(), expected.len() as u32, std::ptr::null_mut()), OK);
            let (rc, writes) = capture_writes(|| emit_frame(&mut pctx, target, image_id));
            assert_eq!(rc, OK);
            let images = decode_transmitted_images(&writes.concat());
            // Identical consecutive content is skipped, otherwise one image per emit.
            assert!(images.len() <= 1);
            if let Some(image) = images.first() {
                assert!(image == &expected, "{path:?} seed {seed}: decoded stream differs from readback");
            }
        }
        forget_image_frame(image_id);
        target_destroy(&mut pctx, target);
    }
    force_animation_support(None);
}
