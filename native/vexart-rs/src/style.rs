//! The style of nodes. Layout properties are converted to a `taffy::Style`; paint properties go
//! to the command buffer (see `paint`).

use vexart_core::{BackdropFilter, Color};

/// A width or height of a box.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Dim {
    /// Size from content or flex rules.
    #[default]
    Auto,
    /// Fixed size in pixels.
    Px(f32),
    /// Percent of the parent, 0..=100.
    Pct(f32),
    /// The TypeScript `"grow"`: fill the parent. Along the parent's main axis the box grows into
    /// the free space (`flex-grow: 1`); across it, the box stretches to the parent's size.
    Grow,
}

/// Main axis of a box's children.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Dir {
    /// Children laid out left to right.
    #[default]
    Row,
    /// Children laid out top to bottom.
    Column,
}

/// Cross-axis alignment of children.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    /// Stretch to fill the cross axis.
    #[default]
    Stretch,
    /// Align to the cross-axis start.
    Start,
    /// Centre on the cross axis.
    Center,
    /// Align to the cross-axis end.
    End,
}

/// Distribution of children along the main axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Justify {
    /// Pack at the start.
    #[default]
    Start,
    /// Pack in the centre.
    Center,
    /// Pack at the end.
    End,
    /// Equal space between children, none at the ends.
    SpaceBetween,
    /// Equal space around each child.
    SpaceAround,
    /// Equal space between children and at the ends.
    SpaceEvenly,
}

/// What happens to children that do not fit. `Hidden` and `Scroll` clip to the box; `Scroll`
/// additionally lets the wheel (or a bound scroll offset) move the content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Overflow {
    /// Children are drawn outside the box when they overflow.
    #[default]
    Visible,
    /// Children are clipped to the box.
    Hidden,
    /// Children are clipped and the content can be scrolled.
    Scroll,
}

/// Horizontal alignment of text within its box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextAlign {
    /// Align to the left edge.
    #[default]
    Left,
    /// Centre.
    Center,
    /// Align to the right edge.
    Right,
}

/// A uniform border.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Border {
    /// Width in pixels.
    pub width: f32,
    /// Border colour.
    pub color: Color,
}

/// A two-stop linear gradient.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LinearGradient {
    /// Colour at the start.
    pub from: Color,
    /// Colour at the end.
    pub to: Color,
    /// Degrees; the unit direction is `(cos, sin)` in pixel space like the TypeScript engine.
    pub angle: f32,
}

/// The shape of a two-stop gradient.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GradientKind {
    /// Degrees; the unit direction is `(cos, sin)` in pixel space.
    Linear(f32),
    /// Circular gradient from the centre outwards.
    Radial,
    /// Start angle in degrees.
    Conic(f32),
}

/// A two-stop gradient fill (linear, radial or conic).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GradientFill {
    /// Shape of the gradient.
    pub kind: GradientKind,
    /// Colour at the start (or centre).
    pub from: Color,
    /// Colour at the end (or edge).
    pub to: Color,
}

impl GradientFill {
    /// A radial gradient from `from` (centre) to `to` (edge).
    pub const fn radial(from: Color, to: Color) -> Self {
        Self { kind: GradientKind::Radial, from, to }
    }

    /// A conic gradient sweeping from `from` to `to`, starting at `start_deg` degrees.
    pub const fn conic(from: Color, to: Color, start_deg: f32) -> Self {
        Self { kind: GradientKind::Conic(start_deg), from, to }
    }
}

impl From<LinearGradient> for GradientFill {
    fn from(g: LinearGradient) -> Self {
        Self { kind: GradientKind::Linear(g.angle), from: g.from, to: g.to }
    }
}

/// A drop shadow of a box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoxShadow {
    /// Horizontal offset in pixels.
    pub dx: f32,
    /// Vertical offset in pixels.
    pub dy: f32,
    /// Blur radius in pixels.
    pub blur: f32,
    /// Shadow colour.
    pub color: Color,
}

/// Most shadows one box can carry.
pub const MAX_SHADOWS: usize = 4;

/// An outer glow around the box (the engine's halo pipeline).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glow {
    /// How far the halo reaches past the box, in pixels.
    pub radius: f32,
    /// Halo colour.
    pub color: Color,
    /// 0..=100 like the TypeScript engine.
    pub intensity: f32,
}

