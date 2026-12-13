use super::*;
use std::mem;
use std::sync::{Mutex, MutexGuard};

use crate::kitty::writer::test_sink::TestSink;

// Each fixture owns its transport and SHM state, so tests do not share frame caches or
// ring slots. The lock only serialises tests that probe named segments in /dev/shm.
static RING_TEST_LOCK: Mutex<()> = Mutex::new(());

fn ring_guard() -> MutexGuard<'static, ()> {
    RING_TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A transport wired to a recording sink, with the old free-function call shapes
/// so each test reads as before.
struct Fx {
    t: Transport,
    sink: TestSink,
}

fn frame(rgba: &[u8], width: u32, height: u32) -> Frame<'_> {
    Frame { rgba, width, height }
}

fn place(image_id: u32, col: i32, row: i32, z: i32) -> Placement {
    Placement { image_id, col, row, z }
}

// The fixture mirrors the transport's call shapes one-for-one for the tests' brevity.
#[allow(clippy::too_many_arguments)]
impl Fx {
    fn new() -> Self {
        let sink = TestSink::default();
        Self { t: Transport::with_writer(Box::new(sink.clone())), sink }
    }
    fn force_write_failure(&self, value: bool) {
        self.sink.set_fail(value);
    }
    fn set_transport_mode(&mut self, mode: TransportMode) {
        self.t.set_mode(mode)
    }
    fn emit_direct_rgba_at(&mut self, rgba: &[u8], w: u32, h: u32, id: u32, col: i32, row: i32, z: i32) -> Result<()> {
        self.t.emit_direct_rgba_at(frame(rgba, w, h), place(id, col, row, z))
    }
    fn emit_direct_rgba_at_with_stats(
        &mut self, rgba: &[u8], w: u32, h: u32, id: u32, col: i32, row: i32, z: i32,
    ) -> (Result<()>, DirectEmitStats) {
        let (result, stats) = self.t.emit_direct_rgba_at_with_stats(frame(rgba, w, h), place(id, col, row, z));
        (result, stats)
    }
    fn emit_shm_rgba_at_with_stats(
        &mut self, rgba: &[u8], w: u32, h: u32, id: u32, col: i32, row: i32, z: i32,
    ) -> (Result<()>, ShmTransferStats) {
        let (result, stats) = self.t.emit_shm_rgba_at_with_stats(frame(rgba, w, h), place(id, col, row, z));
        (result, stats)
    }
    #[allow(clippy::too_many_arguments)]
    fn emit_shm_rgba_with_owner(
        &mut self, rgba: &[u8], w: u32, h: u32, id: u32, col: i32, row: i32, z: i32, owner: Option<&mut u64>,
    ) -> (Result<()>, ShmTransferStats) {
        let (result, stats) = self.t.emit_shm_rgba_with_owner(frame(rgba, w, h), place(id, col, row, z), owner);
        (result, stats)
    }
    #[allow(clippy::too_many_arguments)]
    fn emit_region_rgba_with_stats(
        &mut self, rgba: &[u8], id: u32, rx: u32, ry: u32, rw: u32, rh: u32, mode: TransportMode,
    ) -> (Result<()>, ShmTransferStats) {
        let (result, stats) = self.t.emit_region_rgba_with_stats(rgba, id, rx, ry, rw, rh, mode);
        (result, stats)
    }
    fn emit_frame(&mut self, pctx: &mut PaintContext, target: u64, id: u32) -> Result<()> {
        let mut stats = NativePresentationStats::default();
        self.t.emit_frame_with_stats(pctx, target, id, &mut stats)
    }
    fn image_frame(&self, id: u32) -> Option<u32> {
        self.t.frames.image_frame(id)
    }
    fn record_image_frame(&mut self, id: u32, frame: Option<u32>) {
        self.t.frames.record_image_frame(id, frame);
    }
    fn forget_image_frame(&mut self, id: u32) {
        self.t.frames.forget_image_frame(id);
    }
    fn image_geometry(&self, id: u32) -> Option<(u32, u32)> {
        self.t.frames.image_geometry(id)
    }
    fn record_image_geometry(&mut self, id: u32, w: u32, h: u32) {
        self.t.frames.record_image_geometry(id, w, h);
    }
    fn payload_unchanged(&self, id: u32, digest: u64) -> bool {
        self.t.frames.payload_unchanged(id, digest)
    }
    fn record_payload(&mut self, id: u32, digest: u64) {
        self.t.frames.record_payload(id, digest);
    }
    fn needs_full_transmit(&self, id: u32, w: u32, h: u32) -> bool {
        self.t.frames.needs_full_transmit(id, w, h)
    }
    /// What a consuming terminal does: every segment this transport still owns goes away.
    fn cleanup_all_shm_handles(&mut self) {
        let shm = self.t.shm().clone();
        lock_shm(&shm).cleanup_all();
    }
    fn cleanup_shm_on_shutdown(&mut self) {
        self.t.cleanup();
    }
    fn shm_ring_is_drained(&mut self) -> bool {
        let shm = self.t.shm().clone();
        let drained = lock_shm(&shm).ring_is_drained();
        drained
    }
    fn shm_release(&mut self, handle: u64) {
        let shm = self.t.shm().clone();
        lock_shm(&shm).release(handle, true).unwrap();
    }
    /// Run `run`, returning what it wrote to the sink.
    fn capture<R>(&mut self, run: impl FnOnce(&mut Fx) -> R) -> (R, Vec<Vec<u8>>) {
        self.sink.take_writes();
        let result = run(self);
        (result, self.sink.take_writes())
    }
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
fn test_transport_mode_ids_match_the_stats_constants() {
    assert_eq!(TransportMode::Direct.id(), NativePresentationStats::TRANSPORT_DIRECT);
    assert_eq!(TransportMode::Shm.id(), NativePresentationStats::TRANSPORT_SHM);
}

#[test]
fn test_transport_mode_is_per_transport() {
    let mut fx = Fx::new();
    assert_eq!(fx.t.mode(), TransportMode::Direct);
    fx.set_transport_mode(TransportMode::Shm);
    assert_eq!(fx.t.mode(), TransportMode::Shm);
    fx.set_transport_mode(TransportMode::Direct);
    assert_eq!(fx.t.mode(), TransportMode::Direct);
    // A second transport has its own mode.
    let other = Fx::new();
    fx.set_transport_mode(TransportMode::Shm);
    assert_eq!(other.t.mode(), TransportMode::Direct);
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
    let mut fx = Fx::new();
    let image_id = 40_004;
    let rgba = [0x10, 0x20, 0x30, 0xff];
    fx.force_write_failure(true);

    assert!(matches!(fx.emit_direct_rgba_at(&rgba, 1, 1, image_id, 0, 0, 0), Err(Error::Transport(_))));
    assert!(fx.image_frame(image_id).is_none());

    fx.force_write_failure(false);
    fx.forget_image_frame(image_id);
}

#[test]
fn test_shm_write_failure_unlinks_segment_fail_closed() {
    let mut fx = Fx::new();
    let _guard = ring_guard();
    let image_id = 40_010;
    let rgba = [0x10, 0x20, 0x30, 0xff];
    fx.force_write_failure(true);

    let (rc, _) = fx.emit_shm_rgba_at_with_stats(&rgba, 1, 1, image_id, 0, 0, 0);
    assert!(matches!(rc, Err(Error::Transport(_))));

    // Region in SHM mode (mode 2)
    let (rc_region, _) = fx.emit_region_rgba_with_stats(&rgba, image_id, 0, 0, 1, 1, TransportMode::Shm);
    assert!(matches!(rc_region, Err(Error::Transport(_))));

    fx.force_write_failure(false);
    fx.forget_image_frame(image_id);
    fx.cleanup_shm_on_shutdown();
}

#[test]
fn test_delete_clears_frame_and_geometry() {
    let mut fx = Fx::new();
    let image_id = 40_005;
    let rgba = [0x10, 0x20, 0x30, 0xff];
    let digest = payload_hash(&rgba, 1, 1, 0, 0, 0);
    fx.record_image_frame(image_id, None);
    fx.record_image_geometry(image_id, 1, 1);
    fx.record_payload(image_id, digest);

    fx.forget_image_frame(image_id);

    assert!(fx.image_frame(image_id).is_none());
    assert!(!fx.payload_unchanged(image_id, digest));
    assert!(fx.image_geometry(image_id).is_none());
}

#[test]
fn test_identical_payload_skips_direct_output() {
    let mut fx = Fx::new();
    let image_id = 40_001;
    let rgba = [0x10, 0x20, 0x30, 0xff];
    let digest = payload_hash(&rgba, 1, 1, 2, 3, 4);
    fx.force_write_failure(true);
    fx.record_image_frame(image_id, None);
    fx.record_image_geometry(image_id, 1, 1);
    fx.record_payload(image_id, digest);

    assert!(fx.emit_direct_rgba_at(&rgba, 1, 1, image_id, 2, 3, 4).is_ok());

    fx.force_write_failure(false);
    fx.forget_image_frame(image_id);
}

#[test]
fn test_changed_pixels_attempt_output_and_keep_previous_digest_on_failure() {
    let mut fx = Fx::new();
    let image_id = 40_002;
    let previous = [0x10, 0x20, 0x30, 0xff];
    let changed = [0x11, 0x20, 0x30, 0xff];
    let previous_digest = payload_hash(&previous, 1, 1, 2, 3, 4);
    let changed_digest = payload_hash(&changed, 1, 1, 2, 3, 4);
    fx.record_image_frame(image_id, None);
    fx.record_image_geometry(image_id, 1, 1);
    fx.record_payload(image_id, previous_digest);
    fx.force_write_failure(true);

    assert!(matches!(fx.emit_direct_rgba_at(&changed, 1, 1, image_id, 2, 3, 4), Err(Error::Transport(_))));
    assert!(!fx.payload_unchanged(image_id, changed_digest));
    assert!(fx.payload_unchanged(image_id, previous_digest));

    fx.force_write_failure(false);
    fx.forget_image_frame(image_id);
}

#[test]
fn test_changed_metadata_attempts_output() {
    let mut fx = Fx::new();
    let image_id = 40_003;
    let rgba = [0x10, 0x20, 0x30, 0xff];
    let previous_digest = payload_hash(&rgba, 1, 1, 2, 3, 4);
    let changed_digest = payload_hash(&rgba, 1, 1, 2, 4, 4);
    fx.record_image_frame(image_id, None);
    fx.record_image_geometry(image_id, 1, 1);
    fx.record_payload(image_id, previous_digest);
    fx.force_write_failure(true);

    assert!(matches!(fx.emit_direct_rgba_at(&rgba, 1, 1, image_id, 2, 4, 4), Err(Error::Transport(_))));
    assert!(!fx.payload_unchanged(image_id, changed_digest));
    assert!(fx.payload_unchanged(image_id, previous_digest));

    fx.force_write_failure(false);
    fx.forget_image_frame(image_id);
}

#[test]
fn test_failed_output_does_not_commit_digest() {
    let mut fx = Fx::new();
    let image_id = 40_004;
    let rgba = [0x10, 0x20, 0x30, 0xff];
    let digest = payload_hash(&rgba, 1, 1, 0, 0, 0);
    fx.force_write_failure(true);

    assert!(matches!(fx.emit_direct_rgba_at(&rgba, 1, 1, image_id, 0, 0, 0), Err(Error::Transport(_))));
    assert!(!fx.payload_unchanged(image_id, digest));
    assert!(fx.image_frame(image_id).is_none());

    fx.force_write_failure(false);
    fx.forget_image_frame(image_id);
}

#[test]
fn test_payload_cache_consumes_one_rgba_scan_per_attempt() {
    let mut fx = Fx::new();
    let _guard = ring_guard();
    let image_id = 40_006;
    let previous = [0x10, 0x20, 0x30, 0xff];
    let changed = [0x11, 0x20, 0x30, 0xff];
    let previous_digest = payload_hash(&previous, 1, 1, 0, 0, 0);
    fx.record_image_frame(image_id, None);
    fx.record_image_geometry(image_id, 1, 1);
    fx.record_payload(image_id, previous_digest);
    reset_hash_scan_count();
    fx.force_write_failure(false);

    assert!(fx.emit_direct_rgba_at(&changed, 1, 1, image_id, 0, 0, 0).is_ok());
    assert_eq!(hash_scan_count(), 1);

    // SHM mode hashes the RGBA buffer exactly once per emit attempt.
    reset_hash_scan_count();
    let _ = fx.emit_shm_rgba_at_with_stats(&changed, 1, 1, image_id, 0, 0, 0);
    assert_eq!(hash_scan_count(), 1);

    fx.forget_image_frame(image_id);
    fx.cleanup_shm_on_shutdown();
}

#[test]
fn test_dimension_change_requires_full_transmit() {
    let mut fx = Fx::new();
    let image_id = 40_007;
    force_animation_support(Some(true));
    fx.record_image_frame(image_id, None);
    fx.record_image_geometry(image_id, 200, 120);

    assert!(!fx.needs_full_transmit(image_id, 200, 120));
    assert!(fx.needs_full_transmit(image_id, 320, 180));

    fx.forget_image_frame(image_id);
    force_animation_support(None);
}

#[test]
fn test_animation_disabled_by_default_requires_full_transmit() {
    let mut fx = Fx::new();
    let image_id = 40_011;
    fx.record_image_frame(image_id, None);
    fx.record_image_geometry(image_id, 200, 120);

    assert!(fx.needs_full_transmit(image_id, 200, 120));

    fx.forget_image_frame(image_id);
}

#[test]
fn test_failed_resize_transmit_preserves_previous_geometry() {
    let mut fx = Fx::new();
    let image_id = 40_008;
    let previous = [0x10, 0x20, 0x30, 0xff];
    let previous_digest = payload_hash(&previous, 1, 1, 0, 0, 0);
    fx.record_image_frame(image_id, None);
    fx.record_image_geometry(image_id, 1, 1);
    fx.record_payload(image_id, previous_digest);
    fx.force_write_failure(true);

    assert!(matches!(
        fx.emit_direct_rgba_at(
            &[0x11, 0x20, 0x30, 0xff, 0x11, 0x20, 0x30, 0xff,],
            2,
            1,
            image_id,
            0,
            0,
            0,
        ),
        Err(Error::Transport(_))
    ));
    assert_eq!(fx.image_frame(image_id), Some(1));
    assert_eq!(fx.image_geometry(image_id), Some((1, 1)));
    assert!(fx.payload_unchanged(image_id, previous_digest));

    fx.force_write_failure(false);
    fx.forget_image_frame(image_id);
}

#[test]
fn test_region_patch_does_not_replace_root_geometry() {
    let mut fx = Fx::new();
    let image_id = 40_009;
    fx.record_image_frame(image_id, None);
    fx.record_image_geometry(image_id, 200, 120);
    fx.force_write_failure(false);

    let result =
        fx.emit_region_rgba_with_stats(&[0x10, 0x20, 0x30, 0xff], image_id, 8, 4, 1, 1, TransportMode::Direct);
    assert!(result.0.is_ok());
    assert_eq!(fx.image_geometry(image_id), Some((200, 120)));

    fx.forget_image_frame(image_id);
}

// ── SHM identical-frame coalescing ─────────────────────────────────────

/// Present `rgba` through the SHM emitter, then release the ring slot the way
/// a consuming terminal would so later assertions see only the next emit.
fn present_shm(fx: &mut Fx, rgba: &[u8], w: u32, h: u32, id: u32, col: i32, row: i32) {
    fx.force_write_failure(false);
    let (rc, _) = fx.emit_shm_rgba_at_with_stats(rgba, w, h, id, col, row, 0);
    rc.unwrap();
    fx.cleanup_all_shm_handles();
}

/// With writes forced to fail, OK means the emitter skipped; an error means it
/// tried to send. Neither may leave a ring slot in flight.
fn shm_would_skip(fx: &mut Fx, rgba: &[u8], w: u32, h: u32, id: u32, col: i32, row: i32) -> bool {
    fx.force_write_failure(true);
    let (rc, stats) = fx.emit_shm_rgba_at_with_stats(rgba, w, h, id, col, row, 0);
    fx.force_write_failure(false);
    assert!(fx.shm_ring_is_drained());
    if rc.is_ok() {
        assert_eq!((stats.raw_bytes, stats.payload_bytes, stats.shm_prepare_us), (0, 0, 0));
    }
    rc.is_ok()
}

#[test]
fn test_shm_identical_payload_skips_without_ring_slot() {
    let mut fx = Fx::new();
    let _guard = ring_guard();
    let id = 40_020;
    let rgba = [0x10, 0x20, 0x30, 0xff];
    present_shm(&mut fx, &rgba, 1, 1, id, 2, 3);
    assert!(shm_would_skip(&mut fx, &rgba, 1, 1, id, 2, 3));
    fx.forget_image_frame(id);
    fx.cleanup_shm_on_shutdown();
}

#[test]
fn test_shm_changed_pixels_placement_or_size_are_sent() {
    let mut fx = Fx::new();
    let _guard = ring_guard();
    let id = 40_021;
    let rgba = [0x10, 0x20, 0x30, 0xff, 0x10, 0x20, 0x30, 0xff];
    present_shm(&mut fx, &rgba, 2, 1, id, 0, 0);
    assert!(!shm_would_skip(&mut fx, &[0x11, 0x20, 0x30, 0xff, 0x10, 0x20, 0x30, 0xff], 2, 1, id, 0, 0));
    assert!(!shm_would_skip(&mut fx, &rgba, 2, 1, id, 1, 0));
    assert!(!shm_would_skip(&mut fx, &rgba, 2, 1, id, 0, 1));
    // Same bytes, different geometry (resize) must be re-sent.
    assert!(!shm_would_skip(&mut fx, &rgba, 1, 2, id, 0, 0));
    // A failed attempt kept the previous digest: the original still skips.
    assert!(shm_would_skip(&mut fx, &rgba, 2, 1, id, 0, 0));
    fx.forget_image_frame(id);
    fx.cleanup_shm_on_shutdown();
}

#[test]
fn test_shm_frame_after_skip_is_sent_and_then_deduped_again() {
    let mut fx = Fx::new();
    let _guard = ring_guard();
    let id = 40_022;
    let a = [0x10, 0x20, 0x30, 0xff];
    let b = [0x40, 0x20, 0x30, 0xff];
    present_shm(&mut fx, &a, 1, 1, id, 0, 0);
    assert!(shm_would_skip(&mut fx, &a, 1, 1, id, 0, 0));
    present_shm(&mut fx, &b, 1, 1, id, 0, 0);
    assert!(!shm_would_skip(&mut fx, &a, 1, 1, id, 0, 0));
    assert!(shm_would_skip(&mut fx, &b, 1, 1, id, 0, 0));
    fx.forget_image_frame(id);
    fx.cleanup_shm_on_shutdown();
}

#[test]
fn test_shm_delete_and_shutdown_force_resend() {
    let mut fx = Fx::new();
    let _guard = ring_guard();
    let id = 40_023;
    let rgba = [0x10, 0x20, 0x30, 0xff];
    present_shm(&mut fx, &rgba, 1, 1, id, 0, 0);
    fx.forget_image_frame(id);
    assert!(!shm_would_skip(&mut fx, &rgba, 1, 1, id, 0, 0));

    present_shm(&mut fx, &rgba, 1, 1, id, 0, 0);
    fx.cleanup_shm_on_shutdown();
    assert!(!shm_would_skip(&mut fx, &rgba, 1, 1, id, 0, 0));
    fx.forget_image_frame(id);
}

#[test]
fn test_shm_failed_first_send_is_not_remembered() {
    let mut fx = Fx::new();
    let _guard = ring_guard();
    let id = 40_024;
    let rgba = [0x10, 0x20, 0x30, 0xff];
    assert!(!shm_would_skip(&mut fx, &rgba, 1, 1, id, 0, 0));
    assert!(!shm_would_skip(&mut fx, &rgba, 1, 1, id, 0, 0));
    fx.forget_image_frame(id);
    fx.cleanup_shm_on_shutdown();
}

#[test]
fn test_shm_owned_transfer_never_skips_and_invalidates_digest() {
    let mut fx = Fx::new();
    let _guard = ring_guard();
    let id = 40_025;
    let rgba = [0x10, 0x20, 0x30, 0xff];
    present_shm(&mut fx, &rgba, 1, 1, id, 0, 0);
    let mut handle = 0u64;
    fx.force_write_failure(false);
    let (rc, _) = fx.emit_shm_rgba_with_owner(&rgba, 1, 1, id, 0, 0, 0, Some(&mut handle));
    rc.unwrap();
    assert_ne!(handle, 0);
    fx.shm_release(handle);
    // The owned transfer replaced the terminal image, so the old digest is stale.
    assert!(!shm_would_skip(&mut fx, &rgba, 1, 1, id, 0, 0));
    fx.forget_image_frame(id);
    fx.cleanup_shm_on_shutdown();
}

// ── NativePresentationStats struct tests (task 1.3) ────────────────────

/// Stats struct must be exactly 96 bytes for a stable layout across versions.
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

/// delete_layer writes exactly the Kitty delete escape.
#[test]
fn test_delete_layer_writes_delete_escape() {
    let mut fx = Fx::new();
    let mut stats = NativePresentationStats::default();
    fx.t.delete_layer(1, &mut stats).expect("delete escape is written to the sink");
    assert_eq!(stats.mode, NativePresentationStats::MODE_DELETE);
    assert_eq!(fx.sink.take_writes().concat(), b"\x1b_Ga=d,d=i,i=1,q=2;\x1b\\");
}

#[test]
fn test_next_animation_frame_and_ping_pong_cycle() {
    let mut fx = Fx::new();
    assert_eq!(next_animation_frame(None), (1, 1, false));
    assert_eq!(next_animation_frame(Some(1)), (2, 1, false));
    assert_eq!(next_animation_frame(Some(2)), (1, 2, true));
    assert_eq!(next_animation_frame(Some(3)), (2, 1, true));

    let image_id = 99_001;
    // 1. Initial full transmit records None -> frame 1
    fx.record_image_frame(image_id, None);
    assert_eq!(fx.image_frame(image_id), Some(1));

    // 2. First update: existing=1 -> target=2, compose=1, is_replacement=false
    let (target, compose, is_replacement) = next_animation_frame(fx.image_frame(image_id));
    assert_eq!((target, compose, is_replacement), (2, 1, false));
    fx.record_image_frame(image_id, Some(target));
    assert_eq!(fx.image_frame(image_id), Some(2));

    // 3. Second update: existing=2 -> target=1, compose=2, is_replacement=true
    let (target, compose, is_replacement) = next_animation_frame(fx.image_frame(image_id));
    assert_eq!((target, compose, is_replacement), (1, 2, true));
    fx.record_image_frame(image_id, Some(target));
    assert_eq!(fx.image_frame(image_id), Some(3));

    // 4. Third update: existing=3 -> target=2, compose=1, is_replacement=true
    let (target, compose, is_replacement) = next_animation_frame(fx.image_frame(image_id));
    assert_eq!((target, compose, is_replacement), (2, 1, true));
    fx.record_image_frame(image_id, Some(target));
    assert_eq!(fx.image_frame(image_id), Some(2));

    // 5. Fourth update: existing=2 -> target=1, compose=2, is_replacement=true
    let (target, compose, is_replacement) = next_animation_frame(fx.image_frame(image_id));
    assert_eq!((target, compose, is_replacement), (1, 2, true));
    fx.record_image_frame(image_id, Some(target));
    assert_eq!(fx.image_frame(image_id), Some(3));

    fx.forget_image_frame(image_id);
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
    let mut fx = Fx::new();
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
        let (rcs, writes) = fx.capture(|fx| {
            frames
                .iter()
                .map(|frame| fx.emit_direct_rgba_at(frame, width, height, image_id, 2, 3, 1))
                .collect::<Vec<_>>()
        });
        assert!(rcs.iter().all(|rc| rc.is_ok()));
        let images = decode_transmitted_images(&writes.concat());
        assert_eq!(images.len(), frames.len());
        for (decoded, frame) in images.iter().zip(&frames) {
            assert!(decoded == frame, "animation={animation}: decoded image differs from input");
        }
        // The same frame at the same placement is skipped (dedup unchanged)...
        let (rc, writes) = fx.capture(|fx| fx.emit_direct_rgba_at(&frames[3], width, height, image_id, 2, 3, 1));
        rc.unwrap();
        assert!(writes.is_empty());
        // ...but not at another placement.
        let (_, writes) = fx.capture(|fx| fx.emit_direct_rgba_at(&frames[3], width, height, image_id, 4, 3, 1));
        assert_eq!(writes.len(), 1);
        // A resized target retransmits in full.
        let small = ui_like_frame(37, 11, 1);
        let (_, writes) = fx.capture(|fx| fx.emit_direct_rgba_at(&small, 37, 11, image_id, 0, 0, 0));
        assert_eq!(decode_transmitted_images(&writes.concat()), vec![small]);
        fx.forget_image_frame(image_id);
    }
    force_animation_support(None);
}

