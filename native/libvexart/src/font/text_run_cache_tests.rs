// Tests for the text-run cache: equivalence with the original per-item loop,
// key completeness, atlas-change invalidation and the byte-budget bound.
// All state is local (own FontSystem / atlas / cache), so no TEST_LOCK needed.

use super::*;

struct Face {
    data: Arc<Vec<u8>>,
    index: u32,
    units_per_em: f32,
    ascender: f32,
}

struct Fixture {
    fonts: FontSystem,
    atlas: MsdfAtlasManager,
    face: Face,
}

impl Fixture {
    fn new() -> Self {
        let mut fonts = FontSystem::new();
        let rf = fonts.query_face(&["sans-serif"], 400, false).expect("sans-serif");
        let parsed = rf.parse().expect("parse");
        let (units_per_em, ascender) = (parsed.units_per_em() as f32, parsed.ascender() as f32);
        drop(parsed);
        Self {
            fonts,
            atlas: MsdfAtlasManager::new(),
            face: Face { data: rf.data.clone(), index: rf.face_index, units_per_em, ascender },
        }
    }
}

impl Face {
    fn params<'a>(&'a self, text: &'a str) -> RunParams<'a> {
        RunParams {
            text,
            face_data: &self.data,
            face_index: self.index,
            units_per_em: self.units_per_em,
            ascender: self.ascender,
            font_size: 14.0,
            line_height: 18.0,
            max_width: 0.0,
            weight: 400,
            italic: false,
        }
    }
}

const COLOR: [f32; 4] = [1.0, 0.5, 0.25, 0.75];
const TW: f32 = 1920.0;
const TH: f32 = 1080.0;

