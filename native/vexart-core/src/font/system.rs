// native/vexart-core/src/font/system.rs
// System font discovery — browser-like CSS font family resolution.
//
// Uses fontdb to scan system fonts and resolve family queries to actual
// TTF/OTF face data. Supports fallback chains: if a codepoint is not in
// the primary font, we walk system fonts to find one that has it.

use fontdb::{Database, Family, Query, Style, Weight, ID as FaceId};
use std::collections::HashMap;
use std::sync::Arc;
use ttf_parser::Face;

// Keep the fallback list small and predictable. These are common family names,
// and each candidate is checked against the loaded database before use.
const SANS_SERIF_FALLBACKS: &[&str] = &["Arial", "DejaVu Sans", "Liberation Sans", "Noto Sans"];
const SERIF_FALLBACKS: &[&str] = &[
    "Times New Roman",
    "DejaVu Serif",
    "Liberation Serif",
    "Noto Serif",
];
const MONOSPACE_FALLBACKS: &[&str] = &[
    "Courier New",
    "DejaVu Sans Mono",
    "Liberation Mono",
    "Noto Sans Mono",
];

/// A resolved font face with its raw data kept alive.
pub(crate) struct ResolvedFace {
    /// fontdb face ID for lookups.
    pub(crate) face_id: FaceId,
    /// Raw font bytes (Arc so we can cheaply clone for ttf-parser).
    pub(crate) data: Arc<Vec<u8>>,
    /// Face index within the font collection.
    pub(crate) face_index: u32,
    /// Family name, asserted on by the fallback-mapping tests.
    #[cfg(test)]
    pub(crate) family: String,
}

impl ResolvedFace {
    /// Parse a ttf-parser Face from the stored data.
    /// Returns None if parsing fails (shouldn't happen for a valid fontdb entry).
    pub(crate) fn parse(&self) -> Option<Face<'_>> {
        Face::parse(&self.data, self.face_index).ok()
    }
}

/// Central font system — owns fontdb, resolves queries, provides glyph fallback.
pub(crate) struct FontSystem {
    db: Database,
    /// Cache: fontdb FaceId → loaded font data (so we don't re-read from disk).
    face_cache: HashMap<FaceId, Arc<Vec<u8>>>,
    /// Fallback resolution cache: (codepoint, weight, italic) → face that has
    /// the glyph, or `None` when no installed face does (negative entry).
    /// The face set is fixed after `new()`; any future API that adds or removes
    /// faces must call `fallback_cache.clear()`.
    fallback_cache: HashMap<(char, u16, bool), Option<FaceId>>,
    /// Memoised text layout + glyph resolution, owned by the same lock as the
    /// rest of the font state. Must be cleared together with `fallback_cache`
    /// if the face set ever changes. See `font::text_run_cache`.
    pub(crate) text_runs: crate::font::text_run_cache::TextRunCache,
    /// Memo of `query_face`: hash of the request -> the entries with that hash (collisions are
    /// resolved by comparing the families). Same invalidation rule as `fallback_cache`.
    query_cache: HashMap<u64, Vec<QueryEntry>>,
    /// Line records of `layout_measure`, kept between calls so a measure allocates nothing
    /// once it has grown to the longest paragraph seen.
    pub(crate) line_scratch: Vec<crate::font::layout::LineRecord>,
}

struct QueryEntry {
    /// The families joined by NUL.
    families: String,
    weight: u16,
    italic: bool,
    face: Option<FaceId>,
}

impl QueryEntry {
    fn matches(&self, families: &[&str], weight: u16, italic: bool) -> bool {
        self.weight == weight
            && self.italic == italic
            && self.families.split('\0').eq(families.iter().copied())
    }
}

fn query_hash(families: &[&str], weight: u16, italic: bool) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for f in families {
        f.hash(&mut h);
    }
    (weight, italic).hash(&mut h);
    h.finish()
}

impl FontSystem {
    /// Create a new FontSystem and scan system fonts.
    /// This is the equivalent of a browser scanning installed fonts at startup.
    pub(crate) fn new() -> Self {
        let mut db = Database::new();
        db.load_system_fonts();
        repair_generic_families(&mut db);
        Self {
            db,
            face_cache: HashMap::new(),
            fallback_cache: HashMap::new(),
            text_runs: crate::font::text_run_cache::TextRunCache::new(),
            query_cache: HashMap::new(),
            line_scratch: Vec::new(),
        }
    }

    /// How many font faces are available on this system.
    pub(crate) fn face_count(&self) -> usize {
        self.db.len()
    }

