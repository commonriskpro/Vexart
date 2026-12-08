// native/vexart-core/src/font/msdf_atlas.rs
// Dynamic MSDF atlas — on-demand glyph generation with rect-packing.
//
// One atlas page is 1024×1024 RGBA8. Glyphs are generated at a fixed SDF
// size (e.g. 32×32 or 48×48 texels) and rect-packed into the page.
// When a page fills up, a new page is allocated.
//
// The shader reconstructs sharp edges at ANY display size via
// median3(RGB) + smoothstep + fwidth().

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use fdsm::bezier::scanline::FillRule;
use fdsm::correct_error::{correct_error_msdf, ErrorCorrectionConfig};
use fdsm::generate::generate_msdf;
use fdsm::render::correct_sign_msdf;
use fdsm::shape::{ColoredContour, Contour, Shape};
use fdsm_ttf_parser::load_shape_from_face;
use image::Rgb;
use ttf_parser::Face;

// ResolvedFace used only in tests via crate::font::system::FontSystem.

/// Size of each glyph cell in the MSDF atlas (texels).
/// 32×32 is a good balance: enough precision for clean edges at 72px+,
/// small enough to fit ~900 glyphs per 1024×1024 page.
const GLYPH_SIZE: u32 = 32;

/// Padding around each glyph cell (texels) to prevent bleed.
const GLYPH_PAD: u32 = 2;

/// Total cell size including padding.
const CELL_SIZE: u32 = GLYPH_SIZE + GLYPH_PAD * 2;

/// Atlas page dimension (texels). 1024×1024 × 4 bytes = 4MB per page.
const PAGE_SIZE: u32 = 1024;

/// Max columns per page row.
const COLS: u32 = PAGE_SIZE / CELL_SIZE;

/// Max rows per page.
const ROWS: u32 = PAGE_SIZE / CELL_SIZE;

/// Max glyphs per page.
const GLYPHS_PER_PAGE: u32 = COLS * ROWS;

/// SDF range in texels — how many texels represent the distance field extent.
/// Higher = more anti-aliasing range, but less sharp. 4.0 is standard.
const SDF_RANGE: f64 = 4.0;

/// Metrics for a single glyph in the atlas.
#[derive(Debug, Clone, Copy)]
pub(crate) struct MsdfGlyphEntry {
    /// Atlas page index.
    pub(crate) page: u32,
    /// Column in the page grid.
    pub(crate) col: u32,
    /// Row in the page grid.
    pub(crate) row: u32,
    /// Horizontal advance in font units.
    pub(crate) advance: f32,
    /// Horizontal bearing (offset from pen to glyph left edge) in font units.
    pub(crate) bearing_x: f32,
    /// Vertical bearing (offset from baseline to glyph top) in font units.
    pub(crate) bearing_y: f32,
    /// Glyph bounding box width in font units.
    pub(crate) bbox_w: f32,
    /// Glyph bounding box height in font units.
    pub(crate) bbox_h: f32,
    /// Actual texel width the glyph content + SDF padding occupies in the cell.
    /// With uniform scale, one axis = GLYPH_SIZE, the other ≤ GLYPH_SIZE.
    pub(crate) texel_w: f32,
    /// Actual texel height the glyph content + SDF padding occupies in the cell.
    pub(crate) texel_h: f32,
}

impl MsdfGlyphEntry {
    /// UV top-left X in normalized atlas coordinates.
    pub(crate) fn uv_x(&self) -> f32 {
        (self.col * CELL_SIZE + GLYPH_PAD) as f32 / PAGE_SIZE as f32
    }

    /// UV top-left Y in normalized atlas coordinates.
    pub(crate) fn uv_y(&self) -> f32 {
        (self.row * CELL_SIZE + GLYPH_PAD) as f32 / PAGE_SIZE as f32
    }

    /// UV width — actual content region, not full cell.
    pub(crate) fn uv_w(&self) -> f32 {
        self.texel_w / PAGE_SIZE as f32
    }

