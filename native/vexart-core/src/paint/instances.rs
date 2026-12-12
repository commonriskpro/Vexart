// native/vexart-core/src/paint/instances.rs
// #[repr(C)] Pod + Zeroable instance structs for each WGPU render pipeline.
// Populated in Slice 5 with real field layouts matching shader expectations.

use bytemuck::{Pod, Zeroable};

/// Solid/SDF rectangle instance.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct RectInstance {
    pub(crate) rect: [f32; 4],         // x, y, w, h
    pub(crate) corner_radii: [f32; 4], // tl, tr, br, bl
    pub(crate) color: u32,             // RGBA8888
    pub(crate) border_color: u32,
    pub(crate) border_width: f32,
    pub(crate) scissor_id: u32,
}

/// Circle / ellipse instance.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct CircleInstance {
    pub(crate) rect: [f32; 4], // bounding box
    pub(crate) color: u32,
    pub(crate) border_color: u32,
    pub(crate) border_width: f32,
    pub(crate) _pad: u32,
}

/// Anti-aliased line instance.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct LineInstance {
    pub(crate) p0: [f32; 2],
    pub(crate) p1: [f32; 2],
    pub(crate) color: u32,
    pub(crate) width: f32,
    pub(crate) _pad: [u32; 2],
}

/// Quadratic bezier instance.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct BezierInstance {
    pub(crate) p0: [f32; 2],
    pub(crate) p1: [f32; 2],
    pub(crate) p2: [f32; 2],
    pub(crate) color: u32,
    pub(crate) width: f32,
}

/// Gradient (linear or radial, 2-stop) instance.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct GradientInstance {
    pub(crate) rect: [f32; 4],
    pub(crate) color_from: u32,
    pub(crate) color_to: u32,
    pub(crate) angle_or_radius: f32, // angle for linear (degrees), radius for radial
    pub(crate) kind: u32,            // 0 = linear, 1 = radial
}

/// Outer glow / halo instance.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct GlowInstance {
    pub(crate) rect: [f32; 4],
    pub(crate) color: u32,
    pub(crate) radius: f32,
    pub(crate) intensity: f32,
    pub(crate) _pad: u32,
}

/// Drop shadow or inset shadow instance.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct ShadowInstance {
    pub(crate) rect: [f32; 4],
    pub(crate) color: u32,
    pub(crate) offset_x: f32,
    pub(crate) offset_y: f32,
    pub(crate) blur: f32,
}

/// Backdrop blur source instance.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct BlurSourceInstance {
    pub(crate) rect: [f32; 4],
    pub(crate) radius: f32,
    pub(crate) _pad: [u32; 3],
}

/// Backdrop filter (brightness/contrast/saturate/etc.) instance.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct FilterInstance {
    pub(crate) rect: [f32; 4],
    pub(crate) kind: u32,  // filter kind enum
    pub(crate) value: f32, // filter parameter
    pub(crate) _pad: [u32; 2],
}

/// CSS blend mode instance.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct BlendInstance {
    pub(crate) rect: [f32; 4],
    pub(crate) mode: u32,
    pub(crate) _pad: [u32; 3],
}

/// Image render instance.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct ImageInstance {
    pub(crate) rect: [f32; 4],
    pub(crate) image_handle: u64, // GPU texture handle
    pub(crate) uv: [f32; 4],      // u0, v0, u1, v1
}

// ─── Bridge-layout structs for Slice 5a pipeline port ─────────────────────
// These mirror the field layout originally from the wgpu-canvas-bridge (deleted Phase 2b).
// They are used directly by the pipeline VertexBufferLayout in Slice 5a.
// Slice 9 may reconcile with the engine TS struct shape.

/// Mirrors bridge RectFillInstance (8 floats: x,y,w,h + r,g,b,a).
/// Mirrors bridge layout for Slice 5a port; Slice 9 may reconcile with engine TS struct shape.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct BridgeRectInstance {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) w: f32,
    pub(crate) h: f32,
    pub(crate) r: f32,
    pub(crate) g: f32,
    pub(crate) b: f32,
    pub(crate) a: f32,
}