    /// Query for a font face by CSS-like family + weight + style.
    /// Returns a ResolvedFace that can be used to extract glyph outlines.
    ///
    /// `families` is a prioritized list, like CSS font-family:
    ///   &["JetBrains Mono", "monospace"]
    ///   &["SF Pro", "sans-serif"]
    pub(crate) fn query_face(
        &mut self,
        families: &[&str],
        weight: u16,
        italic: bool,
    ) -> Option<ResolvedFace> {
        // The face set is fixed after `new()`, so a (families, weight, italic) request always
        // resolves to the same face: remember the outcome (including "none"). The lookup
        // allocates nothing; fontdb's own query allocates candidate lists on every call.
        let hash = query_hash(families, weight, italic);
        if let Some(bucket) = self.query_cache.get(&hash) {
            if let Some(hit) = bucket.iter().find(|e| e.matches(families, weight, italic)) {
                let outcome = hit.face;
                return outcome.and_then(|id| self.load_face(id));
            }
        }
        let face_id = self.query_uncached(families, weight, italic);
        self.query_cache.entry(hash).or_default().push(QueryEntry {
            families: families.join("\0"),
            weight,
            italic,
            face: face_id,
        });
        face_id.and_then(|id| self.load_face(id))
    }

    fn query_uncached(&self, families: &[&str], weight: u16, italic: bool) -> Option<FaceId> {
        let fontdb_families: Vec<Family<'_>> = families
            .iter()
            .map(|f| match f.to_lowercase().as_str() {
                "serif" => Family::Serif,
                "sans-serif" => Family::SansSerif,
                "monospace" => Family::Monospace,
                "cursive" => Family::Cursive,
                "fantasy" => Family::Fantasy,
                _ => Family::Name(f),
            })
            .collect();

        let query = Query {
            families: &fontdb_families,
            weight: Weight(weight),
            stretch: fontdb::Stretch::Normal,
            style: if italic { Style::Italic } else { Style::Normal },
        };
        self.db.query(&query)
    }

    /// Find a font on the system that contains the given codepoint.
    /// This is the fallback path — when the primary font doesn't have a glyph.
    pub(crate) fn find_face_for_codepoint(
        &mut self,
        codepoint: char,
        weight: u16,
        italic: bool,
    ) -> Option<ResolvedFace> {
        let key = (codepoint, weight, italic);
        if let Some(cached) = self.fallback_cache.get(&key).copied() {
            return cached.and_then(|id| self.load_face(id));
        }
        let found = self.scan_for_codepoint(codepoint, weight, italic);
        self.fallback_cache.insert(key, found.as_ref().map(|r| r.face_id));
        found
    }

    /// The cached outcome (`Some(None)` = negative entry) of a fallback lookup
    /// for exactly this (codepoint, weight, italic), or `None` if that request
    /// was never made. Lets tests observe which style a caller asked for
    /// without depending on the installed fonts.
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn fallback_entry(
        &self,
        codepoint: char,
        weight: u16,
        italic: bool,
    ) -> Option<Option<FaceId>> {
        self.fallback_cache.get(&(codepoint, weight, italic)).copied()
    }

    fn scan_for_codepoint(
        &mut self,
        codepoint: char,
        weight: u16,
        italic: bool,
    ) -> Option<ResolvedFace> {
        // Collect candidate face IDs first to avoid borrow conflict
        // (faces() borrows &self, load_face() borrows &mut self).
        let candidates: Vec<FaceId> = self
            .db
            .faces()
            .filter(|fi| {
                let w_diff = (fi.weight.0 as i32 - weight as i32).unsigned_abs();
                if w_diff > 200 {
                    return false;
                }
                if italic && fi.style != Style::Italic {
                    return false;
                }
                true
            })
            .map(|fi| fi.id)
            .collect();

        for face_id in candidates {
            if let Some(resolved) = self.load_face(face_id) {
                if let Some(face) = resolved.parse() {
                    if face.glyph_index(codepoint).is_some() {
                        return Some(resolved);
                    }
                }
            }
        }
        None
    }

    /// Load font face data from fontdb, caching for reuse.
    fn load_face(&mut self, face_id: FaceId) -> Option<ResolvedFace> {
        let face_info = self.db.face(face_id)?;
        #[cfg(test)]
        let family = face_info
            .families
            .first()
            .map(|(name, _)| name.clone())
            .unwrap_or_default();
        let face_index = face_info.index;

        // Check cache first.
        if let Some(data) = self.face_cache.get(&face_id) {
            return Some(ResolvedFace {
                face_id,
                data: Arc::clone(data),
                face_index,
                #[cfg(test)]
                family,
            });
        }

        // Load from fontdb (may memory-map the file).
        let data = self
            .db
            .with_face_data(face_id, |bytes, _index| Arc::new(bytes.to_vec()))?;

        self.face_cache.insert(face_id, Arc::clone(&data));

        Some(ResolvedFace {
            face_id,
            data,
            face_index,
            #[cfg(test)]
            family,
        })
    }
}

fn query_family(db: &Database, family: Family<'_>) -> bool {
    let families = [family];
    db.query(&Query {
        families: &families,
        weight: Weight(400),
        stretch: fontdb::Stretch::Normal,
        style: Style::Normal,
    })
    .is_some()
}

