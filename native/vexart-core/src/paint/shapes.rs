// native/vexart-core/src/paint/shapes.rs
// The typed paint vocabulary: colours, rectangles, radii and the shapes `CommandBuffer`
// can be given directly. Each type turns itself into its wire instance in exactly one
// place (`write`), including every derived field (has_fill, has_stroke, f32 colours), so
// the format has one Rust definition on the typed side as `CommandBuffer::decode` has on
// the bytes side.

use bytemuck::{Pod, Zeroable};

use super::command::CommandBuffer;
use super::instances::{
    ConicGradientInstance, BridgeGlowInstance, BridgeLinearGradientInstance, BridgeRadialGradientInstance,
    BridgeShadowInstance, BridgeShapeRectCornersInstance, BridgeShapeRectInstance,
};
use crate::error::{Error, Result};

// Wire kind numbers of the instances the typed API writes (see `wire::KINDS`).
const KIND_SHAPE_RECT: u16 = 1;
const KIND_SHAPE_RECT_CORNERS: u16 = 2;
const KIND_GLOW: u16 = 6;
const KIND_LINEAR_GRADIENT: u16 = 12;
const KIND_RADIAL_GRADIENT: u16 = 13;
const KIND_CONIC_GRADIENT: u16 = 14;
const KIND_SHADOW: u16 = 20;
const KIND_SCISSOR: u16 = super::CMD_SCISSOR_SET;
const KIND_SHAPE_RECT_EMULATED: u16 = 22;

/// An RGBA colour, 8 bits per channel, straight (not premultiplied) alpha.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const TRANSPARENT: Color = Color { r: 0, g: 0, b: 0, a: 0 };

    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// From the packed `0xRRGGBBAA` word the TypeScript engine uses.
    pub const fn from_rgba_u32(rgba: u32) -> Self {
        Self { r: (rgba >> 24) as u8, g: (rgba >> 16) as u8, b: (rgba >> 8) as u8, a: rgba as u8 }
    }

    /// The packed `0xRRGGBBAA` word.
    pub const fn to_rgba_u32(self) -> u32 {
        ((self.r as u32) << 24) | ((self.g as u32) << 16) | ((self.b as u32) << 8) | self.a as u32
    }

    /// Channels as `0.0..=1.0` floats, computed as the TypeScript packer does: the
    /// division happens in f64 and is then rounded to f32, which can differ from an f32
    /// division in the last bit.
    pub fn to_f32(self) -> [f32; 4] {
        let unit = |channel: u8| (channel as f64 / 255.0) as f32;
        [unit(self.r), unit(self.g), unit(self.b), unit(self.a)]
    }

    /// The colour as a wgpu clear value, with the same f64 division the TypeScript
    /// engine's colour conversion uses.
    pub(crate) fn to_wgpu(self) -> wgpu::Color {
        let unit = |channel: u8| channel as f64 / 255.0;
        wgpu::Color { r: unit(self.r), g: unit(self.g), b: unit(self.b), a: unit(self.a) }
    }

    /// Whether the colour paints anything (alpha above zero).
    pub const fn is_visible(self) -> bool {
        self.a > 0
    }
}

/// How a layer's first render pass starts: clear the target to a colour, or keep its
/// current contents.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LoadMode {
    Load,
    Clear(Color),
}

impl LoadMode {
    pub(crate) fn op(self) -> wgpu::LoadOp<wgpu::Color> {
        match self {
            LoadMode::Load => wgpu::LoadOp::Load,
            LoadMode::Clear(color) => wgpu::LoadOp::Clear(color.to_wgpu()),
        }
    }
}

/// A clip-space rectangle: `x`, `y` is the corner the quad starts at (-1..1) and `w`, `h`
/// its signed extent. A rectangle that grows downwards has a negative `h`, which is what
/// `from_pixels` produces.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    /// The clip-space rectangle of a pixel rectangle on a `target_w` x `target_h` target,
    /// computed in f64 like the TypeScript packer.
    pub fn from_pixels(left: f64, top: f64, width: f64, height: f64, target_w: f64, target_h: f64) -> Self {
        Self {
            x: (left / target_w * 2.0 - 1.0) as f32,
            y: (1.0 - top / target_h * 2.0) as f32,
            w: (width / target_w * 2.0) as f32,
            h: (-(height / target_h * 2.0)) as f32,
        }
    }
}

/// A size in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Size {
    pub w: f32,
    pub h: f32,
}

/// Per-corner radii in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CornerRadii {
    pub tl: f32,
    pub tr: f32,
    pub br: f32,
    pub bl: f32,
}

impl CornerRadii {
    pub const fn uniform(radius: f32) -> Self {
        Self { tl: radius, tr: radius, br: radius, bl: radius }
    }
}

