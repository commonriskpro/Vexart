// Regression tests for font-system lock ownership (audit finding N1).
//
// Text containing a codepoint missing from the primary face (CJK, emoji) used
// to self-deadlock: the FFI entry points held SHARED_FONT_SYSTEM while layout
// re-locked it for fallback-face lookups. Each test runs on a worker thread
// with a watchdog so a regression fails instead of hanging the test binary.
// Assertions hold whether or not the machine has a fallback face for the glyph.

use super::*;
use crate::ffi::paint::vexart_font_render_batch;
use crate::ffi::panic::ERR_GPU_DEVICE_LOST;
use std::sync::mpsc;
use std::time::Duration;

const MIXED_TEXT: &str = "Hello \u{4e16}\u{754c} \u{1F600} world";

fn run_with_watchdog<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(Duration::from_secs(60))
        .expect("font call did not return: SHARED_FONT_SYSTEM self-deadlock")
}

fn build_batch(text: &str) -> Vec<u8> {
    let family = b"sans-serif";
    let mut item = Vec::new();
    for v in [10.0f32, 10.0, 16.0, 20.0, 0.0] {
        item.extend_from_slice(&v.to_le_bytes());
    }
    item.extend_from_slice(&0xFFFFFFFFu32.to_le_bytes());
    item.extend_from_slice(&400u16.to_le_bytes());
    item.extend_from_slice(&0u16.to_le_bytes());
    item.extend_from_slice(&(family.len() as u16).to_le_bytes());
    item.extend_from_slice(&(text.len() as u16).to_le_bytes());
    item.extend_from_slice(family);
    item.extend_from_slice(text.as_bytes());

    let total = 16 + item.len();
    let mut batch = Vec::new();
    batch.extend_from_slice(&0x56585458u32.to_le_bytes());
    batch.extend_from_slice(&1u32.to_le_bytes());
    batch.extend_from_slice(&1u32.to_le_bytes());
    batch.extend_from_slice(&(total as u32).to_le_bytes());
    batch.extend_from_slice(&item);
    batch
}

#[test]
fn test_layout_text_with_missing_glyphs_under_font_system_lock() {
    // Same ownership shape as the FFI entry points: the caller holds the lock
    // and lends the guard to layout.
    let layout = run_with_watchdog(|| {
        let mut system = lock_or_recover(&SHARED_FONT_SYSTEM);
        let resolved = system.query_face(&["sans-serif"], 400, false)?;
        Some(font::layout::layout_text(
            &mut system,
            MIXED_TEXT,
            &resolved.data,
            resolved.face_index,
            16.0,
            20.0,
            0.0,
        ))
    });
    let Some(layout) = layout else { return };
    assert_eq!(layout.lines.len(), 1);
    assert_eq!(layout.lines[0].text, MIXED_TEXT);
    assert!(layout.lines[0].width.is_finite() && layout.lines[0].width > 0.0);
}

#[test]
fn test_layout_measure_ffi_with_missing_glyphs() {
    let (rc, metrics) = run_with_watchdog(|| {
        let mut metrics = font::layout::LayoutMetrics::default();
        let fam = b"sans-serif";
        let rc = unsafe {
            vexart_font_layout_measure(
                MIXED_TEXT.as_ptr(),
                MIXED_TEXT.len() as u32,
                fam.as_ptr(),
                fam.len() as u32,
                16.0,
                20.0,
                0.0,
                400,
                0,
                &mut metrics,
                std::ptr::null_mut(),
                0,
            )
        };
        (rc, metrics)
    });
    assert_eq!(rc, OK);
    assert!(metrics.total_width.is_finite() && metrics.total_width > 0.0);
}

#[test]
fn test_render_text_with_missing_glyphs_returns() {
    // These lazily initialise the shared paint context; serialise with the
    // context-lifecycle tests that assert on its state.
    let _lock = lock_or_recover(&crate::tests::TEST_LOCK);
    let rc = run_with_watchdog(|| {
        let mut params = Vec::new();
        for v in [10.0f32, 10.0, 16.0, 20.0, 0.0] {
            params.extend_from_slice(&v.to_le_bytes());
        }
        params.extend_from_slice(&0xFFFFFFFFu32.to_le_bytes());
        params.extend_from_slice(&400u16.to_le_bytes());
        params.extend_from_slice(&0u16.to_le_bytes());
        params.extend_from_slice(b"sans-serif");
        let mut stats = FrameStats::default();
        unsafe {
            vexart_font_render_text(
                1,
                0,
                MIXED_TEXT.as_ptr(),
                MIXED_TEXT.len() as u32,
                params.as_ptr(),
                params.len() as u32,
                &mut stats,
            )
        }
    });
    // GPU-less CI may legitimately report a lost device; a hang is the failure.
    assert!(rc == OK || rc == ERR_GPU_DEVICE_LOST, "unexpected rc {rc}");
}