/// Mirrors bridge CircleInstance (16 floats).
/// Mirrors bridge layout for Slice 5a port; Slice 9 may reconcile with engine TS struct shape.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct BridgeCircleInstance {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) w: f32,
    pub(crate) h: f32,
    pub(crate) fill_r: f32,
    pub(crate) fill_g: f32,
    pub(crate) fill_b: f32,
    pub(crate) fill_a: f32,
    pub(crate) stroke_r: f32,
    pub(crate) stroke_g: f32,
    pub(crate) stroke_b: f32,
    pub(crate) stroke_a: f32,
    pub(crate) stroke_norm: f32,
    pub(crate) has_fill: f32,
    pub(crate) has_stroke: f32,
    pub(crate) _pad0: f32,
}

/// Mirrors bridge PolygonInstance (20 floats).
/// Mirrors bridge layout for Slice 5a port; Slice 9 may reconcile with engine TS struct shape.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct BridgePolygonInstance {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) w: f32,
    pub(crate) h: f32,
    pub(crate) fill_r: f32,
    pub(crate) fill_g: f32,
    pub(crate) fill_b: f32,
    pub(crate) fill_a: f32,
    pub(crate) stroke_r: f32,
    pub(crate) stroke_g: f32,
    pub(crate) stroke_b: f32,
    pub(crate) stroke_a: f32,
    pub(crate) stroke_norm: f32,
    pub(crate) has_fill: f32,
    pub(crate) has_stroke: f32,
    pub(crate) sides: f32,
    pub(crate) rotation_deg: f32,
    pub(crate) _pad0: f32,
    pub(crate) _pad1: f32,
    pub(crate) _pad2: f32,
}

/// Mirrors bridge BezierInstance (20 floats).
/// Mirrors bridge layout for Slice 5a port; Slice 9 may reconcile with engine TS struct shape.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct BridgeBezierInstance {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) w: f32,
    pub(crate) h: f32,
    pub(crate) x0: f32,
    pub(crate) y0: f32,
    pub(crate) cx: f32,
    pub(crate) cy: f32,
    pub(crate) x1: f32,
    pub(crate) y1: f32,
    pub(crate) size_x: f32,
    pub(crate) size_y: f32,
    pub(crate) color_r: f32,
    pub(crate) color_g: f32,
    pub(crate) color_b: f32,
    pub(crate) color_a: f32,
    pub(crate) stroke_width: f32,
    pub(crate) aa_width: f32,
    pub(crate) _pad0: f32,
    pub(crate) _pad1: f32,
}

/// Mirrors bridge ShapeRectInstance (20 floats).
/// Mirrors bridge layout for Slice 5a port; Slice 9 may reconcile with engine TS struct shape.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct BridgeShapeRectInstance {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub fill_r: f32,
    pub fill_g: f32,
    pub fill_b: f32,
    pub fill_a: f32,
    pub stroke_r: f32,
    pub stroke_g: f32,
    pub stroke_b: f32,
    pub stroke_a: f32,
    pub radius: f32,
    pub stroke_width: f32,
    pub has_fill: f32,
    pub has_stroke: f32,
    pub size_x: f32,
    pub size_y: f32,
    pub _pad0: f32,
    pub _pad1: f32,
}

/// Mirrors bridge ShapeRectCornersInstance (24 floats).
/// Mirrors bridge layout for Slice 5a port; Slice 9 may reconcile with engine TS struct shape.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct BridgeShapeRectCornersInstance {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) w: f32,
    pub(crate) h: f32,
    pub(crate) fill_r: f32,
    pub(crate) fill_g: f32,
    pub(crate) fill_b: f32,
    pub(crate) fill_a: f32,
    pub(crate) stroke_r: f32,
    pub(crate) stroke_g: f32,
    pub(crate) stroke_b: f32,
    pub(crate) stroke_a: f32,
    pub(crate) radius_tl: f32,
    pub(crate) radius_tr: f32,
    pub(crate) radius_br: f32,
    pub(crate) radius_bl: f32,
    pub(crate) stroke_width: f32,
    pub(crate) has_fill: f32,
    pub(crate) has_stroke: f32,
    pub(crate) size_x: f32,
    pub(crate) size_y: f32,
    pub(crate) _pad0: f32,
    pub(crate) _pad1: f32,
    pub(crate) _pad2: f32,
}