#[test]
fn direct_emit_reports_compression_stats_and_zeroes_for_skipped_frames() {
    let mut fx = Fx::new();
    let image_id = 40_110;
    let (width, height) = (200u32, 120u32);
    let frame = ui_like_frame(width, height, 2);
    let ((rc, stats), writes) =
        fx.capture(|fx| fx.emit_direct_rgba_at_with_stats(&frame, width, height, image_id, 0, 0, 0));
    rc.unwrap();
    assert_eq!(writes.len(), 1);
    assert_eq!(stats.raw_bytes, frame.len() as u64);
    assert!(stats.compressed);
    assert!(stats.payload_bytes > 0 && stats.payload_bytes < stats.raw_bytes);
    // The payload is exactly the zlib stream that was base64-transmitted.
    let ((rc, again), writes) =
        fx.capture(|fx| fx.emit_direct_rgba_at_with_stats(&frame, width, height, image_id, 0, 0, 0));
    rc.unwrap();
    assert!(writes.is_empty());
    assert_eq!((again.raw_bytes, again.payload_bytes, again.compress_us, again.write_us), (0, 0, 0, 0));
    assert!(!again.compressed);
    fx.forget_image_frame(image_id);
}

#[test]
fn dedup_digest_is_unchanged_by_how_the_pixels_are_banded() {
    let mut fx = Fx::new();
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
    let (rc, _) = fx.capture(|fx| fx.emit_direct_rgba_at(&frame, 300, 450, image_id, 2, 3, 1));
    rc.unwrap();
    assert!(fx.payload_unchanged(image_id, digest));
    fx.forget_image_frame(image_id);
}