    /// UV height — actual content region, not full cell.
    pub(crate) fn uv_h(&self) -> f32 {
        self.texel_h / PAGE_SIZE as f32
    }

    /// Quad width in display pixels at a given display scale.
    /// The texel region maps to (texel_w / atlas_scale) font units, then × display_scale.
    /// Simplified: texel_w / atlas_scale * display_scale = bbox_w * display_scale + bleed.
    /// But easier: texel_w * display_scale / atlas_scale, where atlas_scale = (GLYPH_SIZE-2*pad)/max(bbox_w,bbox_h).
    /// Actually simplest: the texel region covers bbox + 2*pad/scale in font units.
    /// That's bbox + 2 * SDF_RANGE / atlas_scale font units.
    /// At display: (bbox + 2 * SDF_RANGE / atlas_scale) * display_scale
    pub(crate) fn quad_w(&self, display_scale: f32) -> f32 {
        if self.bbox_w <= 0.0 || self.texel_w <= 0.0 {
            return 0.0;
        }
        // texel_w texels at atlas_scale texels/font_unit → texel_w / atlas_scale font units
        // atlas_scale = min(scale_x, scale_y) = (GLYPH_SIZE - 2*SDF_RANGE) / max(bbox_w, bbox_h)
        // But we stored texel_w directly, so: texel_w / atlas_scale = texel_w * max(bbox_w,bbox_h) / (GLYPH_SIZE - 2*SDF_RANGE)
        let content_texels = GLYPH_SIZE as f32 - 2.0 * SDF_RANGE as f32;
        let dominant = self.bbox_w.max(self.bbox_h);
        self.texel_w * dominant / content_texels * display_scale
    }

    /// Quad height in display pixels at a given display scale.
    pub(crate) fn quad_h(&self, display_scale: f32) -> f32 {
        if self.bbox_h <= 0.0 || self.texel_h <= 0.0 {
            return 0.0;
        }
        let content_texels = GLYPH_SIZE as f32 - 2.0 * SDF_RANGE as f32;
        let dominant = self.bbox_w.max(self.bbox_h);
        self.texel_h * dominant / content_texels * display_scale
    }

    /// Quad X offset from pen position (bearing_x adjusted for SDF padding).
    pub(crate) fn quad_offset_x(&self, display_scale: f32) -> f32 {
        let content_texels = GLYPH_SIZE as f32 - 2.0 * SDF_RANGE as f32;
        let dominant = self.bbox_w.max(self.bbox_h);
        let sdf_pad_fu = SDF_RANGE as f32 * dominant / content_texels;
        (self.bearing_x - sdf_pad_fu) * display_scale
    }

    /// Quad Y offset from baseline (bearing_y adjusted for SDF padding, flipped for screen Y-down).
    pub(crate) fn quad_offset_y(&self, display_scale: f32) -> f32 {
        let content_texels = GLYPH_SIZE as f32 - 2.0 * SDF_RANGE as f32;
        let dominant = self.bbox_w.max(self.bbox_h);
        let sdf_pad_fu = SDF_RANGE as f32 * dominant / content_texels;
        -(self.bearing_y + sdf_pad_fu) * display_scale
    }
}

/// Subregion of an atlas page modified by a glyph write, and where its texels wait.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GlyphSubregion {
    pub(crate) x: u32,
    pub(crate) y: u32,
    pub(crate) width: u32,
    pub(crate) height: u32,
    /// Byte offset of the subregion's tightly packed RGBA rows in `AtlasPage::staged`.
    pub(crate) offset: usize,
}

/// One atlas page — 1024×1024 RGBA8 on the GPU.
///
/// The CPU never holds the page itself. A page starts as all `(0, 0, 0, 255)` texels (what
/// `AtlasRegistry::load_atlas_blank` creates on the GPU) and a glyph write only stages that
/// glyph's texels until the next upload. Nothing reads a page back, so keeping a 4 MB copy
/// of every page would be pure resident memory.
pub(crate) struct AtlasPage {
    /// Number of glyphs placed so far.
    pub(crate) count: u32,
    /// Whether this page has been modified since last GPU upload (a new page is dirty:
    /// its first upload creates the GPU texture).
    pub(crate) dirty: bool,
    /// Glyph subregions waiting for upload via write_texture.
    pub(crate) dirty_subregions: Vec<GlyphSubregion>,
    /// Texels of the pending subregions, each one tightly packed (`width * 4` bytes a row).
    pub(crate) staged: Vec<u8>,
}

