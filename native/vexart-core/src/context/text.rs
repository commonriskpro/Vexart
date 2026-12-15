// native/vexart-core/src/context/text.rs
// Font queries, text measurement and MSDF text rendering of a `Context`.
//
// The font system and the MSDF atlas are plain fields of the owning `Context`, borrowed
// disjointly: layout is lent the font system, glyph generation the atlas, and the GPU
// upload the paint context, all from one `&mut self`. No lock is taken anywhere in this
// file, which is what makes the lock re-entrancy that once deadlocked fallback-glyph
// layout (`5065e84`) impossible by construction.

use std::sync::Arc;
use std::thread::JoinHandle;

use super::{Context, FontHandle, TargetId};
use crate::error::{Error, Result};
use crate::font::layout::{LayoutMetrics, LineRecord, WhiteSpaceMode, WordBreakMode};
use crate::font::msdf_atlas::{MsdfAtlasManager, MsdfGlyphEntry};
use crate::font::system::FontSystem;
use crate::font::{self, text_run_cache};
use crate::paint::instances::MsdfGlyphInstance;
use crate::paint::{Color, PaintContext};
use crate::text;
use crate::types::FrameStats;

/// `"VXTX"`: first word of a packed text batch.
const BATCH_MAGIC: u32 = 0x56585458;
const BATCH_VERSION: u32 = 1;
const BATCH_HEADER_BYTES: usize = 16;
const BATCH_ITEM_BYTES: usize = 32;

/// Font database and MSDF atlas.
///
/// Scanning the system fonts costs ~10 ms, so `new` starts the scan on its own thread (the
/// caller goes on to create the GPU device and pipelines meanwhile) and the first consumer of
/// `fonts()` joins it, waiting only for what has not finished yet. `TextState` owns that
/// thread: `Drop` joins it, so no scan outlives the context that started it.
pub(crate) struct TextState {
    fonts: Option<FontSystem>,
    /// The scan in flight; `None` once adopted into `fonts` (or if the spawn failed, in
    /// which case the scan simply runs on first use, as it always did).
    scan: Option<JoinHandle<FontSystem>>,
    atlas: MsdfAtlasManager,
    /// Glyph instances of the last `render_text_batch`, kept so a steady frame reuses the
    /// allocation instead of growing a new `Vec`.
    glyph_scratch: Vec<MsdfGlyphInstance>,
}

impl TextState {
    pub(crate) fn new() -> Self {
        // If the thread cannot be spawned the scan stays lazy: correct, only without the head start.
        let scan = std::thread::Builder::new()
            .name("vexart-font-scan".into())
            .spawn(|| {
                crate::qos::set_current_thread_utility();
                FontSystem::new()
            })
            .ok();
        Self {
            fonts: None,
            scan,
            atlas: MsdfAtlasManager::new(),
            glyph_scratch: Vec::new(),
        }
    }

    /// The font system: waits for the background scan if it is still running.
    fn fonts(&mut self) -> &mut FontSystem {
        self.adopt_scan();
        self.fonts.get_or_insert_with(FontSystem::new)
    }

    /// Take the result of the background scan. A panic on that thread already surfaced
    /// there; the scan is then redone on the caller's thread, which reports it again.
    fn adopt_scan(&mut self) {
        let Some(scan) = self.scan.take() else { return };
        self.fonts = scan.join().ok();
    }

    /// Both halves at once, for code that lends one to layout while filling the other.
    fn split(&mut self) -> (&mut FontSystem, &mut MsdfAtlasManager) {
        self.adopt_scan();
        (self.fonts.get_or_insert_with(FontSystem::new), &mut self.atlas)
    }

    /// Drop what text rendering can rebuild: the memoised runs and the glyph instance scratch.
    /// The font database, the faces and the MSDF atlas stay (the atlas is append-only and
    /// every run baked against it must stay valid).
    pub(crate) fn trim(&mut self) {
        if let Some(fonts) = self.fonts.as_mut() {
            fonts.text_runs.clear();
        }
        self.glyph_scratch = Vec::new();
    }

    /// Replace the atlas with a fresh one. Text-run cache entries built against the old
    /// atlas are dropped the next time they are looked up (`bind_atlas`).
    pub(crate) fn reset_atlas(&mut self) {
        self.atlas = MsdfAtlasManager::new();
    }
}

/// Style of one text run for `Context::render_text`.
#[derive(Debug, Clone, Copy)]
pub struct TextStyle<'a> {
    pub x: f32,
    pub y: f32,
    pub font_size: f32,
    pub line_height: f32,
    pub max_width: f32,
    pub color: Color,
    pub weight: u16,
    pub italic: bool,
    /// Family fallback chain; first match wins.
    pub families: &'a [&'a str],
}

