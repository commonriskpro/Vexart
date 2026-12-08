//! Regression tests for font-system lock ownership (audit finding N1), at the `Context` level.
//!
//! Text containing a codepoint missing from the primary face (CJK, emoji) used to
//! self-deadlock: the entry points held the font system while layout re-locked it for
//! fallback-face lookups. Each test runs on a worker thread with a watchdog so a
//! regression fails instead of hanging the test binary. Assertions hold whether or not
//! the machine has a fallback face for the glyph.

use super::*;
use crate::font::layout::{WhiteSpaceMode, WordBreakMode};
use crate::font;
use crate::paint::Color;
use std::sync::mpsc;
use std::time::Duration;

const MIXED_TEXT: &str = "Hello \u{4e16}\u{754c} \u{1F600} world";

/// A codepoint no primary face maps, so every render must go through the fallback-face
/// lookup. The fallback cache is keyed by the exact (codepoint, weight, italic) each path
/// requested, which makes the italic flag each path forwards observable independent of
/// which fonts are installed.
const MISSING: char = '\u{10FFFF}';

/// Run `f` on a worker thread that owns `context`, failing if it does not return.
fn run_with_watchdog<T: Send + 'static>(
    mut context: Context,
    f: impl FnOnce(&mut Context) -> T + Send + 'static,
) -> (Context, T) {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let result = f(&mut context);
        let _ = tx.send((context, result));
    });
    rx.recv_timeout(Duration::from_secs(60))
        .expect("font call did not return: font system self-deadlock")
}

fn gpu_context() -> Option<Context> {
    match Context::new(ContextConfig::default()) {
        Ok(context) => Some(context),
        Err(Error::GpuInit(_)) => None,
        Err(error) => panic!("unexpected context error: {error}"),
    }
}