/// How a shape's corners are rounded.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Radii {
    /// One radius for all four corners.
    Uniform(f32),
    PerCorner(CornerRadii),
}

/// A filled and/or stroked rounded rectangle.
///
/// Selects the wire kind: uniform radii write `shape_rect` (1), per-corner radii write
/// `shape_rect_corners` (2), and `emulated_clip` writes `shape_rect_emulated` (22).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShapeRect {
    pub rect: Rect,
    /// The shape's size in pixels (the SDF extent).
    pub size: Size,
    pub radii: Radii,
    /// Painted when its alpha is above zero.
    pub fill: Color,
    /// Painted when `stroke_width` is above zero and its alpha is above zero.
    pub stroke: Color,
    pub stroke_width: f32,
    /// Reproduce the 8-bit roundings of the offscreen clip chain. Valid for one
    /// non-overlapping draw per op, and only where `Context::clip_emulation_exact`
    /// proved the emulation exact; only uniform radii have an emulated pipeline.
    pub emulated_clip: bool,
}

/// An outer glow around a rectangle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glow {
    pub rect: Rect,
    pub color: Color,
    pub intensity: f32,
}

/// A two-stop gradient filling a rounded rectangle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Gradient {
    Linear {
        rect: Rect,
        size: Size,
        radius: f32,
        from: Color,
        to: Color,
        /// Unit direction of the gradient in pixel space.
        direction: [f32; 2],
    },
    Radial {
        rect: Rect,
        size: Size,
        radius: f32,
        from: Color,
        to: Color,
    },
    /// A sweep around the centre of the box.
    Conic {
        rect: Rect,
        size: Size,
        radius: f32,
        from: Color,
        to: Color,
        /// Where the sweep starts, in radians.
        start_angle: f32,
    },
}

/// An analytic box shadow.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shadow {
    pub rect: Rect,
    pub color: Color,
    pub radii: CornerRadii,
    /// The casting box's size in pixels.
    pub size: Size,
    pub offset: [f32; 2],
    pub blur: f32,
}

/// An in-stream hardware scissor, in target pixels. All zero resets to the target's
/// baseline scissor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Scissor {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Scissor {
    /// Back to the target's own scissor.
    pub const RESET: Scissor = Scissor { x: 0, y: 0, w: 0, h: 0 };
}

/// Wire instance of kind 21.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ScissorInstance {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

impl CommandBuffer {
    /// Append a rounded rectangle (kinds 1, 2 or 22, see `ShapeRect`). Fails only when
    /// `emulated_clip` is combined with per-corner radii.
    pub fn push_shape_rect(&mut self, shape: &ShapeRect) -> Result<()> {
        let fill = shape.fill.to_f32();
        let stroke = shape.stroke.to_f32();
        let has_fill = f32::from(shape.fill.is_visible());
        let has_stroke = f32::from(shape.stroke_width > 0.0 && shape.stroke.is_visible());
        let Rect { x, y, w, h } = shape.rect;
        match shape.radii {
            Radii::Uniform(radius) => {
                let kind = if shape.emulated_clip { KIND_SHAPE_RECT_EMULATED } else { KIND_SHAPE_RECT };
                self.push_instance(
                    kind,
                    &BridgeShapeRectInstance {
                        x,
                        y,
                        w,
                        h,
                        fill_r: fill[0],
                        fill_g: fill[1],
                        fill_b: fill[2],
                        fill_a: fill[3],
                        stroke_r: stroke[0],
                        stroke_g: stroke[1],
                        stroke_b: stroke[2],
                        stroke_a: stroke[3],
                        radius,
                        stroke_width: shape.stroke_width,
                        has_fill,
                        has_stroke,
                        size_x: shape.size.w,
                        size_y: shape.size.h,
                        _pad0: 0.0,
                        _pad1: 0.0,
                    },
                );
            }
            Radii::PerCorner(radii) => {
                if shape.emulated_clip {
                    return Err(Error::invalid(
                        "emulated clip has no per-corner pipeline: use uniform radii",
                    ));
                }
                self.push_instance(
                    KIND_SHAPE_RECT_CORNERS,
                    &BridgeShapeRectCornersInstance {
                        x,
                        y,
                        w,
                        h,
                        fill_r: fill[0],
                        fill_g: fill[1],
                        fill_b: fill[2],
                        fill_a: fill[3],
                        stroke_r: stroke[0],
                        stroke_g: stroke[1],
                        stroke_b: stroke[2],
                        stroke_a: stroke[3],
                        radius_tl: radii.tl,
                        radius_tr: radii.tr,
                        radius_br: radii.br,
                        radius_bl: radii.bl,
                        stroke_width: shape.stroke_width,
                        has_fill,
                        has_stroke,
                        size_x: shape.size.w,
                        size_y: shape.size.h,
                        _pad0: 0.0,
                        _pad1: 0.0,
                        _pad2: 0.0,
                    },
                );
            }
        }
        Ok(())
    }