fn first_installed_family(db: &Database, candidates: &[&str]) -> Option<String> {
    candidates
        .iter()
        .copied()
        .find(|family| query_family(db, Family::Name(family)))
        .map(str::to_owned)
}

fn repair_generic_families(db: &mut Database) {
    if !query_family(db, Family::SansSerif) {
        if let Some(family) = first_installed_family(db, SANS_SERIF_FALLBACKS) {
            db.set_sans_serif_family(family);
        }
    }
    if !query_family(db, Family::Serif) {
        if let Some(family) = first_installed_family(db, SERIF_FALLBACKS) {
            db.set_serif_family(family);
        }
    }
    if !query_family(db, Family::Monospace) {
        if let Some(family) = first_installed_family(db, MONOSPACE_FALLBACKS) {
            db.set_monospace_family(family);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_font_system_discovers_system_fonts() {
        let system = FontSystem::new();
        // Every modern OS has at least a few fonts installed.
        assert!(
            system.face_count() > 0,
            "FontSystem should find system fonts (found 0)"
        );
    }

    #[test]
    fn test_query_sans_serif_returns_face() {
        let mut system = FontSystem::new();
        let face = system.query_face(&["sans-serif"], 400, false);
        assert!(
            face.is_some(),
            "sans-serif query should match a system font"
        );
        let face = face.unwrap();
        assert!(
            !face.family.is_empty(),
            "resolved face should have a family name"
        );
    }

    #[test]
    fn test_query_monospace_returns_face() {
        let mut system = FontSystem::new();
        let face = system.query_face(&["monospace"], 400, false);
        assert!(face.is_some(), "monospace query should match a system font");
    }

    #[test]
    fn test_resolved_face_can_parse() {
        let mut system = FontSystem::new();
        let face = system.query_face(&["sans-serif"], 400, false).unwrap();
        let parsed = face.parse();
        assert!(
            parsed.is_some(),
            "resolved face data should parse as a valid TTF"
        );
    }

    #[test]
    fn test_parsed_face_has_basic_ascii() {
        let mut system = FontSystem::new();
        let resolved = system.query_face(&["sans-serif"], 400, false).unwrap();
        let face = resolved.parse().unwrap();
        // Every real font must have 'A'
        assert!(
            face.glyph_index('A').is_some(),
            "sans-serif font must contain glyph for 'A'"
        );
    }

    #[test]
    fn test_fallback_finds_codepoint() {
        let mut system = FontSystem::new();
        // 'A' should be in virtually every font.
        let face = system.find_face_for_codepoint('A', 400, false);
        assert!(face.is_some(), "fallback should find a font with 'A'");
    }

    #[test]
    fn test_fallback_lookup_is_cached_including_misses() {
        let mut system = FontSystem::new();
        // Whether or not any installed face maps this (macOS LastResort may),
        // the outcome must be cached and stable, hit or miss.
        let rare = '\u{10FFFF}';
        let miss1 = system.find_face_for_codepoint(rare, 400, false).map(|f| f.face_id);
        assert_eq!(system.fallback_cache.get(&(rare, 400, false)), Some(&miss1));
        let miss2 = system.find_face_for_codepoint(rare, 400, false).map(|f| f.face_id);
        assert_eq!(miss1, miss2);

        let first = system.find_face_for_codepoint('A', 400, false).map(|f| f.face_id);
        let second = system.find_face_for_codepoint('A', 400, false).map(|f| f.face_id);
        assert_eq!(first, second);
        assert_eq!(system.fallback_cache.get(&('A', 400, false)), Some(&first));
    }

    #[test]
    fn test_missing_generic_mapping_uses_installed_fallback() {
        let mut system = FontSystem::new();
        system
            .db
            .set_sans_serif_family("__vexart_missing_sans_serif__");

        repair_generic_families(&mut system.db);

        let mapped = system.db.family_name(&Family::SansSerif).to_string();
        assert_ne!(mapped, "__vexart_missing_sans_serif__");
        let face = system.query_face(&["sans-serif"], 400, false);
        assert!(face.is_some(), "missing generic mapping should be repaired");
        assert_eq!(face.unwrap().family, mapped);
    }

    #[test]
    fn test_existing_generic_mapping_is_preserved() {
        let mut system = FontSystem::new();
        let configured = system
            .db
            .faces()
            .find_map(|face| face.families.first().map(|(family, _)| family.clone()))
            .expect("system font database should contain a family");
        system.db.set_sans_serif_family(configured.clone());

        repair_generic_families(&mut system.db);

        assert_eq!(system.db.family_name(&Family::SansSerif), configured);
        assert!(
            system.query_face(&["sans-serif"], 400, false).is_some(),
            "configured generic family should remain queryable"
        );
    }
}