/// A 2D transform of a box and its subtree about `origin` (fractions of the box; `0.5` is the
/// centre): skew, then scale, then rotate, then translate. Layout uses the untransformed box; hit-testing maps
/// the pointer back through the inverse, so a box is hit where it is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform {
    /// Translation `[x, y]` in pixels.
    pub translate: [f32; 2],
    /// Scale factors `[x, y]` (1 is unscaled).
    pub scale: [f32; 2],
    /// Degrees, clockwise.
    pub rotate: f32,
    /// Shear in degrees along x and y, applied before the scale (the TypeScript `skewX` / `skewY`).
    pub skew: [f32; 2],
    /// Transform origin `[x, y]` as fractions of the box.
    pub origin: [f32; 2],
}

impl Default for Transform {
    fn default() -> Self {
        Self { translate: [0.0; 2], scale: [1.0; 2], rotate: 0.0, skew: [0.0; 2], origin: [0.5; 2] }
    }
}

impl Transform {
    /// Whether the transform changes nothing (origin is irrelevant then).
    pub fn is_identity(&self) -> bool {
        self.translate == [0.0; 2] && self.scale == [1.0; 2] && self.rotate == 0.0 && self.skew == [0.0; 2]
    }
}

/// A ring drawn outside the border box that does not take part in layout (the focus ring).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ring {
    /// Ring colour.
    pub color: Color,
    /// Ring thickness in pixels.
    pub width: f32,
    /// Gap between the border box and the ring.
    pub offset: f32,
}

/// Style of a box node.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Style {
    // layout
    /// Main axis of the children.
    pub dir: Dir,
    /// Space between children, in pixels.
    pub gap: f32,
    /// top, right, bottom, left.
    pub padding: [f32; 4],
    /// top, right, bottom, left.
    pub margin: [f32; 4],
    /// Width of the box.
    pub width: Dim,
    /// Height of the box.
    pub height: Dim,
    /// Minimum and maximum `[width, height]` in pixels.
    pub min: [Option<f32>; 2],
    /// Maximum `[width, height]` in pixels.
    pub max: [Option<f32>; 2],
    /// Flex-grow factor (0 does not grow).
    pub grow: f32,
    /// `None`: clipping boxes shrink, others do not.
    pub shrink: Option<f32>,
    /// Start from a zero flex basis when growing (CSS `flex: 1`) even without clipping.
    pub basis0: bool,
    /// Wrap flex items onto new lines (CSS `flex-wrap: wrap`).
    pub wrap: bool,
    /// Cross-axis alignment of the children.
    pub align: Align,
    /// This box's own cross-axis alignment, overriding the parent's.
    pub align_self: Option<Align>,
    /// Distribution of the children along the main axis.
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
    /// Background colour.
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
    /// Two-stop gradient fill painted over the background.
    pub gradient: Option<GradientFill>,
    /// Shadows, painted first to last.
    pub shadows: [Option<BoxShadow>; MAX_SHADOWS],
    /// Outer glow.
    pub glow: Option<Glow>,
    /// 2D transform of the box and its subtree.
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

/// How a text node treats whitespace and the width of its box (CSS `white-space`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WhiteSpace {
    /// Wrap at spaces when a line is full (default).
    #[default]
    Normal,
    /// Never wrap at the box width; spaces are kept and explicit newlines still break the line.
    /// This is CSS `white-space: pre` ([`WhiteSpace::PRE`]): the engine always keeps the spaces,
    /// so there is no separate collapsing no-wrap mode.
    NoWrap,
    /// Wrap at the box width but keep runs of spaces (CSS `white-space: pre-wrap`).
    PreWrap,
}

impl WhiteSpace {
    /// CSS `white-space: pre`: no wrapping, whitespace and newlines kept. Same as `NoWrap`.
    pub const PRE: WhiteSpace = WhiteSpace::NoWrap;
}

/// Where wrapping text may break inside a word (CSS `word-break` and `overflow-wrap`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WordBreak {
    /// Break at spaces; a word too long for a whole line is broken between characters
    /// (CSS `overflow-wrap: break-word`, the default).
    #[default]
    Normal,
    /// Never break inside a word: a too-long word overflows the box (CSS `overflow-wrap: normal`).
    KeepAll,
    /// Break between any two characters once the line is full, even when the word would fit on
    /// the next line (CSS `word-break: break-all`). Spaces count at their real width.
    BreakAll,
}