/// One text run of `Context::render_text_batch`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextRun<'a> {
    pub x: f32,
    pub y: f32,
    pub font_size: f32,
    pub line_height: f32,
    pub max_width: f32,
    pub color: Color,
    pub weight: u16,
    pub italic: bool,
    /// Family fallback chain separated by NUL bytes (as `Context::query_font` takes it);
    /// first match wins. Empty means `sans-serif`.
    pub families: &'a str,
    pub text: &'a str,
}

/// Layout options of `Context::layout_measure`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LayoutOptions {
    pub italic: bool,
    pub white_space: WhiteSpaceMode,
    pub word_break: WordBreakMode,
}

/// A glyph colour as the MSDF instances carry it. The channel division is done in f32,
/// unlike the shape colours (`Color::to_f32`), so glyph bytes stay what they have always been.
fn glyph_color(color: Color) -> [f32; 4] {
    let unit = |channel: u8| channel as f32 / 255.0;
    [unit(color.r), unit(color.g), unit(color.b), unit(color.a)]
}

/// Decode a packed text batch (header `VXTX`, 32-byte items each followed by its family
/// and text bytes) into runs that borrow from `batch`. Every item is validated, including
/// the ones a renderer would skip.
pub fn decode_text_batch(batch: &[u8]) -> Result<Vec<TextRun<'_>>> {
    let (item_count, total_bytes) = text_batch_header(batch)?;
    let mut runs = Vec::with_capacity(item_count as usize);
    let mut offset = BATCH_HEADER_BYTES;
    for _ in 0..item_count {
        if offset + BATCH_ITEM_BYTES > total_bytes {
            return Err(Error::invalid("text batch item is truncated"));
        }
        let item = &batch[offset..];
        let f32_at = |at: usize| f32::from_le_bytes([item[at], item[at + 1], item[at + 2], item[at + 3]]);
        let color_rgba = u32::from_le_bytes([item[20], item[21], item[22], item[23]]);
        let weight = u16::from_le_bytes([item[24], item[25]]);
        let flags = u16::from_le_bytes([item[26], item[27]]);
        let family_len = u16::from_le_bytes([item[28], item[29]]) as usize;
        let text_len = u16::from_le_bytes([item[30], item[31]]) as usize;

        let item_total = BATCH_ITEM_BYTES + family_len + text_len;
        if offset + item_total > total_bytes {
            return Err(Error::invalid("text batch item overruns the batch"));
        }
        let family_bytes = &item[BATCH_ITEM_BYTES..BATCH_ITEM_BYTES + family_len];
        let text_bytes = &item[BATCH_ITEM_BYTES + family_len..item_total];
        offset += item_total;

        runs.push(TextRun {
            x: f32_at(0),
            y: f32_at(4),
            font_size: f32_at(8),
            line_height: f32_at(12),
            max_width: f32_at(16),
            color: Color::from_rgba_u32(color_rgba),
            weight,
            italic: (flags & 1) != 0,
            families: std::str::from_utf8(family_bytes)
                .map_err(|_| Error::invalid("text batch item family is not UTF-8"))?,
            text: std::str::from_utf8(text_bytes)
                .map_err(|_| Error::invalid("text batch item text is not UTF-8"))?,
        });
    }
    Ok(runs)
}

/// Validate a batch header; returns `(item_count, total_bytes)`.
fn text_batch_header(batch: &[u8]) -> Result<(u32, usize)> {
    if batch.len() < BATCH_HEADER_BYTES {
        return Err(Error::invalid("text batch is smaller than its header"));
    }
    let word = |at: usize| u32::from_le_bytes([batch[at], batch[at + 1], batch[at + 2], batch[at + 3]]);
    let (magic, version, item_count, total_bytes) = (word(0), word(4), word(8), word(12) as usize);
    if magic != BATCH_MAGIC
        || version != BATCH_VERSION
        || batch.len() < total_bytes
        || total_bytes < BATCH_HEADER_BYTES
    {
        return Err(Error::invalid("text batch header is invalid"));
    }
    // Every item takes at least `BATCH_ITEM_BYTES`, so a larger count cannot be honest.
    // Rejecting it here also bounds the `Vec` capacity `decode_text_batch` reserves.
    if item_count as usize > (total_bytes - BATCH_HEADER_BYTES) / BATCH_ITEM_BYTES {
        return Err(Error::invalid("text batch item count exceeds its payload"));
    }
    Ok((item_count, total_bytes))
}