/// Full pipeline on the real GPU: texture -> readback (both paths) -> direct
/// emit -> captured escape stream -> decoded image == the readback bytes.
#[test]
fn direct_frame_from_gpu_readback_decodes_to_the_readback_bytes_on_both_paths() {
    let mut fx = Fx::new();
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
        let target = target_create(&mut pctx, width, height).unwrap();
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
        fx.set_transport_mode(TransportMode::Direct);
        for seed in [0u32, 1, 1, 0, 2] {
            upload(&pctx, seed);
            let mut expected = vec![0u8; (width * height * 4) as usize];
            readback_rgba(&mut pctx, target, &mut expected).unwrap();
            let (rc, writes) = fx.capture(|fx| fx.emit_frame(&mut pctx, target, image_id));
            rc.unwrap();
            let images = decode_transmitted_images(&writes.concat());
            // Identical consecutive content is skipped, otherwise one image per emit.
            assert!(images.len() <= 1);
            if let Some(image) = images.first() {
                assert!(image == &expected, "{path:?} seed {seed}: decoded stream differs from readback");
            }
        }
        fx.forget_image_frame(image_id);
        target_destroy(&mut pctx, target).unwrap();
    }
    force_animation_support(None);
}

// ─── Parallel scan/copy paths: frames above the worker threshold ───────────