/// Style and content of a text node.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextStyle {
    /// Text colour.
    pub color: Color,
    /// Font size in pixels.
    pub size: f32,
    /// Font weight (100..=900, 400 normal, 700 bold).
    pub weight: u16,
    /// Italic face.
    pub italic: bool,
    /// Index into the tree's font family table (0 is `sans-serif`).
    pub family: u16,
    /// Horizontal alignment within the box.
    pub align: TextAlign,
    /// How whitespace and the box width shape the lines (see [`WhiteSpace`]).
    pub white_space: WhiteSpace,
    /// Where a line may break inside text that wraps (see [`WordBreak`]).
    pub word_break: WordBreak,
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
            white_space: WhiteSpace::Normal,
            word_break: WordBreak::Normal,
            line_height: 0.0,
            ellipsis: false,
            max_lines: 0,
        }
    }
}

impl TextStyle {
    /// Height of one line in pixels (`line_height`, or the default derived from `size`).
    pub fn line_px(&self) -> f32 {
        if self.line_height > 0.0 { self.line_height } else { (self.size * 1.2).ceil() }
    }

    /// Whether the text never wraps at the box width (`nowrap` or `ellipsis`).
    pub fn no_wrap(&self) -> bool {
        self.white_space == WhiteSpace::NoWrap || self.ellipsis
    }

    /// The engine's layout options for this style: `wrap` is whether the text is being laid out
    /// at a box width (`false`: on one line, whatever the style says).
    pub fn layout_options(&self, wrap: bool) -> vexart_core::LayoutOptions {
        use vexart_core::{WhiteSpaceMode, WordBreakMode};
        let white_space = match (wrap && !self.no_wrap(), self.white_space) {
            (false, _) => WhiteSpaceMode::NoWrap,
            (true, WhiteSpace::PreWrap) => WhiteSpaceMode::PreWrap,
            (true, _) => WhiteSpaceMode::Normal,
        };
        let word_break = match self.word_break {
            WordBreak::Normal => WordBreakMode::Normal,
            WordBreak::KeepAll => WordBreakMode::KeepAll,
            WordBreak::BreakAll => WordBreakMode::BreakAll,
        };
        vexart_core::LayoutOptions { italic: self.italic, white_space, word_break }
    }
}

/// Paint overrides applied while a node is hovered, focused or pressed. They never change
/// layout, so a state change costs one paint-dirty mark and no layout pass.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct StatePaint {
    /// Background colour while the state holds.
    pub bg: Option<Color>,
    /// Border colour while the state holds.
    pub border: Option<Color>,
    /// Text colour while the state holds.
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

/// A colour from a CSS-style hex string, the form the TypeScript API took everywhere
/// (`backgroundColor="#1e1e2e"`): `#rgb`, `#rrggbb` or `#rrggbbaa`, the `#` optional. `None` when
/// the text is not one of those.
///
/// ```
/// use vexart_rs::style::{hex, rgba};
/// let ink: Option<vexart_rs::Color> = hex("#1e1e2e"); // `Color` is re-exported at the crate root
/// assert_eq!(ink, Some(rgba(0x1e1e2eff)));
/// assert_eq!(hex("fff"), Some(rgba(0xffffffff)));
/// assert_eq!(hex("#00000080"), Some(rgba(0x00000080)));
/// assert_eq!(hex("#12345"), None);
/// ```
pub fn hex(text: &str) -> Option<Color> {
    let h = text.strip_prefix('#').unwrap_or(text);
    if !h.is_ascii() {
        return None;
    }
    let n = |s: &str| u8::from_str_radix(s, 16).ok();
    match h.len() {
        3 => Some(Color::rgba(n(&h[0..1])? * 17, n(&h[1..2])? * 17, n(&h[2..3])? * 17, 255)),
        6 => Some(Color::rgba(n(&h[0..2])?, n(&h[2..4])?, n(&h[4..6])?, 255)),
        8 => Some(Color::rgba(n(&h[0..2])?, n(&h[2..4])?, n(&h[4..6])?, n(&h[6..8])?)),
        _ => None,
    }
}

/// A fixed size in pixels.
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