/// Capacity kept for staged texels once a page is uploaded: room for a typical frame's new
/// glyphs, not the high-water mark of the first batch that filled the cache.
const STAGED_RETAIN_BYTES: usize = 64 * 1024;

impl AtlasPage {
    fn new() -> Self {
        Self {
            count: 0,
            dirty: true,
            dirty_subregions: Vec::new(),
            staged: Vec::new(),
        }
    }

    /// The pending glyphs reached the GPU: forget them and give back oversized scratch.
    pub(crate) fn finish_upload(&mut self) {
        self.dirty = false;
        self.dirty_subregions.clear();
        self.staged.clear();
        self.staged.shrink_to(STAGED_RETAIN_BYTES);
    }

    fn is_full(&self) -> bool {
        self.count >= GLYPHS_PER_PAGE
    }

    /// Stage an MSDF glyph image for the page's given slot.
    fn write_glyph(&mut self, col: u32, row: u32, msdf: &image::RgbImage) {
        let base_x = col * CELL_SIZE + GLYPH_PAD;
        let base_y = row * CELL_SIZE + GLYPH_PAD;
        let w = GLYPH_SIZE.min(msdf.width());
        let h = GLYPH_SIZE.min(msdf.height());
        let offset = self.staged.len();
        self.staged.reserve((w * h * 4) as usize);
        for py in 0..h {
            for px in 0..w {
                let pixel = msdf.get_pixel(px, py);
                // MSDF uses RGB only; alpha stays opaque like the rest of the page.
                self.staged.extend_from_slice(&[pixel[0], pixel[1], pixel[2], 255]);
            }
        }
        self.dirty_subregions.push(GlyphSubregion {
            x: base_x,
            y: base_y,
            width: w,
            height: h,
            offset,
        });
        self.dirty = true;
    }
}

/// Key for glyph cache: (font face data pointer hash, codepoint).
/// Using a u64 hash of the font data Arc pointer + codepoint ensures
/// we distinguish glyphs from different fonts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct GlyphKey {
    /// Hash of the font face Arc pointer (cheap identity).
    font_hash: u64,
    /// Unicode codepoint.
    codepoint: u32,
}

/// Source of process-unique atlas ids (0 is never issued).
static NEXT_ATLAS_ID: AtomicU64 = AtomicU64::new(1);

/// Dynamic MSDF atlas manager.
/// Generates MSDF glyphs on-demand and packs them into atlas pages.
pub(crate) struct MsdfAtlasManager {
    /// Process-unique identity of this manager. Within one manager the atlas is
    /// append-only (entries never move or disappear), so anything that caches
    /// page/col/row coordinates stays valid until the id changes, i.e. until
    /// the manager is replaced.
    id: u64,
    /// Atlas pages (GPU textures uploaded incrementally).
    pub(crate) pages: Vec<AtlasPage>,
    /// Glyph lookup: (font_hash, codepoint) → MsdfGlyphEntry.
    glyphs: HashMap<GlyphKey, MsdfGlyphEntry>,
}

impl MsdfAtlasManager {
    pub(crate) fn new() -> Self {
        Self {
            id: NEXT_ATLAS_ID.fetch_add(1, Ordering::Relaxed),
            pages: vec![AtlasPage::new()],
            glyphs: HashMap::new(),
        }
    }

