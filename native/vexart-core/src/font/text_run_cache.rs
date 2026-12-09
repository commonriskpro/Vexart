// native/vexart-core/src/font/text_run_cache.rs
// Text-run cache — memoises line breaking + glyph resolution for text items.
//
// `vexart_font_render_batch` used to re-run `layout_text` (Face::parse, line
// breaking, a String per line) and the per-codepoint atlas/fallback lookups for
// every text item on every repaint of its layer, even when nothing about the
// text had changed. A `TextRun` is the result of that work in *layout space*:
// per-glyph pen advance, quad size/offset (already scaled to pixels) and atlas
// UV/page. Position, colour and target size are applied at `emit` time, so
// moving or recolouring an item never misses.
//
// ── Key (what layout + glyph resolution actually depend on) ────────────────
//   text bytes                      line breaking, glyph set
//   primary face (data ptr + index) advances, glyph coverage, atlas identity
//   weight, italic                  fallback-face choice (`find_face_for_codepoint`)
//   font_size                       scale of advances / quads / missing-glyph pen step
//   line_height                     per-line baseline offset (raw value, not the
//                                   `<= 0 → 1.2 em` fallback `layout_lines` applies)
//   max_width                       wrapping
// `units_per_em` / `ascender` are functions of the face and so are not keyed.
// Floats are keyed by bit pattern. The batch API carries no letter spacing,
// alignment or white-space mode: `layout_text` fixes Normal/Normal. Not keyed
// because they are applied at emit time: x, y, colour, target size.
//
// ── Atlas invalidation ──────────────────────────────────────────────────────
// A run bakes atlas page/col/row UVs. Within one `MsdfAtlasManager` the atlas
// is append-only (glyphs are never evicted, moved or repacked; a full page
// just opens a new one), so a cached entry stays valid and every glyph it
// references is guaranteed to exist because the build step generated it. The
// only way slots change is the manager being replaced
// (`vexart_context_destroy` swaps in `MsdfAtlasManager::new()`), so each
// manager carries a process-unique `id` and `bind_atlas` clears the cache when
// the id differs from the one the entries were built against. Face data
// pointers are pinned by an `Arc` clone inside each run, so a pointer can never
// be recycled for a different face while an entry keyed on it is alive.
// Anything that changes the installed-face set must also clear this cache
// (same rule as `FontSystem::fallback_cache`).
//
// ── Ownership / eviction ────────────────────────────────────────────────────
// The cache is a field of `FontSystem`, i.e. owned by the same lock the FFI
// entry point already holds: no new lock, no new ordering. It is bounded by a
// byte budget with least-recently-used eviction. Rationale: a UI's text working
// set (a few thousand lines) fits easily, while streaming text that changes
// every frame inserts a fresh entry per frame and would otherwise grow without
// bound; LRU drops the stale revisions first. When an insert pushes the total
// over the budget, entries are evicted oldest-first down to half the budget, so
// the sort cost is amortised over many inserts. A single run larger than a
// quarter of the budget is not cached at all (huge one-off blobs must not flush
// the working set).

use std::collections::HashMap;
use std::sync::Arc;

use xxhash_rust::xxh3::xxh3_64_with_seed;

use crate::font::layout::layout_text;
use crate::font::msdf_atlas::{MsdfAtlasManager, MsdfGlyphEntry};
use crate::font::system::FontSystem;
use crate::paint::instances::MsdfGlyphInstance;

/// Byte budget for cached runs (see module comment).
const DEFAULT_BUDGET_BYTES: usize = 4 * 1024 * 1024;

/// Fixed per-entry overhead added to the measured payload (map slot, key, Arc).
const ENTRY_OVERHEAD_BYTES: usize = 160;

/// Everything a run depends on. Borrowed so the hit path allocates nothing.
#[derive(Clone, Copy)]
pub(crate) struct RunParams<'a> {
    pub(crate) text: &'a str,
    pub(crate) face_data: &'a Arc<Vec<u8>>,
    pub(crate) face_index: u32,
    pub(crate) units_per_em: f32,
    pub(crate) ascender: f32,
    pub(crate) font_size: f32,
    pub(crate) line_height: f32,
    pub(crate) max_width: f32,
    pub(crate) weight: u16,
    pub(crate) italic: bool,
}

impl RunParams<'_> {
    fn hash(&self) -> u64 {
        // Fold the fixed-size fields into the xxh3 seed; the text is the payload.
        let mut seed = Arc::as_ptr(self.face_data) as usize as u64;
        for v in [
            self.face_index as u64,
            self.weight as u64 | (self.italic as u64) << 16,
            self.font_size.to_bits() as u64 | (self.line_height.to_bits() as u64) << 32,
            self.max_width.to_bits() as u64,
        ] {
            seed = (seed.rotate_left(23) ^ v).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        }
        xxh3_64_with_seed(self.text.as_bytes(), seed)
    }
}