fn style<'a>(weight: u16, italic: bool, families: &'a [&'a str]) -> TextStyle<'a> {
    TextStyle {
        x: 10.0,
        y: 10.0,
        font_size: 16.0,
        line_height: 20.0,
        max_width: 0.0,
        color: Color::rgba(255, 255, 255, 255),
        weight,
        italic,
        families,
    }
}

fn build_batch(text: &str, weight: u16, flags: u16) -> Vec<u8> {
    let family = b"sans-serif";
    let mut item = Vec::new();
    for v in [10.0f32, 10.0, 16.0, 20.0, 0.0] {
        item.extend_from_slice(&v.to_le_bytes());
    }
    item.extend_from_slice(&0xFFFFFFFFu32.to_le_bytes());
    item.extend_from_slice(&weight.to_le_bytes());
    item.extend_from_slice(&flags.to_le_bytes());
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
    // Same ownership shape as the entry points: the caller holds the font system
    // and lends it to layout.
    let (_, layout) = run_with_watchdog(Context::without_gpu(), |context| {
        let system = context.font_system();
        let resolved = system.query_face(&["sans-serif"], 400, false)?;
        Some(font::layout::layout_text(
            system,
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
fn test_layout_measure_with_missing_glyphs() {
    let (_, metrics) = run_with_watchdog(Context::without_gpu(), |context| {
        context.layout_measure(
            MIXED_TEXT,
            &["sans-serif"],
            16.0,
            20.0,
            0.0,
            400,
            LayoutOptions { italic: false, white_space: WhiteSpaceMode::Normal, word_break: WordBreakMode::Normal },
            None,
        )
    });
    let metrics = metrics.expect("layout_measure");
    assert!(metrics.total_width.is_finite() && metrics.total_width > 0.0);
}

#[test]
fn test_render_text_and_batch_with_missing_glyphs_return() {
    let Some(context) = gpu_context() else { return };
    let (context, target) = run_with_watchdog(context, |context| context.create_target(64, 32));
    let target = target.expect("target");
    let (context, result) = run_with_watchdog(context, move |context| {
        context.render_text(target, MIXED_TEXT, &style(400, false, &["sans-serif"]))
    });
    assert!(result.is_ok(), "render_text: {result:?}");
    let (_, result) = run_with_watchdog(context, move |context| {
        context.render_text_batch_bytes(target, &build_batch(MIXED_TEXT, 400, 0))
    });
    assert!(result.is_ok(), "render_text_batch: {result:?}");
}

#[test]
fn test_render_text_forwards_italic_to_fallback_lookup() {
    let Some(mut context) = gpu_context() else { return };
    let target = context.create_target(64, 32).unwrap();
    let text = MISSING.to_string();
    for (weight, italic) in [(701u16, true), (703, false)] {
        match context.render_text(target, &text, &style(weight, italic, &["sans-serif"])) {
            Err(Error::GpuDeviceLost) => return,
            result => {
                result.expect("render_text");
            }
        }
        let system = context.font_system();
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
    let Some(mut context) = gpu_context() else { return };
    let target = context.create_target(64, 32).unwrap();
    let text = MISSING.to_string();
    for (weight, italic) in [(705u16, true), (707, false)] {
        context
            .render_text(target, &text, &style(weight, italic, &["sans-serif"]))
            .expect("render_text");
        // The face render_text itself resolved, as recorded by its own request.
        let via_text = context
            .font_system()
            .fallback_entry(MISSING, weight, italic)
            .expect("render_text must record a fallback lookup for its italic flag");

        // Fresh weight for the batch so its own request is what populates the cache.
        let batch_weight = weight + 10;
        let batch = build_batch(&text, batch_weight, u16::from(italic));
        context.render_text_batch_bytes(target, &batch).expect("render_text_batch");
        let system = context.font_system();
        assert!(system.fallback_entry(MISSING, batch_weight, !italic).is_none());
        let via_batch = system
            .fallback_entry(MISSING, batch_weight, italic)
            .expect("batch must record a fallback lookup for its italic flag");
        assert_eq!(via_text, via_batch, "same (char, italic) must pick the same face");
    }
}

#[test]
fn test_italic_fallback_requires_italic_face() {
    // 'A' exists in italic faces on every desktop OS; when one is installed the
    // italic request must resolve to an italic face.
    let mut context = Context::without_gpu();
    let Some(face) = context.font_system().find_face_for_codepoint('A', 400, true) else {
        return;
    };
    let resolved = face.parse().expect("parse");
    assert!(resolved.is_italic(), "italic fallback resolved an upright face");
}

/// Render `draw` onto a cleared 96x48 target and read its pixels back.
fn render_pixels(context: &mut Context, draw: impl FnOnce(&mut Context, TargetId)) -> Vec<u8> {
    let target = context.create_target(96, 48).unwrap();
    context
        .begin_layer(target, LoadMode::Clear(Color::rgba(10, 20, 30, 255)))
        .unwrap();
    draw(context, target);
    context.end_layer(target).unwrap();
    let mut pixels = vec![0u8; 96 * 48 * 4];
    context.readback_rgba(target, &mut pixels).unwrap();
    context.destroy_target(target).unwrap();
    pixels
}

#[test]
fn test_decoded_batch_carries_every_wire_field() {
    let batch = build_batch("Hi", 700, 1);
    let runs = decode_text_batch(&batch).expect("decode");
    assert_eq!(
        runs,
        vec![TextRun {
            x: 10.0,
            y: 10.0,
            font_size: 16.0,
            line_height: 20.0,
            max_width: 0.0,
            color: Color::rgba(255, 255, 255, 255),
            weight: 700,
            italic: true,
            families: "sans-serif",
            text: "Hi",
        }]
    );
    // Only the italic bit of the flag word means anything.
    assert!(!decode_text_batch(&build_batch("Hi", 700, 0)).unwrap()[0].italic);
    assert!(decode_text_batch(&build_batch("Hi", 700, 0x8000)).unwrap()[0].families == "sans-serif");
}

#[test]
fn test_typed_text_batch_renders_pixel_identical_to_the_bytes_path() {
    let Some(mut context) = gpu_context() else { return };
    let batch = build_batch("Typed vs bytes", 400, 0);
    let via_bytes = render_pixels(&mut context, |ctx, target| {
        ctx.render_text_batch_bytes(target, &batch).unwrap();
    });
    let via_runs = render_pixels(&mut context, |ctx, target| {
        let runs = decode_text_batch(&batch).unwrap();
        ctx.render_text_batch(target, &runs).unwrap();
    });
    let hand_built = render_pixels(&mut context, |ctx, target| {
        let run = TextRun {
            x: 10.0,
            y: 10.0,
            font_size: 16.0,
            line_height: 20.0,
            max_width: 0.0,
            color: Color::rgba(255, 255, 255, 255),
            weight: 400,
            italic: false,
            families: "sans-serif",
            text: "Typed vs bytes",
        };
        ctx.render_text_batch(target, &[run]).unwrap();
    });
    assert!(via_bytes.iter().any(|&byte| byte > 40), "the text must have drawn something");
    assert_eq!(via_bytes, via_runs);
    assert_eq!(via_bytes, hand_built);
}

#[test]
fn test_malformed_batches_are_rejected_before_any_drawing() {
    let mut context = Context::without_gpu();
    let target = TargetId::DEFAULT;
    assert!(matches!(context.render_text_batch_bytes(target, &[0u8; 4]), Err(Error::InvalidArg(_))));
    let mut batch = build_batch("Hi", 400, 0);
    batch[0] ^= 0xFF;
    assert!(matches!(context.render_text_batch_bytes(target, &batch), Err(Error::InvalidArg(_))));
    let batch = build_batch("Hi", 400, 0);
    assert!(decode_text_batch(&batch[..batch.len() - 1]).is_err());
}

#[test]
fn test_item_count_beyond_the_payload_is_rejected_without_reserving() {
    let mut batch = build_batch("Hi", 400, 0);
    batch[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(matches!(decode_text_batch(&batch), Err(Error::InvalidArg(_))));
    let mut context = Context::without_gpu();
    assert!(matches!(
        context.render_text_batch_bytes(TargetId::DEFAULT, &batch),
        Err(Error::InvalidArg(_))
    ));
}