/// The pre-cache per-item loop from `vexart_font_render_batch`, kept verbatim as
/// the behavioural reference.
fn reference_instances(
    fonts: &mut FontSystem,
    atlas: &mut MsdfAtlasManager,
    p: &RunParams<'_>,
    x: f32,
    y: f32,
    color: [f32; 4],
) -> Vec<MsdfGlyphInstance> {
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
    let mut instances = Vec::new();
    for (line_idx, line) in layout.lines.iter().enumerate() {
        let baseline_y = (y + line_idx as f32 * p.line_height + p.ascender * scale).round();
        let mut pen_x = x;
        for ch in line.text.chars() {
            let entry = atlas.get_or_generate(p.face_data, p.face_index, ch);
            let entry = if entry.is_some() {
                entry
            } else if let Some(fb) = fonts.find_face_for_codepoint(ch, p.weight, p.italic) {
                atlas.get_or_generate(&fb.data, fb.face_index, ch)
            } else {
                None
            };
            let Some(entry) = entry else {
                pen_x += p.font_size * 0.5;
                continue;
            };
            let advance = entry.advance * scale;
            if entry.bbox_w > 0.0 && entry.bbox_h > 0.0 {
                let glyph_w = entry.quad_w(scale);
                let glyph_h = entry.quad_h(scale);
                let glyph_x = pen_x + entry.quad_offset_x(scale);
                let glyph_y = baseline_y + entry.quad_offset_y(scale);
                instances.push(MsdfGlyphInstance {
                    x: (glyph_x / TW) * 2.0 - 1.0,
                    y: 1.0 - (glyph_y / TH) * 2.0,
                    w: (glyph_w / TW) * 2.0,
                    h: -((glyph_h / TH) * 2.0),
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
    instances
}

fn emit(run: &TextRun, x: f32, y: f32, color: [f32; 4]) -> Vec<MsdfGlyphInstance> {
    let mut out = Vec::new();
    run.emit(x, y, TW, TH, color, &mut out);
    out
}

fn bytes_of(v: &[MsdfGlyphInstance]) -> &[u8] {
    bytemuck::cast_slice(v)
}

fn cached_run<'a>(
    fx: &mut Fixture,
    cache: &'a mut TextRunCache,
    text: &str,
    max_width: f32,
) -> (&'a TextRun, bool) {
    cache.bind_atlas(fx.atlas.id());
    let mut p = fx.face.params(text);
    p.max_width = max_width;
    let hit = cache.get(&p).is_some();
    if !hit {
        let run = build_run(&mut fx.fonts, &mut fx.atlas, &p);
        cache.insert(&p, run);
    }
    (cache.get(&p).expect("run cached"), hit)
}

#[test]
fn cached_and_uncached_instances_match_reference_bitwise() {
    let mut fx = Fixture::new();
    let long = "lorem ipsum dolor sit amet ".repeat(200);
    let cases: Vec<(String, f32)> = vec![
        ("Hello, world 0123".into(), 0.0),
        ("The quick brown fox jumps over the lazy dog".into(), 90.0),
        ("line one\nline two\n\nline four".into(), 0.0),
        ("Hello \u{4e16}\u{754c} \u{1F600} world \u{65e5}".into(), 0.0),
        ("mixed \u{4e16}\u{754c} \u{1F600} wrap me please".into(), 60.0),
        (String::new(), 0.0),
        ("   ".into(), 50.0),
        ("Supercalifragilisticexpialidocious".into(), 40.0),
        (long, 0.0),
        ("a very long line that wraps many times ".repeat(30), 120.0),
    ];
    let mut cache = TextRunCache::new();
    for (text, max_width) in &cases {
        let mut p = fx.face.params(text);
        p.max_width = *max_width;
        // Reference first so the atlas is identical for both paths.
        let want = reference_instances(&mut fx.fonts, &mut fx.atlas, &p, 12.3, 45.6, COLOR);

        let run = build_run(&mut fx.fonts, &mut fx.atlas, &p);
        assert_eq!(bytes_of(&emit(&run, 12.3, 45.6, COLOR)), bytes_of(&want), "uncached: {text:?}");

        cache.bind_atlas(fx.atlas.id());
        cache.insert(&p, build_run(&mut fx.fonts, &mut fx.atlas, &p));
        let hit = cache.get(&p).expect("hit");
        assert_eq!(bytes_of(&emit(hit, 12.3, 45.6, COLOR)), bytes_of(&want), "cached: {text:?}");
    }
}

#[test]
fn hit_after_changing_only_position_and_colour_and_output_follows() {
    let mut fx = Fixture::new();
    let mut cache = TextRunCache::new();
    let text = "Move me and recolour me\nsecond line";
    let (_, hit) = cached_run(&mut fx, &mut cache, text, 0.0);
    assert!(!hit);
    for (x, y, color) in [
        (0.0f32, 0.0f32, [0.0, 0.0, 0.0, 1.0]),
        (101.37, 7.49, [0.1, 0.2, 0.3, 0.4]),
        (500.0, 900.55, [1.0, 1.0, 1.0, 0.0]),
    ] {
        let p = fx.face.params(text);
        let want = reference_instances(&mut fx.fonts, &mut fx.atlas, &p, x, y, color);
        let (run, hit) = cached_run(&mut fx, &mut cache, text, 0.0);
        assert!(hit, "position/colour changes must not miss");
        assert_eq!(bytes_of(&emit(run, x, y, color)), bytes_of(&want));
    }
    assert_eq!(cache.len(), 1);
}

#[test]
fn miss_after_changing_each_key_field() {
    let mut fx = Fixture::new();
    let mono = fx.fonts.query_face(&["monospace"], 400, false).expect("monospace");
    let mut cache = TextRunCache::new();
    cache.bind_atlas(fx.atlas.id());
    let base = fx.face.params("some text to wrap around");
    cache.insert(&base, build_run(&mut fx.fonts, &mut fx.atlas, &base));
    assert!(cache.get(&base).is_some());

    let variants: Vec<(&str, RunParams<'_>)> = vec![
        ("text", RunParams { text: "some text to wrap aroun", ..base }),
        ("font_size", RunParams { font_size: 15.0, ..base }),
        ("line_height", RunParams { line_height: 19.0, ..base }),
        ("max_width", RunParams { max_width: 80.0, ..base }),
        ("weight", RunParams { weight: 700, ..base }),
        ("italic", RunParams { italic: true, ..base }),
        ("face_index", RunParams { face_index: base.face_index + 1, ..base }),
        ("face", RunParams { face_data: &mono.data, face_index: mono.face_index, ..base }),
    ];
    for (name, v) in &variants {
        assert!(cache.get(v).is_none(), "changing {name} must miss");
    }
    // Same key built from scratch still hits.
    let again = fx.face.params("some text to wrap around");
    assert!(cache.get(&again).is_some());
}

#[test]
fn atlas_replacement_invalidates_entries() {
    let mut fx = Fixture::new();
    let mut cache = TextRunCache::new();
    let text = "ab";
    let (_, hit) = cached_run(&mut fx, &mut cache, text, 0.0);
    assert!(!hit);
    let (_, hit) = cached_run(&mut fx, &mut cache, text, 0.0);
    assert!(hit);

    // Replace the atlas (as vexart_context_destroy does) and populate it in a
    // different glyph order, so the same codepoints land in different slots.
    fx.atlas = MsdfAtlasManager::new();
    for ch in ['z', 'b', 'a'] {
        fx.atlas.get_or_generate(&fx.face.data, fx.face.index, ch);
    }
    let p = fx.face.params(text);
    let want = reference_instances(&mut fx.fonts, &mut fx.atlas, &p, 3.0, 4.0, COLOR);

    cache.bind_atlas(fx.atlas.id());
    assert_eq!(cache.len(), 0, "stale entries must be dropped on atlas change");
    assert!(cache.get(&p).is_none());
    let (run, hit) = cached_run(&mut fx, &mut cache, text, 0.0);
    assert!(!hit);
    assert_eq!(bytes_of(&emit(run, 3.0, 4.0, COLOR)), bytes_of(&want));
}

#[test]
fn atlas_ids_are_unique_and_append_only_growth_keeps_entries_valid() {
    let a = MsdfAtlasManager::new();
    let b = MsdfAtlasManager::new();
    assert_ne!(a.id(), b.id());
    assert_ne!(a.id(), 0);

    // Generating more glyphs in the same atlas never changes earlier slots, so
    // a cached run stays bit-identical to a fresh layout.
    let mut fx = Fixture::new();
    let mut cache = TextRunCache::new();
    let (_, _) = cached_run(&mut fx, &mut cache, "first", 0.0);
    let p = fx.face.params("unrelated \u{4e16}\u{754c} glyphs xyzqw");
    let _ = reference_instances(&mut fx.fonts, &mut fx.atlas, &p, 0.0, 0.0, COLOR);
    let p = fx.face.params("first");
    let want = reference_instances(&mut fx.fonts, &mut fx.atlas, &p, 9.0, 9.0, COLOR);
    let (run, hit) = cached_run(&mut fx, &mut cache, "first", 0.0);
    assert!(hit);
    assert_eq!(bytes_of(&emit(run, 9.0, 9.0, COLOR)), bytes_of(&want));
}

#[test]
fn eviction_keeps_bytes_within_budget_and_drops_oldest_first() {
    let mut fx = Fixture::new();
    let budget = 64 * 1024;
    let mut cache = TextRunCache::with_budget(budget);
    cache.bind_atlas(fx.atlas.id());

    // "Streaming" text: a new revision every frame, 40 chars each.
    for i in 0..2000 {
        let text = format!("streaming revision {i:06} of changing text");
        let p = fx.face.params(&text);
        cache.insert(&p, build_run(&mut fx.fonts, &mut fx.atlas, &p));
        assert!(cache.bytes() <= budget, "bound exceeded at {i}: {}", cache.bytes());
    }
    assert!(cache.len() > 10 && cache.len() < 2000);

    let newest = format!("streaming revision {:06} of changing text", 1999);
    let oldest = format!("streaming revision {:06} of changing text", 0);
    assert!(cache.get(&fx.face.params(&newest)).is_some());
    assert!(cache.get(&fx.face.params(&oldest)).is_none());
}

#[test]
fn eviction_is_lru_a_touched_entry_survives() {
    let mut fx = Fixture::new();
    let budget = 64 * 1024;
    let mut cache = TextRunCache::with_budget(budget);
    cache.bind_atlas(fx.atlas.id());
    let hot = "hot entry that is read every round";
    let hot_p = fx.face.params(hot);
    cache.insert(&hot_p, build_run(&mut fx.fonts, &mut fx.atlas, &hot_p));
    for i in 0..1500 {
        assert!(cache.get(&fx.face.params(hot)).is_some(), "hot entry lost at {i}");
        let text = format!("cold filler entry number {i:06} padding");
        let p = fx.face.params(&text);
        cache.insert(&p, build_run(&mut fx.fonts, &mut fx.atlas, &p));
    }
}

#[test]
fn oversized_run_is_not_cached_and_does_not_flush_others() {
    let mut fx = Fixture::new();
    let mut cache = TextRunCache::with_budget(64 * 1024);
    cache.bind_atlas(fx.atlas.id());
    let small = fx.face.params("small");
    cache.insert(&small, build_run(&mut fx.fonts, &mut fx.atlas, &small));
    let huge_text = "x".repeat(20_000);
    let huge = fx.face.params(&huge_text);
    cache.insert(&huge, build_run(&mut fx.fonts, &mut fx.atlas, &huge));
    assert!(cache.get(&huge).is_none());
    assert!(cache.get(&fx.face.params("small")).is_some());
    assert!(cache.bytes() <= 64 * 1024);
}