    /// Identity of this atlas instance (see the `id` field).
    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    /// Get or generate the MSDF glyph entry for a codepoint.
    /// Returns None if the font doesn't have this glyph (no outline).
    pub(crate) fn get_or_generate(
        &mut self,
        face_data: &Arc<Vec<u8>>,
        face_index: u32,
        codepoint: char,
    ) -> Option<MsdfGlyphEntry> {
        let font_hash = Arc::as_ptr(face_data) as u64;
        let key = GlyphKey {
            font_hash,
            codepoint: codepoint as u32,
        };

        // Check cache first.
        if let Some(entry) = self.glyphs.get(&key) {
            return Some(*entry);
        }

        // Parse face and generate MSDF.
        let face = Face::parse(face_data, face_index).ok()?;
        let glyph_id = face.glyph_index(codepoint)?;

        // Get glyph metrics.
        let advance = face.glyph_hor_advance(glyph_id).unwrap_or(0) as f32;
        let bbox = face.glyph_bounding_box(glyph_id);
        let (bearing_x, bearing_y, bbox_w, bbox_h) = if let Some(bb) = bbox {
            (
                bb.x_min as f32,
                bb.y_max as f32,
                (bb.x_max - bb.x_min) as f32,
                (bb.y_max - bb.y_min) as f32,
            )
        } else {
            (0.0, 0.0, 0.0, 0.0)
        };

        // Load glyph outline → fdsm shape.
        // Some glyphs (space, control chars) have no outlines — that's OK,
        // we still record metrics so advance/layout works correctly.
        let shape: Option<Shape<Contour>> = load_shape_from_face(&face, glyph_id);

        let has_contours = shape.as_ref().map_or(false, |s| {
            !s.contours.is_empty() && s.contours.iter().any(|c| !c.segments.is_empty())
        });

        // Allocate a slot in the current page.
        let page_idx = self.current_page_index();
        let page = &mut self.pages[page_idx];
        let slot = page.count;
        let col = slot % COLS;
        let row = slot / COLS;

        if has_contours {
            if let Some(shape) = shape {
                if let Some(img) =
                    generate_msdf_for_glyph(shape, bbox_w, bbox_h, bearing_x, bearing_y)
                {
                    page.write_glyph(col, row, &img);
                }
            }
        }
        // Even space/empty glyphs get a slot (renders transparent, but advance works).

        page.count += 1;

        // Compute texel dimensions: with uniform scale = min(scale_x, scale_y),
        // the glyph content + SDF padding occupies a specific texel region.
        let sdf_pad = SDF_RANGE as f32;
        let content_texels = GLYPH_SIZE as f32 - 2.0 * sdf_pad;
        let atlas_scale_x = if bbox_w > 0.0 {
            content_texels / bbox_w
        } else {
            1.0
        };
        let atlas_scale_y = if bbox_h > 0.0 {
            content_texels / bbox_h
        } else {
            1.0
        };
        let atlas_scale = atlas_scale_x.min(atlas_scale_y);
        // Texel region = bbox * atlas_scale + 2 * SDF_RANGE, capped at GLYPH_SIZE.
        let texel_w = (bbox_w * atlas_scale + 2.0 * sdf_pad).min(GLYPH_SIZE as f32);
        let texel_h = (bbox_h * atlas_scale + 2.0 * sdf_pad).min(GLYPH_SIZE as f32);

        let entry = MsdfGlyphEntry {
            page: page_idx as u32,
            col,
            row,
            advance,
            bearing_x,
            bearing_y,
            bbox_w,
            bbox_h,
            texel_w,
            texel_h,
        };

        self.glyphs.insert(key, entry);
        Some(entry)
    }

    /// Ensure there's a page with free slots, creating a new one if needed.
    fn current_page_index(&mut self) -> usize {
        let last = self.pages.len() - 1;
        if self.pages[last].is_full() {
            self.pages.push(AtlasPage::new());
            self.pages.len() - 1
        } else {
            last
        }
    }

    /// How many glyphs are cached.
    #[cfg(test)]
    pub(crate) fn glyph_count(&self) -> usize {
        self.glyphs.len()
    }

    /// Page dimensions (always PAGE_SIZE).
    pub(crate) fn page_size(&self) -> u32 {
        PAGE_SIZE
    }
}

