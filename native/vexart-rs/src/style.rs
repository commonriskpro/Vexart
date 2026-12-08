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

/// What happens to children that do not fit. `Hidden` and `Scroll` clip to the box; `Scroll`
/// additionally lets the wheel (or a bound scroll offset) move the content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Overflow {
    #[default]
    Visible,
    Hidden,
    Scroll,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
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
    /// Horizontal and vertical overflow.
    pub overflow: [Overflow; 2],
    /// Takes no part in layout or paint (like `display: none`).
    pub hidden: bool,
    /// Out of the flex flow, at `(left, top)` from the parent's padding box. Later siblings
    /// (and so painting) still follow tree order: this is how overlays are made.
    pub abs: Option<[f32; 2]>,
    // paint
    pub bg: Color,
    /// top-left, top-right, bottom-right, bottom-left.
    pub radius: [f32; 4],
    pub border: Border,
    pub gradient: Option<LinearGradient>,
    pub shadow: Option<BoxShadow>,
    /// Thumb colour of a scroll container's scrollbar (transparent hides it).
    pub scrollbar: Color,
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
            overflow: [Overflow::Visible; 2],
            hidden: false,
            abs: None,
            bg: Color::TRANSPARENT,
            radius: [0.0; 4],
            border: Border::default(),
            gradient: None,
            shadow: None,
            scrollbar: Color::rgba(255, 255, 255, 64),
        }
    }
}

/// Style and content of a text node.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextStyle {
    pub color: Color,
    pub size: f32,
    pub weight: u16,
    pub italic: bool,
    /// Index into the tree's font family table (0 is `sans-serif`).
    pub family: u16,
    pub align: TextAlign,
    /// Never wrap at the box width (explicit newlines still break).
    pub nowrap: bool,
    /// Line height in pixels; 0 is `1.2 * size` rounded up.
    pub line_height: f32,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            color: Color::rgba(255, 255, 255, 255),
            size: 14.0,
            weight: 400,
            italic: false,
            family: 0,
            align: TextAlign::Left,
            nowrap: false,
            line_height: 0.0,
        }
    }
}

impl TextStyle {
    pub fn line_px(&self) -> f32 {
        if self.line_height > 0.0 { self.line_height } else { (self.size * 1.2).ceil() }
    }
}

/// Paint overrides applied while a node is hovered, focused or pressed. They never change
/// layout, so a state change costs one paint-dirty mark and no layout pass.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct StatePaint {
    pub bg: Option<Color>,
    pub border: Option<Color>,
    pub text: Option<Color>,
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