    /// Append an outer glow (kind 6).
    pub fn push_glow(&mut self, glow: &Glow) {
        let color = glow.color.to_f32();
        self.push_instance(
            KIND_GLOW,
            &BridgeGlowInstance {
                x: glow.rect.x,
                y: glow.rect.y,
                w: glow.rect.w,
                h: glow.rect.h,
                color_r: color[0],
                color_g: color[1],
                color_b: color[2],
                color_a: color[3],
                intensity: glow.intensity,
                _pad0: 0.0,
                _pad1: 0.0,
                _pad2: 0.0,
            },
        );
    }

    /// Append a linear (kind 12), radial (kind 13) or conic (kind 14) gradient.
    pub fn push_gradient(&mut self, gradient: &Gradient) {
        match *gradient {
            Gradient::Linear { rect, size, radius, from, to, direction } => {
                let (from, to) = (from.to_f32(), to.to_f32());
                self.push_instance(
                    KIND_LINEAR_GRADIENT,
                    &BridgeLinearGradientInstance {
                        x: rect.x,
                        y: rect.y,
                        w: rect.w,
                        h: rect.h,
                        box_w: size.w,
                        box_h: size.h,
                        radius,
                        _pad0: 0.0,
                        from_r: from[0],
                        from_g: from[1],
                        from_b: from[2],
                        from_a: from[3],
                        to_r: to[0],
                        to_g: to[1],
                        to_b: to[2],
                        to_a: to[3],
                        dir_x: direction[0],
                        dir_y: direction[1],
                        _pad1: 0.0,
                        _pad2: 0.0,
                    },
                );
            }
            Gradient::Conic { rect, size, radius, from, to, start_angle } => {
                let (from, to) = (from.to_f32(), to.to_f32());
                self.push_instance(
                    KIND_CONIC_GRADIENT,
                    &ConicGradientInstance {
                        x: rect.x,
                        y: rect.y,
                        w: rect.w,
                        h: rect.h,
                        box_w: size.w,
                        box_h: size.h,
                        radius,
                        _pad0: 0.0,
                        from_r: from[0],
                        from_g: from[1],
                        from_b: from[2],
                        from_a: from[3],
                        to_r: to[0],
                        to_g: to[1],
                        to_b: to[2],
                        to_a: to[3],
                        start_angle,
                        _pad1: 0.0,
                        _pad2: 0.0,
                        _pad3: 0.0,
                    },
                );
            }
            Gradient::Radial { rect, size, radius, from, to } => {
                let (from, to) = (from.to_f32(), to.to_f32());
                self.push_instance(
                    KIND_RADIAL_GRADIENT,
                    &BridgeRadialGradientInstance {
                        x: rect.x,
                        y: rect.y,
                        w: rect.w,
                        h: rect.h,
                        box_w: size.w,
                        box_h: size.h,
                        radius,
                        _pad0: 0.0,
                        from_r: from[0],
                        from_g: from[1],
                        from_b: from[2],
                        from_a: from[3],
                        to_r: to[0],
                        to_g: to[1],
                        to_b: to[2],
                        to_a: to[3],
                        _pad1: 0.0,
                        _pad2: 0.0,
                        _pad3: 0.0,
                        _pad4: 0.0,
                    },
                );
            }
        }
    }

    /// Append an analytic box shadow (kind 20).
    pub fn push_shadow(&mut self, shadow: &Shadow) {
        let color = shadow.color.to_f32();
        self.push_instance(
            KIND_SHADOW,
            &BridgeShadowInstance {
                x: shadow.rect.x,
                y: shadow.rect.y,
                w: shadow.rect.w,
                h: shadow.rect.h,
                color_r: color[0],
                color_g: color[1],
                color_b: color[2],
                color_a: color[3],
                radius_tl: shadow.radii.tl,
                radius_tr: shadow.radii.tr,
                radius_br: shadow.radii.br,
                radius_bl: shadow.radii.bl,
                box_w: shadow.size.w,
                box_h: shadow.size.h,
                offset_x: shadow.offset[0],
                offset_y: shadow.offset[1],
                blur: shadow.blur,
                _pad0: 0.0,
                _pad1: 0.0,
                _pad2: 0.0,
            },
        );
    }

    /// Append an in-stream scissor (kind 21). Never coalesces with another scissor.
    pub fn push_scissor(&mut self, scissor: Scissor) {
        self.push_instance(
            KIND_SCISSOR,
            &ScissorInstance { x: scissor.x, y: scissor.y, w: scissor.w, h: scissor.h },
        );
    }
}

#[cfg(test)]
#[path = "shapes_tests.rs"]
mod tests;