/// Mirrors bridge GlowInstance (12 floats: x,y,w,h + color(rgba) + intensity + 3 pad).
/// Mirrors bridge layout for Slice 5a port; Slice 9 may reconcile with engine TS struct shape.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct BridgeGlowInstance {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) w: f32,
    pub(crate) h: f32,
    pub(crate) color_r: f32,
    pub(crate) color_g: f32,
    pub(crate) color_b: f32,
    pub(crate) color_a: f32,
    pub(crate) intensity: f32,
    pub(crate) _pad0: f32,
    pub(crate) _pad1: f32,
    pub(crate) _pad2: f32,
}

/// Mirrors bridge ShadowInstance (20 floats: rect + color + radii + params).
/// Used by the dedicated analytic box-shadow pipeline.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct BridgeShadowInstance {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub color_r: f32,
    pub color_g: f32,
    pub color_b: f32,
    pub color_a: f32,
    pub radius_tl: f32,
    pub radius_tr: f32,
    pub radius_br: f32,
    pub radius_bl: f32,
    pub box_w: f32,
    pub box_h: f32,
    pub offset_x: f32,
    pub offset_y: f32,
    pub blur: f32,
    pub _pad0: f32,
    pub _pad1: f32,
    pub _pad2: f32,
}

/// Mirrors bridge ImageInstance (8 floats: x,y,w,h + opacity + 3 pad).
/// Mirrors bridge layout for Slice 5a port; Slice 9 may reconcile with engine TS struct shape.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct BridgeImageInstance {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) w: f32,
    pub(crate) h: f32,
    pub(crate) opacity: f32,
    pub(crate) _pad0: f32,
    pub(crate) _pad1: f32,
    pub(crate) _pad2: f32,
}

/// Mirrors bridge ImageTransformInstance (12 floats: p0(4 floats) + p1(4 floats)
/// + opacity + signed object-fit crop/inset fractions + trailing pad).
///
/// Mirrors bridge layout for Slice 5a port; Slice 9 may reconcile with engine TS struct shape.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct BridgeImageTransformInstance {
    pub p0x: f32,
    pub p0y: f32,
    pub p1x: f32,
    pub p1y: f32,
    pub p2x: f32,
    pub p2y: f32,
    pub p3x: f32,
    pub p3y: f32,
    pub opacity: f32,
    /// Positive values crop centered source UVs (cover); negative values inset
    /// destination UVs (contain). Zero keeps the historical fill behavior.
    pub fit_x: f32,
    pub fit_y: f32,
    /// Corner radius in destination pixels. When 0, the quad has sharp edges.
    pub radius: f32,
}

/// Region copy instance for converting a rendered target's premultiplied
/// pixels into a straight-alpha image. The destination rect is NDC and the
/// source UV rect is normalized to the source target.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct ImageCopyInstance {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) w: f32,
    pub(crate) h: f32,
    pub(crate) source_u0: f32,
    pub(crate) source_v0: f32,
    pub(crate) source_u1: f32,
    pub(crate) source_v1: f32,
}

/// Mirrors bridge LinearGradientInstance (20 floats).
/// Mirrors bridge layout for Slice 5a port; Slice 9 may reconcile with engine TS struct shape.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct BridgeLinearGradientInstance {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) w: f32,
    pub(crate) h: f32,
    pub(crate) box_w: f32,
    pub(crate) box_h: f32,
    pub(crate) radius: f32,
    pub(crate) _pad0: f32,
    pub(crate) from_r: f32,
    pub(crate) from_g: f32,
    pub(crate) from_b: f32,
    pub(crate) from_a: f32,
    pub(crate) to_r: f32,
    pub(crate) to_g: f32,
    pub(crate) to_b: f32,
    pub(crate) to_a: f32,
    pub(crate) dir_x: f32,
    pub(crate) dir_y: f32,
    pub(crate) _pad1: f32,
    pub(crate) _pad2: f32,
}

/// Mirrors bridge RadialGradientInstance (20 floats).
/// Mirrors bridge layout for Slice 5a port; Slice 9 may reconcile with engine TS struct shape.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct BridgeRadialGradientInstance {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) w: f32,
    pub(crate) h: f32,
    pub(crate) box_w: f32,
    pub(crate) box_h: f32,
    pub(crate) radius: f32,
    pub(crate) _pad0: f32,
    pub(crate) from_r: f32,
    pub(crate) from_g: f32,
    pub(crate) from_b: f32,
    pub(crate) from_a: f32,
    pub(crate) to_r: f32,
    pub(crate) to_g: f32,
    pub(crate) to_b: f32,
    pub(crate) to_a: f32,
    pub(crate) _pad1: f32,
    pub(crate) _pad2: f32,
    pub(crate) _pad3: f32,
    pub(crate) _pad4: f32,
}

