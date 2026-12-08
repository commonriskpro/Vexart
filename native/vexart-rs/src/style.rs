//! The style subset of the prototype. Layout properties are converted to a `taffy::Style`;
//! paint properties go straight to the command buffer.

use vexart_core::Color;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Dim {
    #[default]
    Auto,
    Px(f32),
    /// Percent of the parent, 0..=100.
    Pct(f32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Dir {
    #[default]
    Row,
    Column,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    Stretch,
    Start,
    Center,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Justify {
    #[default]
    Start,
    Center,
    End,
    SpaceBetween,
    SpaceAround,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Border {
    pub width: f32,
    pub color: Color,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LinearGradient {
    pub from: Color,
    pub to: Color,
    /// Degrees; the unit direction is `(cos, sin)` in pixel space like the TypeScript engine.
    pub angle: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoxShadow {
    pub dx: f32,
    pub dy: f32,
    pub blur: f32,
    pub color: Color,
}

/// Style of a box node. 56 bytes of layout, the rest paint.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Style {
    // layout
    pub dir: Dir,
    pub gap: f32,
    /// top, right, bottom, left.
    pub padding: [f32; 4],
    pub width: Dim,
    pub height: Dim,
    pub grow: f32,
    pub align: Align,
    pub justify: Justify,
    // paint
    pub bg: Color,
    /// top-left, top-right, bottom-right, bottom-left.
    pub radius: [f32; 4],
    pub border: Border,
    pub gradient: Option<LinearGradient>,
    pub shadow: Option<BoxShadow>,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            // Row like the TypeScript engine's default.
            dir: Dir::Row,
            gap: 0.0,
            padding: [0.0; 4],
            width: Dim::Auto,
            height: Dim::Auto,
            grow: 0.0,
            align: Align::Stretch,
            justify: Justify::Start,
            bg: Color::TRANSPARENT,
            radius: [0.0; 4],
            border: Border::default(),
            gradient: None,
            shadow: None,
        }
    }
}

/// Style and content of a text node.
#[derive(Debug, Clone, PartialEq)]
pub struct TextStyle {
    pub color: Color,
    pub size: f32,
    pub weight: u16,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self { color: Color::rgba(255, 255, 255, 255), size: 14.0, weight: 400 }
    }
}

/// `0xRRGGBBAA` like the TypeScript engine.
pub const fn rgba(word: u32) -> Color {
    Color::from_rgba_u32(word)
}

pub const fn px(v: f32) -> Dim {
    Dim::Px(v)
}

/// Percent of the parent, 0..=100.
pub const fn pct(v: f32) -> Dim {
    Dim::Pct(v)
}