/// Generate an MSDF image for a single glyph.
/// Returns a 32×32 RGB image, or None if generation fails.
fn generate_msdf_for_glyph(
    shape: Shape<Contour>,
    bbox_w: f32,
    bbox_h: f32,
    bearing_x: f32,
    bearing_y: f32,
) -> Option<image::RgbImage> {
    // Color the edges (required for multi-channel SDF).
    let colored = Shape::<ColoredContour>::edge_coloring_simple(shape, 3.0, 0);

    // Create the output image.
    let mut msdf = image::ImageBuffer::<Rgb<f32>, Vec<f32>>::new(GLYPH_SIZE, GLYPH_SIZE);

    // Compute the transform: map glyph bbox → GLYPH_SIZE×GLYPH_SIZE texels.
    // We need to transform the sampling coordinates so that when we sample
    // at pixel (px, py), we get the corresponding point in glyph space.
    //
    // The fdsm generate_msdf samples at (px + 0.5, py + 0.5) in pixel space.
    // We need to map that to glyph space where the outline lives.
    //
    // For the transform: we use a PreparedColoredShape which works in the
    // glyph's native coordinate space. We generate into a buffer where each
    // pixel maps to a region of glyph space.
    //
    // fdsm's generate_msdf calls sampler(point) where point is in pixel coords.
    // The shape's outline is in font unit coords (e.g. 0-1000 for a 1000 UPM font).
    // We need to scale the shape to fit in GLYPH_SIZE pixels.

    // Scale the outline to fit in the texel grid.
    // We add SDF_RANGE padding so the distance field extends beyond the glyph bounds.
    let pad = SDF_RANGE;
    let scale_x = if bbox_w > 0.0 {
        (GLYPH_SIZE as f64 - 2.0 * pad) / bbox_w as f64
    } else {
        1.0
    };
    let scale_y = if bbox_h > 0.0 {
        (GLYPH_SIZE as f64 - 2.0 * pad) / bbox_h as f64
    } else {
        1.0
    };
    // Uniform scale preserves the SDF distance field correctness.
    let scale = scale_x.min(scale_y);

    // Translate: glyph origin (bearing_x, bearing_y) maps to padded top-left.
    let translate_x = pad - bearing_x as f64 * scale;
    // TTF has Y-up, but our atlas is Y-down. Flip Y.
    let translate_y_flipped = pad + bearing_y as f64 * scale;

    // Transform the shape's contours into pixel space.
    // Clone and apply affine transform (scale + translate + Y-flip).
    use fdsm::transform::Transform;
    use nalgebra::{Affine2, Matrix3};
    let mut transformed = colored.clone();
    let affine = Affine2::from_matrix_unchecked(Matrix3::new(
        scale,
        0.0,
        translate_x,
        0.0,
        -scale,
        translate_y_flipped,
        0.0,
        0.0,
        1.0,
    ));
    transformed.transform(&affine);
    let prepared_transformed = transformed.prepare();

    // Generate MSDF.
    generate_msdf(&prepared_transformed, SDF_RANGE, &mut msdf);

    // Correct sign.
    correct_sign_msdf(&mut msdf, &prepared_transformed, FillRule::Nonzero);

    // Error correction (optional, improves quality at edges).
    correct_error_msdf(
        &mut msdf,
        &transformed,
        &prepared_transformed,
        SDF_RANGE,
        &ErrorCorrectionConfig::default(),
    );

    // Convert f32 RGB → u8 RGB.
    let mut result = image::RgbImage::new(GLYPH_SIZE, GLYPH_SIZE);
    for (x, y, pixel) in msdf.enumerate_pixels() {
        let r = (pixel[0].clamp(0.0, 1.0) * 255.0) as u8;
        let g = (pixel[1].clamp(0.0, 1.0) * 255.0) as u8;
        let b = (pixel[2].clamp(0.0, 1.0) * 255.0) as u8;
        result.put_pixel(x, y, Rgb([r, g, b]));
    }

    Some(result)
}

#[cfg(test)]
#[path = "msdf_atlas_tests.rs"]
mod tests;