/// The segment name a `t=s` escape in `stream` points at, read back the way a terminal
/// does: open it by name, map it, copy the bytes out and unlink it.
fn take_shm_segments(stream: &[u8], expected_len: usize) -> Vec<Vec<u8>> {
    use base64::engine::general_purpose::STANDARD as B64;
    use base64::Engine as _;
    use nix::fcntl::OFlag;
    use nix::sys::mman::{mmap, munmap, shm_open, shm_unlink, MapFlags, ProtFlags};
    use nix::sys::stat::Mode;
    let text = std::str::from_utf8(stream).expect("escape stream is ASCII");
    let mut segments = Vec::new();
    for apc in text.split("\x1b_G").skip(1) {
        let apc = apc.split("\x1b\\").next().unwrap();
        let Some((control, name_b64)) = apc.split_once(';') else { continue };
        if !control.contains("t=s") {
            continue;
        }
        let name = std::ffi::CString::new(B64.decode(name_b64).expect("valid base64 name")).unwrap();
        let fd = shm_open(name.as_c_str(), OFlag::O_RDONLY, Mode::empty()).expect("segment exists");
        let size = std::num::NonZeroUsize::new(expected_len).unwrap();
        // SAFETY: a read-only shared mapping of a segment of at least `expected_len` bytes.
        let mapped = unsafe { mmap(None, size, ProtFlags::PROT_READ, MapFlags::MAP_SHARED, &fd, 0) }.expect("map");
        // SAFETY: the mapping is `expected_len` bytes and stays mapped until `munmap` below.
        let bytes = unsafe { std::slice::from_raw_parts(mapped.as_ptr() as *const u8, expected_len) }.to_vec();
        unsafe { munmap(mapped, expected_len) }.unwrap();
        drop(fd);
        shm_unlink(name.as_c_str()).unwrap();
        segments.push(bytes);
    }
    segments
}

