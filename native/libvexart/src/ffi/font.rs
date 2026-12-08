// native/libvexart/src/ffi/font.rs
// Font initialization, query, text rendering, and text measurement FFI exports.

use vexart_core::{
    Color, FrameStats, LayoutMetrics, LayoutOptions, LineRecord, TargetId, TextStyle, WhiteSpaceMode,
    WordBreakMode,
};

/// Decode the layout flag word: bit 0 italic, bits 1-2 white-space, bit 3 word-break.
fn layout_options(flags: u32) -> LayoutOptions {
    LayoutOptions {
        italic: (flags & 1) != 0,
        white_space: match (flags >> 1) & 0x3 {
            1 => WhiteSpaceMode::PreWrap,
            2 => WhiteSpaceMode::NoWrap,
            _ => WhiteSpaceMode::Normal,
        },
        word_break: match (flags >> 3) & 0x1 {
            1 => WordBreakMode::KeepAll,
            _ => WordBreakMode::Normal,
        },
    }
}
use crate::ffi::panic::{ERR_INVALID_ARG, OK};
use crate::ffi::{fail, with_context};
use crate::ffi_guard;

/// The `\0`-separated family list in `bytes`, or `fallback` when it is absent or not UTF-8.
fn families_of(bytes: Option<&[u8]>, drop_empty: bool) -> Vec<&str> {
    let list = bytes
        .and_then(|bytes| std::str::from_utf8(bytes).ok())
        .map(|text| {
            text.split('\0')
                .filter(|family| !drop_empty || !family.is_empty())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if list.is_empty() {
        vec!["sans-serif"]
    } else {
        list
    }
}

/// Initialize the font system by scanning system fonts.
/// Returns the number of font faces discovered, or negative on error.
#[no_mangle]
pub extern "C" fn vexart_font_init() -> i32 {
    ffi_guard!({ with_context(|ctx| ctx.font_count()) as i32 })
}

/// Query a font face by family name and return an opaque font handle.
///
/// # Safety
/// `families_ptr` must be valid for `families_len` bytes.
/// `out_handle` must be a valid mutable u64 pointer.
#[no_mangle]
pub unsafe extern "C" fn vexart_font_query(
    families_ptr: *const u8,
    families_len: u32,
    weight: u16,
    italic: u32,
    out_handle: *mut u64,
) -> i32 {
    ffi_guard!({
        if families_ptr.is_null() || families_len == 0 || out_handle.is_null() {
            return ERR_INVALID_ARG;
        }
        let str_bytes = std::slice::from_raw_parts(families_ptr, families_len as usize);
        let families = match std::str::from_utf8(str_bytes) {
            Ok(s) => s,
            Err(_) => return ERR_INVALID_ARG,
        };
        match with_context(|ctx| ctx.query_font(families, weight, italic != 0)) {
            Ok(handle) => {
                *out_handle = handle.raw();
                OK
            }
            Err(error) => fail(error),
        }
    })
}

/// Render text using the MSDF pipeline.
///
/// # Safety
/// All pointer args must be valid for their respective lengths.
#[no_mangle]
pub unsafe extern "C" fn vexart_font_render_text(
    _ctx: u64,
    target: u64,
    text_ptr: *const u8,
    text_len: u32,
    params_ptr: *const u8,
    params_len: u32,
    stats_out: *mut FrameStats,
) -> i32 {
    ffi_guard!({
        if text_ptr.is_null() || text_len == 0 || params_ptr.is_null() || params_len < 28 {
            if !stats_out.is_null() {
                *stats_out = FrameStats::default();
            }
            return OK;
        }

        let text_bytes = std::slice::from_raw_parts(text_ptr, text_len as usize);
        let text = match std::str::from_utf8(text_bytes) {
            Ok(s) => s,
            Err(_) => return ERR_INVALID_ARG,
        };

        let params = std::slice::from_raw_parts(params_ptr, params_len as usize);
        let f32_at = |at: usize| f32::from_le_bytes([params[at], params[at + 1], params[at + 2], params[at + 3]]);
        let flags = u16::from_le_bytes([params[26], params[27]]);
        let families = families_of((params_len > 28).then(|| &params[28..]), false);
        let style = TextStyle {
            x: f32_at(0),
            y: f32_at(4),
            font_size: f32_at(8),
            line_height: f32_at(12),
            max_width: f32_at(16),
            color: Color::from_rgba_u32(u32::from_le_bytes([params[20], params[21], params[22], params[23]])),
            weight: u16::from_le_bytes([params[24], params[25]]),
            italic: (flags & 1) != 0,
            families: &families,
        };

        match with_context(|ctx| ctx.render_text(TargetId::from_raw(target), text, &style)) {
            Ok(stats) => {
                if !stats_out.is_null() {
                    *stats_out = stats;
                }
                OK
            }
            Err(error) => fail(error),
        }
    })
}

/// Measure text width and height using font system metrics.
///
/// # Safety
/// All pointer args must be valid.
#[no_mangle]
pub unsafe extern "C" fn vexart_font_measure(
    text_ptr: *const u8,
    text_len: u32,
    families_ptr: *const u8,
    families_len: u32,
    font_size: f32,
    weight: u16,
    italic: u32,
    out_w: *mut f32,
    out_h: *mut f32,
) -> i32 {
    ffi_guard!({
        if out_w.is_null() || out_h.is_null() {
            return ERR_INVALID_ARG;
        }
        *out_w = 0.0;
        *out_h = 0.0;
        if text_ptr.is_null() || text_len == 0 {
            return OK;
        }
        let Ok(text) = std::str::from_utf8(std::slice::from_raw_parts(text_ptr, text_len as usize)) else {
            return OK;
        };
        let family_bytes = (!families_ptr.is_null() && families_len > 0)
            .then(|| std::slice::from_raw_parts(families_ptr, families_len as usize));
        let families = families_of(family_bytes, false);
        let (width, height) =
            with_context(|ctx| ctx.measure_text(text, &families, font_size, weight, italic != 0));
        *out_w = width;
        *out_h = height;
        OK
    })
}

/// Unified font layout, measurement, and line-breaking C-ABI endpoint.
///
/// # Safety
/// All pointer arguments must be valid for their respective lengths or null if optional.
#[no_mangle]
pub unsafe extern "C" fn vexart_font_layout_measure(
    text_ptr: *const u8,
    text_len: u32,
    families_ptr: *const u8,
    families_len: u32,
    font_size: f32,
    line_height: f32,
    max_width: f32,
    weight: u16,
    flags: u32,
    metrics_out: *mut LayoutMetrics,
    lines_out_ptr: *mut LineRecord,
    lines_out_cap: u32,
) -> i32 {
    ffi_guard!({
        if metrics_out.is_null() {
            return ERR_INVALID_ARG;
        }

        let text = if text_ptr.is_null() || text_len == 0 {
            ""
        } else {
            match std::str::from_utf8(std::slice::from_raw_parts(text_ptr, text_len as usize)) {
                Ok(s) => s,
                Err(_) => return ERR_INVALID_ARG,
            }
        };
        let family_bytes = (!families_ptr.is_null() && families_len > 0)
            .then(|| std::slice::from_raw_parts(families_ptr, families_len as usize));
        let families = families_of(family_bytes, true);
        let lines = (!lines_out_ptr.is_null() && lines_out_cap > 0)
            .then(|| std::slice::from_raw_parts_mut(lines_out_ptr, lines_out_cap as usize));

        let measured = with_context(|ctx| {
            ctx.layout_measure(
                text,
                &families,
                font_size,
                line_height,
                max_width,
                weight,
                layout_options(flags),
                lines,
            )
        });
        match measured {
            Ok(metrics) => {
                *metrics_out = metrics;
                OK
            }
            Err(error) => fail(error),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_layout_measure_preserves_multiword_font_family() {
        let has_helvetica_neue = with_context(|ctx| ctx.query_font("Helvetica Neue", 400, false)).is_ok();

        let text = "Hello typography";
        let mut single_metrics = LayoutMetrics::default();
        let fam_multi = b"Helvetica Neue";
        let rc = unsafe {
            vexart_font_layout_measure(
                text.as_ptr(),
                text.len() as u32,
                fam_multi.as_ptr(),
                fam_multi.len() as u32,
                16.0,
                24.0,
                0.0,
                400,
                0,
                &mut single_metrics,
                std::ptr::null_mut(),
                0,
            )
        };
        assert_eq!(rc, OK);
        assert!(single_metrics.total_width > 0.0);
        assert!((single_metrics.total_height - 24.0).abs() < 0.01);

        if has_helvetica_neue {
            // Verify NUL-delimited fallback list matches primary multi-word family, not space-split "Helvetica"
            let fam_list = b"Helvetica Neue\0sans-serif";
            let mut list_metrics = LayoutMetrics::default();
            let rc2 = unsafe {
                vexart_font_layout_measure(
                    text.as_ptr(),
                    text.len() as u32,
                    fam_list.as_ptr(),
                    fam_list.len() as u32,
                    16.0,
                    24.0,
                    0.0,
                    400,
                    0,
                    &mut list_metrics,
                    std::ptr::null_mut(),
                    0,
                )
            };
            assert_eq!(rc2, OK);
            assert!((list_metrics.total_width - single_metrics.total_width).abs() < 0.01);
        }
    }
}

#[cfg(test)]
#[path = "font_tests.rs"]
mod font_tests;