/// Upload the glyphs staged on every dirty MSDF atlas page, creating the page's GPU
/// texture (blank) first when it does not exist yet.
fn upload_dirty_atlas_pages(pctx: &mut PaintContext, atlas: &mut MsdfAtlasManager) {
    let page_size = atlas.page_size();
    for (page_idx, page) in atlas.pages.iter_mut().enumerate() {
        if !page.dirty {
            continue;
        }
        let msdf_atlas_id = (page_idx as u32) + 2;
        if msdf_atlas_id <= 15 {
            if !pctx.atlases.contains(msdf_atlas_id) {
                let _ = pctx.atlases.load_atlas_blank(
                    &pctx.wgpu.device,
                    &pctx.wgpu.queue,
                    &pctx.wgpu.image_bind_group_layout,
                    msdf_atlas_id,
                    page_size,
                    page_size,
                );
            }
            for sub in &page.dirty_subregions {
                let _ = pctx.atlases.update_subregion(
                    &pctx.wgpu.queue,
                    msdf_atlas_id,
                    sub.x,
                    sub.y,
                    sub.width,
                    sub.height,
                    &page.staged,
                    sub.width * 4,
                    sub.offset as u64,
                );
            }
        }
        page.finish_upload();
    }
}

/// Target size in pixels for glyph-space → NDC conversion; unknown or empty targets
/// fall back to 1920x1080.
fn target_dims(pctx: &PaintContext, target: TargetId, fallback_when_missing: bool) -> (f32, f32) {
    let missing = (1920.0, 1080.0);
    if target.0 == 0 {
        return missing;
    }
    // A view is laid out at its own size: the viewport maps clip space to its window.
    let found = pctx.targets.frame(target.0).map(|f| (f.size.0 as f32, f.size.1 as f32));
    let (w, h) = found.unwrap_or(missing);
    if fallback_when_missing {
        (if w <= 0.0 { 1920.0 } else { w }, if h <= 0.0 { 1080.0 } else { h })
    } else {
        (w, h)
    }
}

impl Drop for TextState {
    fn drop(&mut self) {
        if let Some(scan) = self.scan.take() {
            // The result is not wanted; a panic on the thread already surfaced there.
            let _ = scan.join();
        }
    }
}

impl Context {
    /// Direct access to the font system, for tests that inspect its caches.
    #[cfg(test)]
    pub(crate) fn font_system(&mut self) -> &mut FontSystem {
        self.text.fonts()
    }

    /// Number of font faces on this system (scans the system fonts on first use).
    pub fn font_count(&mut self) -> usize {
        self.text.fonts().face_count()
    }

    /// Resolve a font face by its NUL-separated family fallback list.
    pub fn query_font(&mut self, families: &str, weight: u16, italic: bool) -> Result<FontHandle> {
        let list: Vec<&str> = families.split('\0').collect();
        match self.text.fonts().query_face(&list, weight, italic) {
            Some(face) => Ok(FontHandle(Arc::as_ptr(&face.data) as u64)),
            None => Err(Error::InvalidFont(format!(
                "no font found for families={families} weight={weight}"
            ))),
        }
    }

    /// Measure unwrapped text with the face's advance widths: `(width, height)`.
    /// Unresolvable faces measure as zero.
    pub fn measure_text(
        &mut self,
        text: &str,
        families: &[&str],
        font_size: f32,
        weight: u16,
        italic: bool,
    ) -> (f32, f32) {
        let Some(resolved) = self.text.fonts().query_face(families, weight, italic) else {
            return (0.0, 0.0);
        };
        let Some(face) = resolved.parse() else {
            return (0.0, 0.0);
        };
        let scale = font_size / face.units_per_em() as f32;
        let mut width = 0.0f32;
        let mut lines = 1u32;
        for ch in text.chars() {
            if ch == '\n' {
                lines += 1;
                continue;
            }
            if let Some(glyph_id) = face.glyph_index(ch) {
                width += face.glyph_hor_advance(glyph_id).unwrap_or(0) as f32 * scale;
            } else {
                width += font_size * 0.5;
            }
        }
        (width, lines as f32 * font_size * 1.2)
    }