/// Owned copy of the key fields, kept to confirm a hash hit is a true hit.
struct RunKey {
    text: Box<str>,
    face_ptr: usize,
    face_index: u32,
    weight: u16,
    italic: bool,
    size_bits: u32,
    line_height_bits: u32,
    max_width_bits: u32,
}

impl RunKey {
    fn from_params(p: &RunParams<'_>) -> Self {
        Self {
            text: p.text.into(),
            face_ptr: Arc::as_ptr(p.face_data) as usize,
            face_index: p.face_index,
            weight: p.weight,
            italic: p.italic,
            size_bits: p.font_size.to_bits(),
            line_height_bits: p.line_height.to_bits(),
            max_width_bits: p.max_width.to_bits(),
        }
    }

    fn matches(&self, p: &RunParams<'_>) -> bool {
        self.face_ptr == Arc::as_ptr(p.face_data) as usize
            && self.face_index == p.face_index
            && self.weight == p.weight
            && self.italic == p.italic
            && self.size_bits == p.font_size.to_bits()
            && self.line_height_bits == p.line_height.to_bits()
            && self.max_width_bits == p.max_width.to_bits()
            && &*self.text == p.text
    }
}

/// One glyph in layout space, quad metrics already scaled to pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
struct RunGlyph {
    /// Pen advance in pixels (half an em for glyphs no face provides).
    advance: f32,
    /// Quad offset from the pen (x) / baseline (y), size, atlas UV rect.
    off_x: f32,
    off_y: f32,
    w: f32,
    h: f32,
    uv_x: f32,
    uv_y: f32,
    uv_w: f32,
    uv_h: f32,
    /// Shader atlas id (`page + 2`).
    atlas_id: u32,
    /// False for blank glyphs (spaces) and missing glyphs: advance only.
    has_quad: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct RunLine {
    /// `line_idx * line_height` — kept separate from `asc_scale` so `emit`
    /// reproduces the original `(y + line_off) + asc_scale` rounding exactly.
    line_off: f32,
    glyph_start: u32,
    glyph_end: u32,
}

/// Cached, position-independent text layout for one text item.
pub(crate) struct TextRun {
    lines: Vec<RunLine>,
    glyphs: Vec<RunGlyph>,
    /// `ascender * scale` in pixels.
    asc_scale: f32,
    /// Pins the primary face allocation so its address (part of the key and of
    /// the atlas key) cannot be reused by another face while this run lives.
    _face: Arc<Vec<u8>>,
}

impl TextRun {
    fn heap_bytes(&self, key_text_len: usize) -> usize {
        self.glyphs.capacity() * std::mem::size_of::<RunGlyph>()
            + self.lines.capacity() * std::mem::size_of::<RunLine>()
            + key_text_len
            + ENTRY_OVERHEAD_BYTES
    }