#[test]
fn frames_above_the_worker_threshold_decode_to_the_input_on_direct_and_shm() {
    let _ring = ring_guard();
    let mut fx = Fx::new();
    // 640x480 RGBA is 1.17 MiB: scanned, hashed and (shm) copied on the worker threads.
    let (width, height) = (640u32, 480u32);
    let len = (width * height * 4) as usize;
    assert!(len >= 1024 * 1024);
    for animation in [false, true] {
        force_animation_support(Some(animation));
        let image_id = 40_200 + animation as u32;
        for mode in [TransportMode::Direct, TransportMode::Shm] {
            fx.set_transport_mode(mode);
            fx.forget_image_frame(image_id);
            for seed in [0u32, 1, 1, 0] {
                let rgba = ui_like_frame(width, height, seed);
                let (result, writes) = fx.capture(|fx| {
                    let (r, _) = match mode {
                        TransportMode::Direct => {
                            let (r, s) = fx.emit_direct_rgba_at_with_stats(&rgba, width, height, image_id, 0, 0, 0);
                            (r, s.raw_bytes)
                        }
                        TransportMode::Shm => {
                            let (r, s) = fx.emit_shm_rgba_at_with_stats(&rgba, width, height, image_id, 0, 0, 0);
                            (r, s.raw_bytes)
                        }
                    };
                    r
                });
                result.unwrap();
                let stream = writes.concat();
                let images = match mode {
                    TransportMode::Direct => decode_transmitted_images(&stream),
                    TransportMode::Shm => take_shm_segments(&stream, len),
                };
                // A repeat of the previous frame is skipped; anything else is exactly one image.
                assert!(images.len() <= 1, "{mode:?} seed {seed}");
                if let Some(image) = images.first() {
                    assert!(image == &rgba, "{mode:?} animation={animation} seed {seed}: decoded image differs");
                } else {
                    assert_eq!(seed, 1, "only the repeated frame may be skipped");
                }
            }
            fx.cleanup_all_shm_handles();
        }
    }
    force_animation_support(None);
}

