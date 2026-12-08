// native/vexart-core/src/font/mod.rs
// Font system — system font discovery, MSDF atlas generation, glyph fallback,
// text layout (line wrapping), and disk cache.
// Per PRD Phase 2b / DEC-008: browser-like font resolution from system fonts.

pub(crate) mod layout;
pub(crate) mod msdf_atlas;
pub(crate) mod system;
pub(crate) mod text_run_cache;