    /// Append this run's instances for an item at (`x`, `y`) in pixels, with
    /// `color` as RGBA in 0..1 and a target of `target_w` x `target_h`. The
    /// arithmetic mirrors the original per-item loop so output is bit-identical.
    pub(crate) fn emit(
        &self,
        x: f32,
        y: f32,
        target_w: f32,
        target_h: f32,
        color: [f32; 4],
        out: &mut Vec<MsdfGlyphInstance>,
    ) {
        for line in &self.lines {
            let baseline_y = (y + line.line_off + self.asc_scale).round();
            let mut pen_x = x;
            for g in &self.glyphs[line.glyph_start as usize..line.glyph_end as usize] {
                if g.has_quad {
                    let glyph_x = pen_x + g.off_x;
                    let glyph_y = baseline_y + g.off_y;
                    out.push(MsdfGlyphInstance {
                        x: (glyph_x / target_w) * 2.0 - 1.0,
                        y: 1.0 - (glyph_y / target_h) * 2.0,
                        w: (g.w / target_w) * 2.0,
                        h: -((g.h / target_h) * 2.0),
                        uv_x: g.uv_x,
                        uv_y: g.uv_y,
                        uv_w: g.uv_w,
                        uv_h: g.uv_h,
                        color_r: color[0],
                        color_g: color[1],
                        color_b: color[2],
                        color_a: color[3],
                        atlas_id: g.atlas_id,
                        msdf_flag: 1,
                        _pad1: 0,
                        _pad2: 0,
                    });
                }
                pen_x += g.advance;
            }
        }
    }
}

/// Lay out `p.text` and resolve every glyph through the atlas (generating
/// missing ones, falling back to other faces for codepoints the primary face
/// lacks). This is the miss path; it is also the uncached reference behaviour.
pub(crate) fn build_run(
    fonts: &mut FontSystem,
    atlas: &mut MsdfAtlasManager,
    p: &RunParams<'_>,
) -> TextRun {
    let scale = p.font_size / p.units_per_em.max(1.0);
    let layout = layout_text(
        fonts,
        p.text,
        p.face_data,
        p.face_index,
        p.font_size,
        p.line_height,
        p.max_width,
    );

    let mut glyphs: Vec<RunGlyph> = Vec::with_capacity(p.text.len());
    let mut lines: Vec<RunLine> = Vec::with_capacity(layout.lines.len());

    for (line_idx, line) in layout.lines.iter().enumerate() {
        let glyph_start = glyphs.len() as u32;
        for ch in line.text.chars() {
            let mut entry: Option<MsdfGlyphEntry> =
                atlas.get_or_generate(p.face_data, p.face_index, ch);
            if entry.is_none() {
                if let Some(fb) = fonts.find_face_for_codepoint(ch, p.weight, p.italic) {
                    entry = atlas.get_or_generate(&fb.data, fb.face_index, ch);
                }
            }
            let Some(e) = entry else {
                glyphs.push(RunGlyph {
                    advance: p.font_size * 0.5,
                    off_x: 0.0,
                    off_y: 0.0,
                    w: 0.0,
                    h: 0.0,
                    uv_x: 0.0,
                    uv_y: 0.0,
                    uv_w: 0.0,
                    uv_h: 0.0,
                    atlas_id: 0,
                    has_quad: false,
                });
                continue;
            };
            let has_quad = e.bbox_w > 0.0 && e.bbox_h > 0.0;
            glyphs.push(RunGlyph {
                advance: e.advance * scale,
                off_x: if has_quad { e.quad_offset_x(scale) } else { 0.0 },
                off_y: if has_quad { e.quad_offset_y(scale) } else { 0.0 },
                w: if has_quad { e.quad_w(scale) } else { 0.0 },
                h: if has_quad { e.quad_h(scale) } else { 0.0 },
                uv_x: e.uv_x(),
                uv_y: e.uv_y(),
                uv_w: e.uv_w(),
                uv_h: e.uv_h(),
                atlas_id: e.page + 2,
                has_quad,
            });
        }
        lines.push(RunLine {
            line_off: line_idx as f32 * p.line_height,
            glyph_start,
            glyph_end: glyphs.len() as u32,
        });
    }

    TextRun {
        lines,
        glyphs,
        asc_scale: p.ascender * scale,
        _face: Arc::clone(p.face_data),
    }
}

struct Slot {
    key: RunKey,
    run: TextRun,
    last_used: u64,
    bytes: usize,
}

/// Byte-budgeted LRU of [`TextRun`]s, owned by `FontSystem`.
pub(crate) struct TextRunCache {
    /// Id of the `MsdfAtlasManager` every entry was built against.
    atlas_id: u64,
    /// Keyed by the 64-bit key hash; the stored `RunKey` confirms the match, a
    /// colliding different key is simply a miss and is replaced on insert.
    map: HashMap<u64, Slot>,
    bytes: usize,
    tick: u64,
    budget: usize,
}

impl TextRunCache {
    pub(crate) fn new() -> Self {
        Self::with_budget(DEFAULT_BUDGET_BYTES)
    }

    pub(crate) fn with_budget(budget: usize) -> Self {
        Self {
            atlas_id: 0,
            map: HashMap::new(),
            bytes: 0,
            tick: 0,
            budget,
        }
    }

    /// Declare which atlas the caller is about to resolve glyphs against. If it
    /// is not the one the entries were built for, they are all stale: drop them.
    pub(crate) fn bind_atlas(&mut self, atlas_id: u64) {
        if self.atlas_id != atlas_id {
            self.clear();
            self.atlas_id = atlas_id;
        }
    }

    pub(crate) fn clear(&mut self) {
        self.map.clear();
        self.bytes = 0;
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.map.len()
    }

    #[cfg(test)]
    pub(crate) fn bytes(&self) -> usize {
        self.bytes
    }

    /// Look up a run, refreshing its recency.
    pub(crate) fn get(&mut self, p: &RunParams<'_>) -> Option<&TextRun> {
        self.tick += 1;
        let slot = self.map.get_mut(&p.hash())?;
        if !slot.key.matches(p) {
            return None;
        }
        slot.last_used = self.tick;
        Some(&slot.run)
    }

    /// Store a run built for `p` against the currently bound atlas.
    pub(crate) fn insert(&mut self, p: &RunParams<'_>, run: TextRun) {
        let bytes = run.heap_bytes(p.text.len());
        if bytes > self.budget / 4 {
            return;
        }
        self.tick += 1;
        let slot = Slot {
            key: RunKey::from_params(p),
            run,
            last_used: self.tick,
            bytes,
        };
        self.bytes += bytes;
        if let Some(old) = self.map.insert(p.hash(), slot) {
            self.bytes -= old.bytes;
        }
        if self.bytes > self.budget {
            self.evict_to(self.budget / 2);
        }
    }

    fn evict_to(&mut self, target: usize) {
        let mut by_age: Vec<(u64, u64)> = self.map.iter().map(|(k, s)| (s.last_used, *k)).collect();
        by_age.sort_unstable();
        for (_, k) in by_age {
            if self.bytes <= target {
                break;
            }
            if let Some(s) = self.map.remove(&k) {
                self.bytes -= s.bytes;
            }
        }
    }
}

impl Default for TextRunCache {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
#[path = "text_run_cache_tests.rs"]
mod tests;