    /// Lay out `text` (wrapping, fallback faces) and return its metrics; per-line records are
    /// written into `lines` as far as it has room. An empty `text` is one empty line.
    #[allow(clippy::too_many_arguments)]
    pub fn layout_measure(
        &mut self,
        text: &str,
        families: &[&str],
        font_size: f32,
        line_height: f32,
        max_width: f32,
        weight: u16,
        options: LayoutOptions,
        lines: Option<&mut [LineRecord]>,
    ) -> Result<LayoutMetrics> {
        let eff_line_height = if line_height > 0.0 { line_height } else { font_size * 1.2 };

        if text.is_empty() {
            if let Some(first) = lines.and_then(|lines| lines.first_mut()) {
                *first = LineRecord {
                    start_byte: 0,
                    end_byte: 0,
                    width: 0.0,
                    glyph_count: 0,
                };
            }
            return Ok(LayoutMetrics {
                total_width: 0.0,
                total_height: eff_line_height,
                max_content_width: 0.0,
                min_content_width: 0.0,
                line_count: 1,
                glyph_count: 0,
            });
        }

        let system = self.text.fonts();
        let resolved = match system.query_face(families, weight, options.italic) {
            Some(face) => face,
            None => match system.query_face(&["sans-serif"], weight, options.italic) {
                Some(face) => face,
                None => {
                    // No usable face anywhere: approximate half an em per byte.
                    let approx = text.len() as f32 * font_size * 0.5;
                    let glyphs = text.chars().count() as u32;
                    if let Some(first) = lines.and_then(|lines| lines.first_mut()) {
                        *first = LineRecord {
                            start_byte: 0,
                            end_byte: text.len() as u32,
                            width: approx,
                            glyph_count: glyphs,
                        };
                    }
                    return Ok(LayoutMetrics {
                        total_width: approx,
                        total_height: eff_line_height,
                        max_content_width: approx,
                        min_content_width: font_size * 0.5,
                        line_count: 1,
                        glyph_count: glyphs,
                    });
                }
            },
        };
        let face = resolved
            .parse()
            .ok_or_else(|| Error::invalid("font face could not be parsed"))?;

        // `system` is lent to the layout for fallback-face lookups: the one borrower.
        let (metrics, _written) = font::layout::layout_measure(
            system,
            text,
            &face,
            font_size,
            eff_line_height,
            max_width,
            weight,
            options.italic,
            options.white_space,
            options.word_break,
            lines,
        );
        Ok(metrics)
    }

    /// Render one text run with the MSDF pipeline. Returns the primitive count in
    /// `FrameStats` (all zero when nothing was drawn).
    pub fn render_text(&mut self, target: TargetId, text: &str, style: &TextStyle) -> Result<FrameStats> {
        let color = glyph_color(style.color);

        let Some(resolved) = self
            .text
            .fonts()
            .query_face(style.families, style.weight, style.italic)
        else {
            return Ok(FrameStats::default());
        };

        let pctx = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        let (target_w, target_h) = target_dims(pctx, target, false);

        let face_data = resolved.data.clone();
        let face_index = resolved.face_index;
        let face = resolved
            .parse()
            .ok_or_else(|| Error::invalid("font face could not be parsed"))?;

        let scale = style.font_size / face.units_per_em() as f32;
        // Ascender in font units → pixels: the baseline offset from the line top.
        let ascender = face.ascender() as f32;

        let (fonts, atlas) = self.text.split();
        let layout = font::layout::layout_text(
            fonts,
            text,
            &face_data,
            face_index,
            style.font_size,
            style.line_height,
            style.max_width,
        );

        let mut instances: Vec<MsdfGlyphInstance> = Vec::new();
        for (line_idx, line) in layout.lines.iter().enumerate() {
            // pen_y is the TOP of the line box. The baseline sits at ascender below.
            let baseline_y =
                (style.y + line_idx as f32 * style.line_height + ascender * scale).round();
            let mut pen_x = style.x;

            for ch in line.text.chars() {
                let entry: Option<MsdfGlyphEntry> = match atlas.get_or_generate(&face_data, face_index, ch) {
                    Some(entry) => Some(entry),
                    None => fonts
                        .find_face_for_codepoint(ch, style.weight, style.italic)
                        .and_then(|fallback| atlas.get_or_generate(&fallback.data, fallback.face_index, ch)),
                };
                let Some(entry) = entry else {
                    pen_x += style.font_size * 0.5;
                    continue;
                };

                let advance = entry.advance * scale;

                if entry.bbox_w > 0.0 && entry.bbox_h > 0.0 {
                    let glyph_w = entry.quad_w(scale);
                    let glyph_h = entry.quad_h(scale);
                    let glyph_x = pen_x + entry.quad_offset_x(scale);
                    let glyph_y = baseline_y + entry.quad_offset_y(scale);

                    instances.push(MsdfGlyphInstance {
                        x: (glyph_x / target_w) * 2.0 - 1.0,
                        y: 1.0 - (glyph_y / target_h) * 2.0,
                        w: (glyph_w / target_w) * 2.0,
                        h: -((glyph_h / target_h) * 2.0),
                        uv_x: entry.uv_x(),
                        uv_y: entry.uv_y(),
                        uv_w: entry.uv_w(),
                        uv_h: entry.uv_h(),
                        color_r: color[0],
                        color_g: color[1],
                        color_b: color[2],
                        color_a: color[3],
                        atlas_id: entry.page + 2,
                        msdf_flag: 1,
                        _pad1: 0,
                        _pad2: 0,
                    });
                }
                pen_x += advance;
            }
        }

        upload_dirty_atlas_pages(pctx, atlas);

        if instances.is_empty() {
            return Ok(FrameStats::default());
        }

        text::dispatch_glyph_instances(pctx, target.0, &instances)?;
        Ok(FrameStats {
            primitives: instances.len() as u32,
            draw_calls: 1,
            ..FrameStats::default()
        })
    }