// ─── Slice 5b — NEW GPU pipeline instance structs ─────────────────────────

/// Conic gradient instance (cmd_kind = 14).
/// 20 floats: rect + box_dims + corner_radius + colors + start_angle.
/// Mirrors LinearGradientInstance shape with start_angle replacing dir_x/dir_y.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct ConicGradientInstance {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) w: f32,
    pub(crate) h: f32,
    pub(crate) box_w: f32,
    pub(crate) box_h: f32,
    pub(crate) radius: f32,
    pub(crate) _pad0: f32,
    pub(crate) from_r: f32,
    pub(crate) from_g: f32,
    pub(crate) from_b: f32,
    pub(crate) from_a: f32,
    pub(crate) to_r: f32,
    pub(crate) to_g: f32,
    pub(crate) to_b: f32,
    pub(crate) to_a: f32,
    pub(crate) start_angle: f32, // radians
    pub(crate) _pad1: f32,
    pub(crate) _pad2: f32,
    pub(crate) _pad3: f32,
}

/// Backdrop blur instance (cmd_kind = 15).
/// 8 floats: NDC rect + blur radius (pixels) + pass `mode` + `scale` + 1 pad.
/// `mode`: 0 horizontal pass over straight alpha, 1 downsample, 2 horizontal pass over
/// premultiplied colour, 3 vertical pass and upsample (see `shaders/backdrop_blur.wgsl`).
/// `scale` is the downsample factor of the pass's low-resolution grid (1 = full resolution).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct BackdropBlurInstance {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) w: f32,
    pub(crate) h: f32,
    pub(crate) blur_radius: f32,
    pub(crate) mode: f32,
    pub(crate) scale: f32,
    pub(crate) _pad: f32,
}

/// Backdrop filter instance (cmd_kind = 16).
/// 12 floats: NDC rect + 7 filter params + 1 pad.
/// All values use convention: 100 = identity for brightness/contrast/saturate;
/// 0 = identity for grayscale/invert/sepia/hue_rotate_deg.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct BackdropFilterInstance {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) w: f32,
    pub(crate) h: f32,
    pub(crate) brightness: f32,
    pub(crate) contrast: f32,
    pub(crate) saturate: f32,
    pub(crate) grayscale: f32,
    pub(crate) invert: f32,
    pub(crate) sepia: f32,
    pub(crate) hue_rotate_deg: f32,
    pub(crate) _pad: f32,
}

/// Image mask instance (cmd_kind = 17).
/// 16 floats: NDC rect + mask region + radii + mode.
/// mode: 0.0 = uniform radius, 1.0 = per-corner radius.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct ImageMaskInstance {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) w: f32,
    pub(crate) h: f32,
    pub(crate) mask_x: f32,
    pub(crate) mask_y: f32,
    pub(crate) mask_w: f32,
    pub(crate) mask_h: f32,
    pub(crate) radius_uniform: f32,
    pub(crate) radius_tl: f32,
    pub(crate) radius_tr: f32,
    pub(crate) radius_br: f32,
    pub(crate) radius_bl: f32,
    pub(crate) mode: f32, // 0.0 = uniform, 1.0 = per-corner
    pub(crate) _pad0: f32,
    pub(crate) _pad1: f32,
}

// ─── Phase 2b Slice 5 — Self-filter pipeline (cmd_kind = 19) ─────────────────

/// Self-filter instance (cmd_kind = 19).
/// 12 floats: NDC rect [4] + 7 filter params + 1 pad = 48 bytes.
///
/// Same layout as BackdropFilterInstance (REQ-2B-403 + design §5).
/// All values use convention: 100 = identity for brightness/contrast/saturate;
/// 0 = identity for grayscale/invert/sepia/hue_rotate_deg.
///
/// Shader sees:
///   @location(0) rect:    vec4<f32>  (x,y,w,h NDC)
///   @location(1) params0: vec4<f32>  (brightness, contrast, saturate, grayscale)
///   @location(2) params1: vec4<f32>  (invert, sepia, hue_rotate_deg, _pad)
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct SelfFilterInstance {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) w: f32,
    pub(crate) h: f32,
    pub(crate) brightness: f32,
    pub(crate) contrast: f32,
    pub(crate) saturate: f32,
    pub(crate) grayscale: f32,
    pub(crate) invert: f32,
    pub(crate) sepia: f32,
    pub(crate) hue_rotate_deg: f32,
    pub(crate) _pad: f32,
}