/// Full pipeline on the real GPU at a size that takes the parallel paths: texture ->
/// readback -> emitted stream (direct inflate, shm segment) == `readback_rgba`.
#[test]
fn gpu_frame_above_the_worker_threshold_decodes_to_readback_rgba_on_direct_and_shm() {
    let _ring = ring_guard();
    use crate::composite::{readback_rgba, target_create, target_destroy};
    use crate::paint::PaintContext;
    let mut fx = Fx::new();
    force_animation_support(Some(true));
    let mut pctx = PaintContext::new();
    let (width, height) = (640u32, 480u32);
    let len = (width * height * 4) as usize;
    let target = target_create(&mut pctx, width, height).unwrap();
    let mut state = 0x7777_u64;
    for (index, mode) in [TransportMode::Direct, TransportMode::Shm].into_iter().enumerate() {
        fx.set_transport_mode(mode);
        let image_id = 40_300 + index as u32;
        for seed in [0u32, 1, 2] {
            let mut pixels = ui_like_frame(width, height, seed);
            for pixel in pixels.chunks_exact_mut(4) {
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
            let mut expected = vec![0u8; len];
            readback_rgba(&mut pctx, target, &mut expected).unwrap();
            let (result, writes) = fx.capture(|fx| fx.emit_frame(&mut pctx, target, image_id));
            result.unwrap();
            let stream = writes.concat();
            let images = match mode {
                TransportMode::Direct => decode_transmitted_images(&stream),
                TransportMode::Shm => take_shm_segments(&stream, len),
            };
            assert_eq!(images.len(), 1, "{mode:?} seed {seed}");
            assert!(images[0] == expected, "{mode:?} seed {seed}: emitted pixels differ from readback_rgba");
        }
        fx.cleanup_all_shm_handles();
        fx.forget_image_frame(image_id);
    }
    target_destroy(&mut pctx, target).unwrap();
    force_animation_support(None);
}

#[test]
fn direct_frame_larger_than_the_flush_buffer_streams_in_pieces_and_decodes_to_the_input() {
    let mut fx = Fx::new();
    force_animation_support(Some(true));
    // Noise barely compresses: ~1.2 MB of zlib, ~1.6 MB of escapes, written in several pieces.
    let (width, height) = (640u32, 480u32);
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut noise_frame = || -> Vec<u8> {
        (0..width * height * 4)
            .map(|_| {
                state ^= state << 13; state ^= state >> 7; state ^= state << 17;
                (state >> 32) as u8
            })
            .collect()
    };
    let image_id = 40_400;
    for (index, rgba) in [noise_frame(), noise_frame()].into_iter().enumerate() {
        let (result, writes) = fx.capture(|fx| fx.emit_direct_rgba_at(&rgba, width, height, image_id, 0, 0, 0));
        result.unwrap();
        assert!(writes.len() >= 2, "frame {index}: escapes beyond the flush buffer go out in pieces ({} writes)", writes.len());
        assert!(
            writes.iter().all(|piece| piece.len() <= DIRECT_FLUSH_BYTES + 8192),
            "frame {index}: every piece stays near the flush size"
        );
        // Cursor save/position first, restore last, whatever the split.
        assert!(writes.first().unwrap().starts_with(b"\x1b7\x1b[1;1H"));
        assert!(writes.last().unwrap().ends_with(b"\x1b8"));
        let images = decode_transmitted_images(&writes.concat());
        assert_eq!(images.len(), 1);
        assert!(images[0] == rgba, "frame {index}: decoded image differs");
    }
    // A sink that fails part-way reports the error and leaves no state claiming the frame shown.
    let rgba = noise_frame();
    fx.force_write_failure(true);
    let (result, _) = fx.capture(|fx| fx.emit_direct_rgba_at(&rgba, width, height, image_id, 0, 0, 0));
    assert!(result.is_err());
    fx.force_write_failure(false);
    let (result, writes) = fx.capture(|fx| fx.emit_direct_rgba_at(&rgba, width, height, image_id, 0, 0, 0));
    result.unwrap();
    assert!(!writes.is_empty(), "the failed frame was not remembered as shown");
    force_animation_support(None);
}

// ─── Hash-while-copy: identical frames, slots and the repeat predictor ─────

/// Frames above the worker threshold whose full-frame path hashes while it copies: whatever
/// the order of hash and copy, the same frames are skipped, every emitted segment is the
/// frame, and a skipped frame leaves no ring slot or segment behind.
#[test]
fn identical_shm_frames_emit_nothing_and_leave_no_slot_whichever_order_hashes_them() {
    let _ring = ring_guard();
    let mut fx = Fx::new();
    let (width, height) = (640u32, 480u32);
    let len = (width * height * 4) as usize;
    let image_id = 40_300;
    // Changed, repeated three times (the first repeat is detected after the copy, the rest
    // before it), changed back, changed again.
    for (step, seed) in [0u32, 1, 1, 1, 1, 0, 2, 2].into_iter().enumerate() {
        let rgba = ui_like_frame(width, height, seed);
        reset_hash_scan_count();
        let (result, writes) = fx.capture(|fx| fx.emit_shm_rgba_at_with_stats(&rgba, width, height, image_id, 0, 0, 0).0);
        result.unwrap();
        assert_eq!(hash_scan_count(), 1, "step {step}: the pixels are read for the digest once");
        let repeat = step > 0 && [0u32, 1, 1, 1, 1, 0, 2, 2][step - 1] == seed;
        let images = take_shm_segments(&writes.concat(), len);
        if repeat {
            assert!(writes.is_empty() && images.is_empty(), "step {step}: an identical frame emits nothing");
        } else {
            assert_eq!(images.len(), 1, "step {step}");
            assert!(images[0] == rgba, "step {step}: segment differs from the frame");
        }
        assert!(fx.shm_ring_is_drained(), "step {step}: no ring slot may stay claimed");
        fx.cleanup_all_shm_handles();
    }
}

/// An identical frame needs no slot, so a full ring must not turn a skip into an error.
#[test]
fn identical_frame_is_skipped_even_when_the_ring_has_no_free_slot() {
    let _ring = ring_guard();
    let mut fx = Fx::new();
    let (width, height) = (200u32, 100u32);
    let image_id = 40_301;
    let first = ui_like_frame(width, height, 0);
    let second = ui_like_frame(width, height, 1);
    // Nothing consumes the segments, so each emit holds a slot until the ring is full.
    for (seed, frame) in [(0u32, &first), (1, &second), (2, &ui_like_frame(width, height, 2))] {
        let (rc, _) = fx.emit_shm_rgba_at_with_stats(frame, width, height, image_id, 0, 0, 0);
        rc.unwrap_or_else(|error| panic!("seed {seed}: {error:?}"));
    }
    let latest = ui_like_frame(width, height, 2);
    let (rc, stats) = fx.emit_shm_rgba_at_with_stats(&latest, width, height, image_id, 0, 0, 0);
    assert!(rc.is_ok(), "the identical frame is skipped without a slot");
    assert_eq!((stats.raw_bytes, stats.payload_bytes), (0, 0));
    let (rc, _) = fx.emit_shm_rgba_at_with_stats(&first, width, height, image_id, 0, 0, 0);
    assert!(matches!(rc, Err(Error::ShmRingFull)), "a changed frame still needs a slot");
    fx.cleanup_all_shm_handles();
}