    /// Render a packed batch of text runs (see `decode_text_batch`). Returns the number of
    /// glyphs drawn.
    pub fn render_text_batch_bytes(&mut self, target: TargetId, batch: &[u8]) -> Result<u32> {
        let (item_count, _) = text_batch_header(batch)?;
        if item_count == 0 {
            return Ok(0);
        }
        self.ensure_gpu()?;
        let runs = decode_text_batch(batch)?;
        self.render_text_batch(target, &runs)
    }

    /// Render text runs onto `target` in one draw. Runs with empty text or a non-positive
    /// font size are skipped. Returns the number of glyphs drawn.
    pub fn render_text_batch(&mut self, target: TargetId, runs: &[TextRun<'_>]) -> Result<u32> {
        if runs.is_empty() {
            return Ok(0);
        }

        let pctx = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        let (target_w, target_h) = target_dims(pctx, target, true);

        let mut instances = std::mem::take(&mut self.text.glyph_scratch);
        instances.clear();
        let (fonts, atlas) = self.text.split();
        // Entries built against a replaced atlas hold stale slots: drop them.
        fonts.text_runs.bind_atlas(atlas.id());

        struct CachedFace<'r> {
            family: &'r str,
            weight: u16,
            italic: bool,
            data: Arc<Vec<u8>>,
            face_index: u32,
            units_per_em: f32,
            ascender: f32,
        }

        let mut cached_face: Option<CachedFace<'_>> = None;

        for run in runs {
            let TextRun { x, y, font_size, line_height, max_width, weight, italic, text, .. } = *run;
            if text.is_empty() || font_size <= 0.0 {
                continue;
            }

            let family_norm = if run.families.is_empty() { "sans-serif" } else { run.families };

            let is_match = match &cached_face {
                Some(cf) => cf.family == family_norm && cf.weight == weight && cf.italic == italic,
                None => false,
            };

            if !is_match {
                // Up to eight families on the stack; a longer list is truncated like the
                // measure path in the frontends.
                let mut names = [""; 8];
                let mut count = 0;
                for f in family_norm.split('\0').take(8) {
                    names[count] = f;
                    count += 1;
                }
                cached_face = fonts.query_face(&names[..count], weight, italic).and_then(|rf| {
                    let parsed = rf.parse()?;
                    Some(CachedFace {
                        family: family_norm,
                        weight,
                        italic,
                        data: rf.data.clone(),
                        face_index: rf.face_index,
                        units_per_em: parsed.units_per_em() as f32,
                        ascender: parsed.ascender() as f32,
                    })
                });
            }

            let Some(face) = &cached_face else {
                continue;
            };

            let color = glyph_color(run.color);

            // Layout + glyph resolution is memoised in layout space; position, colour and
            // target size are applied by `emit`. A hit needs no atlas work: the atlas is
            // append-only within `atlas.id()`, so every glyph a cached run references
            // already exists.
            let params = text_run_cache::RunParams {
                text,
                face_data: &face.data,
                face_index: face.face_index,
                units_per_em: face.units_per_em,
                ascender: face.ascender,
                font_size,
                line_height,
                max_width,
                weight,
                italic,
            };

            if let Some(run) = fonts.text_runs.get(&params) {
                run.emit(x, y, target_w, target_h, color, &mut instances);
                continue;
            }
            let run = text_run_cache::build_run(fonts, atlas, &params);
            run.emit(x, y, target_w, target_h, color, &mut instances);
            fonts.text_runs.insert(&params, run);
        }

        upload_dirty_atlas_pages(pctx, atlas);

        let total_glyphs = instances.len() as u32;
        let drawn = if instances.is_empty() {
            Ok(())
        } else {
            text::dispatch_glyph_instances(pctx, target.0, &instances)
        };
        self.text.glyph_scratch = instances;
        drawn?;
        Ok(total_glyphs)
    }
}