// ─── Phase 2b — MSDF text pipeline (cmd_kind = 18) ─────────────────────────

/// MSDF glyph instance (cmd_kind = 18).
/// 16 f32 / 4 u32 fields = 64 bytes total.
///
/// Matches MsdfGlyphInstance layout in design §4.3:
///   x, y, w, h  — NDC quad position + size
///   uv_x, uv_y, uv_w, uv_h — atlas UV rect (0..1 normalized)
///   color_r/g/b/a — glyph color + alpha
///   atlas_id — which loaded atlas texture to sample (1-15)
///   msdf_flag — 0 = bitmap atlas (alpha), 1 = MSDF atlas (RGB median)
///   _pad1/_pad2 — alignment padding to 64 bytes
///
/// Shader sees:
///   @location(0) pos_size: vec4<f32>  (x,y,w,h)
///   @location(1) uv_rect:  vec4<f32>  (uv_x,uv_y,uv_w,uv_h)
///   @location(2) color:    vec4<f32>  (r,g,b,a)
///   @location(3) ids:      vec4<u32>  (atlas_id, msdf_flag, pad1, pad2)
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct MsdfGlyphInstance {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) w: f32,
    pub(crate) h: f32,
    pub(crate) uv_x: f32,
    pub(crate) uv_y: f32,
    pub(crate) uv_w: f32,
    pub(crate) uv_h: f32,
    pub(crate) color_r: f32,
    pub(crate) color_g: f32,
    pub(crate) color_b: f32,
    pub(crate) color_a: f32,
    pub(crate) atlas_id: u32,
    /// 0 = legacy bitmap atlas (alpha channel), 1 = MSDF atlas (RGB median).
    pub(crate) msdf_flag: u32,
    pub(crate) _pad1: u32,
    pub(crate) _pad2: u32,
}

#[cfg(test)]
#[path = "instances_tests.rs"]
mod tests;

// ─── Batched backdrop filters (`composite::backdrop`) ────────────────────────

/// One image of a batched blur pass (`backdrop_blur_atlas.wgsl`): the destination rectangle in
/// NDC, the blur parameters, the region of the source texture it reads and where its destination
/// region starts. Not a wire kind: the 32-byte `BackdropBlurInstance` stays the wire layout.
/// 16 floats.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct BlurPassInstance {
    /// Destination rectangle in NDC (x, y, w, h).
    pub(crate) rect: [f32; 4],
    /// Blur radius, pass mode, grid factor, unused.
    pub(crate) blur: [f32; 4],
    /// Source region in texels (x, y, width, height).
    pub(crate) source: [f32; 4],
    /// Destination region origin in pixels (x, y), unused, unused.
    pub(crate) origin: [f32; 4],
}

/// One filtered backdrop drawn onto its target (`backdrop_composite.wgsl`): where it lands, the
/// atlas texel it starts at and the rounding of its corners. 16 floats.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct BackdropQuadInstance {
    /// Destination rectangle in NDC (x, y, w, h).
    pub(crate) rect: [f32; 4],
    /// Atlas texel of the region's top-left corner (x, y) and destination pixel of the same
    /// corner (x, y).
    pub(crate) origin: [f32; 4],
    /// Corner radii in pixels: top-left, top-right, bottom-right, bottom-left.
    pub(crate) radii: [f32; 4],
    /// Region width and height in pixels, 1.0 when the corners are rounded (0.0 otherwise), unused.
    pub(crate) size: [f32; 4],
}

/// A filtered surface drawn onto its target (`image_transform.wgsl`, region entry points): the
/// 48-byte image-transform instance plus the rectangle of the atlas texture that holds the
/// surface's image, in UV space. 16 floats.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct SurfaceQuadInstance {
    pub(crate) quad: BridgeImageTransformInstance,
    /// The image's rectangle in the atlas, as fractions of its size (x, y, width, height).
    pub(crate) region: [f32; 4],
}

const _: () = {
    assert!(std::mem::size_of::<BlurPassInstance>() == 64);
    assert!(std::mem::size_of::<BackdropQuadInstance>() == 64);
    assert!(std::mem::size_of::<SurfaceQuadInstance>() == 64);
};
