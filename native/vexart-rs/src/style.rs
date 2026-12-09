//! The style of nodes. Layout properties are converted to a `taffy::Style`; paint properties go
//! to the command buffer (see `paint`).

use vexart_core::{BackdropFilter, Color};

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Dim {
    #[default]
    Auto,
    Px(f32),
    /// Percent of the parent, 0..=100.
    Pct(f32),
    /// The TypeScript `"grow"`: fill the parent. Along the parent's main axis the box grows into
    /// the free space (`flex-grow: 1`); across it, the box stretches to the parent's size.
    Grow,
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
    SpaceEvenly,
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

/// The shape of a two-stop gradient.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GradientKind {
    /// Degrees; the unit direction is `(cos, sin)` in pixel space.
    Linear(f32),
    Radial,
    /// Start angle in degrees.
    Conic(f32),
}

/// A two-stop gradient fill (linear, radial or conic).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GradientFill {
    pub kind: GradientKind,
    pub from: Color,
    pub to: Color,
}

impl GradientFill {
    pub const fn radial(from: Color, to: Color) -> Self {
        Self { kind: GradientKind::Radial, from, to }
    }

    pub const fn conic(from: Color, to: Color, start_deg: f32) -> Self {
        Self { kind: GradientKind::Conic(start_deg), from, to }
    }
}

impl From<LinearGradient> for GradientFill {
    fn from(g: LinearGradient) -> Self {
        Self { kind: GradientKind::Linear(g.angle), from: g.from, to: g.to }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoxShadow {
    pub dx: f32,
    pub dy: f32,
    pub blur: f32,
    pub color: Color,
}

/// Most shadows one box can carry.
pub const MAX_SHADOWS: usize = 4;

/// An outer glow around the box (the engine's halo pipeline).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glow {
    /// How far the halo reaches past the box, in pixels.
    pub radius: f32,
    pub color: Color,
    /// 0..=100 like the TypeScript engine.
    pub intensity: f32,
}

/// A 2D transform of a box and its subtree about `origin` (fractions of the box; `0.5` is the
/// centre): skew, then scale, then rotate, then translate. Layout uses the untransformed box; hit-testing maps
/// the pointer back through the inverse, so a box is hit where it is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform {
    pub translate: [f32; 2],
    pub scale: [f32; 2],
    /// Degrees, clockwise.
    pub rotate: f32,
    /// Shear in degrees along x and y, applied before the scale (the TypeScript `skewX` / `skewY`).
    pub skew: [f32; 2],
    pub origin: [f32; 2],
}

impl Default for Transform {
    fn default() -> Self {
        Self { translate: [0.0; 2], scale: [1.0; 2], rotate: 0.0, skew: [0.0; 2], origin: [0.5; 2] }
    }
}

impl Transform {
    pub fn is_identity(&self) -> bool {
        self.translate == [0.0; 2] && self.scale == [1.0; 2] && self.rotate == 0.0 && self.skew == [0.0; 2]
    }
}

/// A ring drawn outside the border box that does not take part in layout (the focus ring).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ring {
    pub color: Color,
    pub width: f32,
    /// Gap between the border box and the ring.
    pub offset: f32,
}

/// Style of a box node.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Style {
    // layout
    pub dir: Dir,
    pub gap: f32,
    /// top, right, bottom, left.
    pub padding: [f32; 4],
    /// top, right, bottom, left.
    pub margin: [f32; 4],
    pub width: Dim,
    pub height: Dim,
    /// Minimum and maximum `[width, height]` in pixels.
    pub min: [Option<f32>; 2],
    pub max: [Option<f32>; 2],
    pub grow: f32,
    /// `None`: clipping boxes shrink, others do not.
    pub shrink: Option<f32>,
    /// Start from a zero flex basis when growing (CSS `flex: 1`) even without clipping.
    pub basis0: bool,
    /// Wrap flex items onto new lines (CSS `flex-wrap: wrap`).
    pub wrap: bool,
    pub align: Align,
    pub align_self: Option<Align>,
    pub justify: Justify,
    /// Horizontal and vertical overflow.
    pub overflow: [Overflow; 2],
    /// Takes no part in layout or paint (like `display: none`).
    pub hidden: bool,
    /// Out of the flex flow, at `(left, top)` from the parent's padding box. Later siblings
    /// (and so painting) still follow tree order: this is how overlays are made.
    pub abs: Option<[f32; 2]>,
    /// Stacking order among siblings: higher paints later and is hit first; ties keep tree order.
    pub z: i32,
    /// Hit-testing passes through the box to what is behind it (its own box only).
    pub passthrough: bool,
    /// Placement in a grid parent (ignored elsewhere).
    pub grid_item: crate::grid::GridItem,
    // paint
    pub bg: Color,
    /// top-left, top-right, bottom-right, bottom-left.
    pub radius: [f32; 4],
    /// Uniform border. It takes part in layout: it insets the content like padding does.
    pub border: Border,
    /// Per-side widths `[top, right, bottom, left]` overriding `border.width`.
    pub border_sides: Option<[f32; 4]>,
    /// Layout-only minimum border width, in pixels: the content is inset by at least this much
    /// even while the painted border is thinner. A control whose focus ring is a 2 px border
    /// reserves 2 px so that focusing it does not move its content (the TypeScript engine does
    /// the same with the widest `hoverStyle`/`activeStyle`/`focusStyle` border).
    pub border_reserve: f32,
    /// Multiplies the alpha of the box's paint and, inherited, of its whole subtree.
    pub opacity: f32,
    /// Thumb colour of a scroll container's scrollbar (transparent hides it).
    pub scrollbar: Color,
}