#[test]
fn test_render_batch_with_missing_glyphs_returns() {
    // These lazily initialise the shared paint context; serialise with the
    // context-lifecycle tests that assert on its state.
    let _lock = lock_or_recover(&crate::tests::TEST_LOCK);
    let rc = run_with_watchdog(|| {
        let batch = build_batch(MIXED_TEXT);
        let mut stats = 0u32;
        unsafe { vexart_font_render_batch(1, 0, batch.as_ptr(), batch.len() as u32, &mut stats) }
    });
    assert!(rc == OK || rc == ERR_GPU_DEVICE_LOST, "unexpected rc {rc}");
}

fn render_text_with(text: &str, weight: u16, flags: u16) -> i32 {
    let mut params = Vec::new();
    for v in [10.0f32, 10.0, 16.0, 20.0, 0.0] {
        params.extend_from_slice(&v.to_le_bytes());
    }
    params.extend_from_slice(&0xFFFFFFFFu32.to_le_bytes());
    params.extend_from_slice(&weight.to_le_bytes());
    params.extend_from_slice(&flags.to_le_bytes());
    params.extend_from_slice(b"sans-serif");
    let mut stats = FrameStats::default();
    unsafe {
        vexart_font_render_text(
            1,
            0,
            text.as_ptr(),
            text.len() as u32,
            params.as_ptr(),
            params.len() as u32,
            &mut stats,
        )
    }
}

fn render_batch_with(text: &str, weight: u16, flags: u16) -> i32 {
    let mut batch = build_batch(text);
    // Item layout: header(16) + 5*f32 + color(4) puts weight/flags at 40..44.
    batch[40..42].copy_from_slice(&weight.to_le_bytes());
    batch[42..44].copy_from_slice(&flags.to_le_bytes());
    let mut stats = 0u32;
    unsafe { vexart_font_render_batch(1, 0, batch.as_ptr(), batch.len() as u32, &mut stats) }
}

// A codepoint no primary face maps, so every render must go through the
// fallback-face lookup. The fallback cache is keyed by the exact
// (codepoint, weight, italic) each path requested, which makes the italic flag
// each path forwards observable independent of which fonts are installed.
const MISSING: char = '\u{10FFFF}';

#[test]
fn test_render_text_forwards_italic_to_fallback_lookup() {
    let _lock = lock_or_recover(&crate::tests::TEST_LOCK);
    let text = MISSING.to_string();
    for (weight, flags, italic) in [(701u16, 1u16, true), (703, 0, false)] {
        let rc = run_with_watchdog({
            let text = text.clone();
            move || render_text_with(&text, weight, flags)
        });
        if rc == ERR_GPU_DEVICE_LOST {
            return;
        }
        assert_eq!(rc, OK);
        let system = lock_or_recover(&SHARED_FONT_SYSTEM);
        assert!(
            system.fallback_entry(MISSING, weight, italic).is_some(),
            "render_text must request fallback with italic={italic}"
        );
        assert!(
            system.fallback_entry(MISSING, weight, !italic).is_none(),
            "render_text must not request fallback with italic={}",
            !italic
        );
    }
}

#[test]
fn test_render_text_and_batch_resolve_same_fallback_face() {
    let _lock = lock_or_recover(&crate::tests::TEST_LOCK);
    let text = MISSING.to_string();
    for (weight, flags, italic) in [(705u16, 1u16, true), (707, 0, false)] {
        let rc = run_with_watchdog({
            let text = text.clone();
            move || render_text_with(&text, weight, flags)
        });
        if rc == ERR_GPU_DEVICE_LOST {
            return;
        }
        assert_eq!(rc, OK);
        // The face render_text itself resolved, as recorded by its own request.
        let via_text = lock_or_recover(&SHARED_FONT_SYSTEM)
            .fallback_entry(MISSING, weight, italic)
            .expect("render_text must record a fallback lookup for its italic flag");

        // Fresh weight for the batch so its own request is what populates the cache.
        let bw = weight + 10;
        let rc = run_with_watchdog({
            let text = text.clone();
            move || render_batch_with(&text, bw, flags)
        });
        assert_eq!(rc, OK);
        let system = lock_or_recover(&SHARED_FONT_SYSTEM);
        assert!(system.fallback_entry(MISSING, bw, !italic).is_none());
        let via_batch = system
            .fallback_entry(MISSING, bw, italic)
            .expect("batch must record a fallback lookup for its italic flag");
        assert_eq!(via_text, via_batch, "same (char, italic) must pick the same face");
    }
}

#[test]
fn test_italic_fallback_requires_italic_face() {
    let mut system = lock_or_recover(&SHARED_FONT_SYSTEM);
    // 'A' exists in italic faces on every desktop OS; when one is installed the
    // italic request must resolve to an italic face.
    let Some(face) = system.find_face_for_codepoint('A', 400, true) else {
        return;
    };
    let resolved = face.parse().expect("parse");
    assert!(resolved.is_italic(), "italic fallback resolved an upright face");
}