/// The rarely used visual effects of a box. Stored out of line (`Node::fx`, `El::fx`): most
/// boxes have none of them, and together they are two thirds of what `Style` would weigh.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fx {
    pub gradient: Option<GradientFill>,
    /// Shadows, painted first to last.
    pub shadows: [Option<BoxShadow>; MAX_SHADOWS],
    pub glow: Option<Glow>,
    pub transform: Option<Transform>,
    /// CSS-like filter on the box's own rendered pixels (its subtree included).
    pub filter: Option<BackdropFilter>,
    /// Blur and colour filter on what was painted behind the box (glassmorphism).
    pub backdrop: Option<BackdropFilter>,
}

impl Fx {
    /// No effects.
    pub const NONE: Fx = Fx { gradient: None, shadows: [None; MAX_SHADOWS], glow: None, transform: None, filter: None, backdrop: None };
}

impl Default for Fx {
    fn default() -> Self {
        Fx::NONE
    }
}

impl Default for Style {
    fn default() -> Self {
        Self {
            // Row like the TypeScript engine's default.
            dir: Dir::Row,
            gap: 0.0,
            padding: [0.0; 4],
            margin: [0.0; 4],
            width: Dim::Auto,
            height: Dim::Auto,
            min: [None; 2],
            max: [None; 2],
            grow: 0.0,
            shrink: None,
            basis0: false,
            wrap: false,
            align: Align::Start,
            align_self: None,
            justify: Justify::Start,
            overflow: [Overflow::Visible; 2],
            hidden: false,
            abs: None,
            z: 0,
            passthrough: false,
            grid_item: crate::grid::GridItem::default(),
            bg: Color::TRANSPARENT,
            radius: [0.0; 4],
            border: Border::default(),
            border_sides: None,
            border_reserve: 0.0,
            opacity: 1.0,
            scrollbar: Color::rgba(255, 255, 255, 64),
        }
    }
}

impl Style {
    /// Border widths `[top, right, bottom, left]` that are painted.
    pub fn border_widths(&self) -> [f32; 4] {
        self.border_sides.unwrap_or([self.border.width.max(0.0); 4])
    }

    /// Border widths that take part in layout: the painted widths, or `border_reserve` where
    /// that is larger and no per-side widths are given.
    pub fn layout_border_widths(&self) -> [f32; 4] {
        self.border_sides.unwrap_or([self.border.width.max(self.border_reserve).max(0.0); 4])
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
    /// Single-line text wider than its box ends in an ellipsis instead of overflowing.
    /// Implies `nowrap`.
    pub ellipsis: bool,
    /// Wrapped text clamped to this many lines, the last ending in an ellipsis (0: no limit).
    pub max_lines: u16,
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
            ellipsis: false,
            max_lines: 0,
        }
    }
}

impl TextStyle {
    pub fn line_px(&self) -> f32 {
        if self.line_height > 0.0 { self.line_height } else { (self.size * 1.2).ceil() }
    }

    pub fn no_wrap(&self) -> bool {
        self.nowrap || self.ellipsis
    }
}

/// Paint overrides applied while a node is hovered, focused or pressed. They never change
/// layout, so a state change costs one paint-dirty mark and no layout pass.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct StatePaint {
    pub bg: Option<Color>,
    pub border: Option<Color>,
    pub text: Option<Color>,
    /// A glow while the state holds (`hoverStyle={{ glow }}`).
    pub glow: Option<Glow>,
    /// A ring around the border box while the state holds (the focus ring).
    pub ring: Option<Ring>,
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

/// Fill the parent: grow along its main axis, stretch across it (see [`Dim::Grow`]).
pub const fn grow() -> Dim {
    Dim::Grow
}
