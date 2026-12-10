//! Builder-style authoring: `boxed().row().gap(8.0).bg(rgba(0x262626ff)).children((text("hi"), ...))`.
//! No proc macro. A builder is a plain description (`El`); `Tree::mount` turns it into nodes
//! and creates the effects of its reactive props.

use crate::events::{Class, Event, Handlers};
use crate::grid::{Flow, GridContainer, Line, Track};
use crate::media::{Fit, ImageData, PixelBuf, Pixmap};
use crate::portal::{Alignment, Anchor, Placement, PortalSpec};
use crate::reactive::{bind, create_effect, push_change, IntoReactive, Reactive};
use crate::style::*;
use crate::tree::{Change, Ext, NodeId, Tree};
use std::rc::Rc;
use vexart_core::{BackdropFilter, Color};

pub(crate) type Binder = Box<dyn FnOnce(NodeId)>;

/// An image from a file path (decoded off the frame loop; the node is empty until it is ready).
/// Without a width and height it takes the image's natural size; with one it keeps the aspect
/// ratio. `fit` picks how the picture sits in the box. A node `radius` rounds the picture.
pub fn image(src: impl IntoReactive<String>) -> El {
    let mut el = boxed();
    match src.into_reactive() {
        Reactive::Static(s) => el.image = Some(ImageData::file(s, Fit::Contain)),
        Reactive::Dyn(f) => {
            el.image = Some(ImageData::file(String::new(), Fit::Contain));
            el.binds.push(Box::new(move |id| bind(id, f, Change::ImageSrc)));
        }
    }
    el
}

/// A `w` x `h` pixel canvas painted by `draw`, which runs in a reactive effect (it re-runs when a
/// signal it reads changes) and fills the `Pixmap`. The canvas is stretched to its layout box
/// unless `fit` says otherwise.
pub fn canvas(w: u32, h: u32, draw: impl Fn(&mut Pixmap) + 'static) -> El {
    let mut el = boxed();
    el.image = Some(ImageData::canvas(w, h, Fit::Fill));
    el.binds.push(Box::new(move |id| {
        create_effect(move || {
            let mut pm = Pixmap::new(w, h);
            draw(&mut pm);
            push_change(id, Change::CanvasPixels(PixelBuf(Rc::new(pm.rgba))));
        });
    }));
    el
}

/// Like [`canvas`], drawn through the command API of [`CanvasContext`](crate::canvas::CanvasContext)
/// (rectangles, bezier curves, polygons, gradients, glows, nebulae, ...): `draw` records the
/// commands, which are rasterized at `w` x `h` and uploaded as one texture. A canvas larger than
/// the rasterizer limit stays empty.
pub fn canvas_ctx(w: u32, h: u32, draw: impl Fn(&mut crate::canvas::CanvasContext) + 'static) -> El {
    canvas(w, h, move |pm| {
        let mut ctx = crate::canvas::CanvasContext::new();
        draw(&mut ctx);
        if let Some(done) = ctx.rasterize(w, h) {
            *pm = done;
        }
    })
}

/// Builder for one element: style, handlers and children, mounted into the tree later.
pub struct El {
    pub(crate) text: Option<String>,
    pub(crate) style: Style,
    pub(crate) fx: Option<Box<Fx>>,
    pub(crate) tstyle: TextStyle,
    pub(crate) family: Option<String>,
    pub(crate) ext: Option<Box<Ext>>,
    pub(crate) binds: Vec<Binder>,
    pub(crate) children: Vec<El>,
    pub(crate) image: Option<ImageData>,
    pub(crate) portal: Option<PortalSpec>,
    pub(crate) motion: Option<Box<crate::events::MotionHandlers>>,
    pub(crate) aux: Option<crate::tree::Aux>,
}

impl El {
    pub(crate) fn fx_mut(&mut self) -> &mut Fx {
        self.fx.get_or_insert_with(|| Box::new(Fx::NONE))
    }
}

/// Starts an empty box element.
pub fn boxed() -> El {
    El {
        text: None,
        style: Style::default(),
        fx: None,
        tstyle: TextStyle::default(),
        family: None,
        ext: None,
        binds: Vec::new(),
        children: Vec::new(),
        image: None,
        portal: None,
        motion: None,
        aux: None,
    }
}

/// A text node. `content` may be a `&str`, a `String` or a closure/signal returning `String`.
pub fn text(content: impl IntoReactive<String>) -> El {
    let mut el = boxed();
    match content.into_reactive() {
        Reactive::Static(s) => el.text = Some(s),
        Reactive::Dyn(f) => {
            el.text = Some(String::new());
            el.binds.push(Box::new(move |id| bind(id, f, Change::Text)));
        }
    }
    el
}

/// Things that can be passed to `children`: a single element, a collection or a list of them.
pub trait IntoChildren {
    /// Appends the elements this value stands for to `out`.
    fn push_into(self, out: &mut Vec<El>);
}

impl IntoChildren for El {
    fn push_into(self, out: &mut Vec<El>) {
        out.push(self);
    }
}

impl IntoChildren for Vec<El> {
    fn push_into(self, out: &mut Vec<El>) {
        out.extend(self);
    }
}

macro_rules! tuple_children {
    ($($name:ident),+) => {
        impl<$($name: IntoChildren),+> IntoChildren for ($($name,)+) {
            #[allow(non_snake_case)]
            fn push_into(self, out: &mut Vec<El>) {
                let ($($name,)+) = self;
                $($name.push_into(out);)+
            }
        }
    };
}
tuple_children!(A);
tuple_children!(A, B);
tuple_children!(A, B, C);
tuple_children!(A, B, C, D);
tuple_children!(A, B, C, D, E);
tuple_children!(A, B, C, D, E, F);
tuple_children!(A, B, C, D, E, F, G);
tuple_children!(A, B, C, D, E, F, G, H);

impl El {
    /// Set a prop: stored directly when static, bound through an effect when reactive.
    fn prop<T: 'static>(
        mut self,
        value: impl IntoReactive<T>,
        set: fn(&mut Self, T),
        wrap: fn(T) -> Change,
    ) -> Self {
        match value.into_reactive() {
            Reactive::Static(v) => set(&mut self, v),
            Reactive::Dyn(f) => self.binds.push(Box::new(move |id| bind(id, f, wrap))),
        }
        self
    }

    fn ext(&mut self) -> &mut Ext {
        self.ext.get_or_insert_with(Default::default)
    }

    /// Lay children out left to right.
    pub fn row(mut self) -> Self {
        self.style.dir = Dir::Row;
        self
    }

    /// Lay children out top to bottom.
    pub fn column(mut self) -> Self {
        self.style.dir = Dir::Column;
        self
    }

    /// Space between children, in pixels.
    pub fn gap(self, v: impl IntoReactive<f32>) -> Self {
        self.prop(v, |e, v| e.style.gap = v, Change::Gap)
    }

    /// Uniform padding.
    pub fn padding(self, v: impl IntoReactive<f32>) -> Self {
        self.prop(v, |e, v| e.style.padding = [v; 4], |v| Change::Padding([v; 4]))
    }

    /// Padding per side, `[top, right, bottom, left]`.
    pub fn padding_sides(mut self, p: [f32; 4]) -> Self {
        self.style.padding = p;
        self
    }

    /// Horizontal and vertical padding.
    pub fn padding_xy(mut self, x: f32, y: f32) -> Self {
        self.style.padding = [y, x, y, x];
        self
    }

    /// Width of the box.
    pub fn width(self, v: impl IntoReactive<Dim>) -> Self {
        self.prop(v, |e, v| e.style.width = v, Change::Width)
    }

    /// Height of the box.
    pub fn height(self, v: impl IntoReactive<Dim>) -> Self {
        self.prop(v, |e, v| e.style.height = v, Change::Height)
    }

    /// CSS `flex: 1 1 0`: share the free space equally (zero basis, may shrink).
    pub fn flex(mut self, v: f32) -> Self {
        self.style.grow = v;
        self.style.basis0 = true;
        self.style.shrink = Some(1.0);
        self
    }

    /// Wrap children onto new lines (`flex-wrap: wrap`).
    pub fn wrap(mut self) -> Self {
        self.style.wrap = true;
        self
    }

    /// Flex-grow factor.
    pub fn grow(mut self, v: f32) -> Self {
        self.style.grow = v;
        self
    }

    /// Cross-axis alignment of the children.
    pub fn align(mut self, v: Align) -> Self {
        self.style.align = v;
        self
    }

    /// Distribution of the children along the main axis.
    pub fn justify(mut self, v: Justify) -> Self {
        self.style.justify = v;
        self
    }

    /// Background colour.
    pub fn bg(self, v: impl IntoReactive<Color>) -> Self {
        self.prop(v, |e, v| e.style.bg = v, Change::Bg)
    }

    /// Uniform corner radius, in pixels.
    pub fn radius(self, v: impl IntoReactive<f32>) -> Self {
        self.prop(v, |e, v| e.style.radius = [v; 4], |v| Change::Radius([v; 4]))
    }

    /// Per-corner radii: top-left, top-right, bottom-right, bottom-left.
    pub fn radii(mut self, v: [f32; 4]) -> Self {
        self.style.radius = v;
        self
    }

    /// Uniform border. Takes part in layout: it insets the content like padding.
    pub fn border(self, v: impl IntoReactive<Border>) -> Self {
        self.prop(v, |e, v| e.style.border = v, Change::Border)
    }

    /// Reserve layout space for a border of at least `v` pixels (see `Style::border_reserve`).
    pub fn border_reserve(self, v: impl IntoReactive<f32>) -> Self {
        self.prop(v, |e, v| e.style.border_reserve = v, Change::BorderReserve)
    }

    /// Per-side border widths `[top, right, bottom, left]` (colour from `border`).
    pub fn border_sides(self, v: impl IntoReactive<Option<[f32; 4]>>) -> Self {
        self.prop(v, |e, v| e.style.border_sides = v, Change::BorderSides)
    }

    /// Left border of `width` pixels in `color`.
    pub fn border_left(mut self, width: f32, color: Color) -> Self {
        let mut s = self.style.border_sides.unwrap_or([0.0; 4]);
        s[3] = width;
        self.style.border_sides = Some(s);
        self.style.border.color = color;
        self
    }

    /// Right border of `width` pixels in `color`.
    pub fn border_right(mut self, width: f32, color: Color) -> Self {
        let mut s = self.style.border_sides.unwrap_or([0.0; 4]);
        s[1] = width;
        self.style.border_sides = Some(s);
        self.style.border.color = color;
        self
    }

    /// Top border of `width` pixels in `color`.
    pub fn border_top(mut self, width: f32, color: Color) -> Self {
        let mut s = self.style.border_sides.unwrap_or([0.0; 4]);
        s[0] = width;
        self.style.border_sides = Some(s);
        self.style.border.color = color;
        self
    }

    /// Bottom border of `width` pixels in `color`.
    pub fn border_bottom(mut self, width: f32, color: Color) -> Self {
        let mut s = self.style.border_sides.unwrap_or([0.0; 4]);
        s[2] = width;
        self.style.border_sides = Some(s);
        self.style.border.color = color;
        self
    }

    /// Linear gradient fill.
    pub fn gradient(self, v: impl IntoReactive<Option<LinearGradient>>) -> Self {
        self.prop(v, |e, v| e.fx_mut().gradient = v.map(Into::into), |v| Change::Gradient(v.map(Into::into)))
    }

    /// A linear, radial or conic gradient fill.
    pub fn fill(self, v: impl IntoReactive<Option<GradientFill>>) -> Self {
        self.prop(v, |e, v| e.fx_mut().gradient = v, Change::Gradient)
    }

    /// Single drop shadow (replaces any others).
    pub fn shadow(self, v: impl IntoReactive<Option<BoxShadow>>) -> Self {
        self.prop(v, |e, v| e.fx_mut().shadows = [v, None, None, None], Change::Shadow)
    }

    /// Several shadows (at most `MAX_SHADOWS`), painted first to last.
    pub fn shadows(self, list: &[BoxShadow]) -> Self {
        let mut slots = [None; MAX_SHADOWS];
        for (slot, s) in slots.iter_mut().zip(list) {
            *slot = Some(*s);
        }
        self.prop(slots, |e, v| e.fx_mut().shadows = v, Change::Shadows)
    }

    /// Outer glow around the box.
    pub fn glow(self, v: impl IntoReactive<Option<Glow>>) -> Self {
        self.prop(v, |e, v| e.fx_mut().glow = v, Change::Glow)
    }

    /// Alpha multiplier of the box's paint and, inherited, its subtree (0..=1).
    pub fn opacity(self, v: impl IntoReactive<f32>) -> Self {
        self.prop(v, |e, v| e.style.opacity = v.clamp(0.0, 1.0), Change::Opacity)
    }

    /// Scale, rotate and translate the box and its subtree (layout is unaffected).
    pub fn transform(self, v: impl IntoReactive<Option<Transform>>) -> Self {
        self.prop(v, |e, v| e.fx_mut().transform = v, Change::Transform)
    }

    /// CSS-like filter on the box's own pixels (blur, brightness, ...; `100` is the identity of
    /// brightness/contrast/saturate, `0` of the rest).
    pub fn filter(self, v: impl IntoReactive<Option<BackdropFilter>>) -> Self {
        self.prop(v, |e, v| e.fx_mut().filter = v, Change::Filter)
    }

    /// Filter on what was painted behind the box.
    pub fn backdrop(self, v: impl IntoReactive<Option<BackdropFilter>>) -> Self {
        self.prop(v, |e, v| e.fx_mut().backdrop = v, Change::Backdrop)
    }

    /// Backdrop blur of `radius` pixels (glassmorphism).
    pub fn backdrop_blur(self, radius: f32) -> Self {
        self.backdrop(Some(BackdropFilter { blur: radius, ..BackdropFilter::IDENTITY }))
    }

    /// Stacking order among siblings.
    pub fn z(self, v: impl IntoReactive<i32>) -> Self {
        self.prop(v, |e, v| e.style.z = v, Change::Z)
    }

    /// The box itself is transparent to the pointer (its children still are not).
    pub fn passthrough(self, v: impl IntoReactive<bool>) -> Self {
        self.prop(v, |e, v| e.style.passthrough = v, Change::Passthrough)
    }

    /// Uniform margin, in pixels.
    pub fn margin(self, v: impl IntoReactive<f32>) -> Self {
        self.prop(v, |e, v| e.style.margin = [v; 4], |v| Change::Margin([v; 4]))
    }

    /// `[top, right, bottom, left]` margins.
    pub fn margins(self, v: impl IntoReactive<[f32; 4]>) -> Self {
        self.prop(v, |e, v| e.style.margin = v, Change::Margin)
    }

    /// Margin of `x` pixels left and right and `y` pixels top and bottom.
    pub fn margin_xy(mut self, x: f32, y: f32) -> Self {
        self.style.margin = [y, x, y, x];
        self
    }

    /// Minimum width, in pixels.
    pub fn min_width(mut self, v: f32) -> Self {
        self.style.min[0] = Some(v);
        self
    }

    /// Minimum height, in pixels.
    pub fn min_height(mut self, v: f32) -> Self {
        self.style.min[1] = Some(v);
        self
    }

    /// Maximum width, in pixels.
    pub fn max_width(mut self, v: f32) -> Self {
        self.style.max[0] = Some(v);
        self
    }

    /// Maximum height, in pixels.
    pub fn max_height(mut self, v: f32) -> Self {
        self.style.max[1] = Some(v);
        self
    }

    /// Flex-shrink factor.
    pub fn shrink(mut self, v: f32) -> Self {
        self.style.shrink = Some(v);
        self
    }

    /// This box's own cross-axis alignment, overriding the parent's.
    pub fn align_self(mut self, v: Align) -> Self {
        self.style.align_self = Some(v);
        self
    }

    /// Fill the parent across its main axis' perpendicular: in a column the box takes the whole
    /// width, in a row the whole height (`align-self: stretch`).
    pub fn stretch(self) -> Self {
        self.align_self(Align::Stretch)
    }

    /// Single-line text that does not fit ends in an ellipsis (implies `nowrap`).
    pub fn ellipsis(self, v: impl IntoReactive<bool>) -> Self {
        self.prop(v, |e, v| e.tstyle.ellipsis = v, Change::TextEllipsis)
    }

    /// Wrapped text limited to `n` lines, the last ending in an ellipsis (0: no limit).
    pub fn max_lines(self, n: impl IntoReactive<u16>) -> Self {
        self.prop(n, |e, v| e.tstyle.max_lines = v, Change::TextMaxLines)
    }

    /// A ring around the border box while the node has keyboard focus (drawn outside the box,
    /// no layout effect).
    pub fn focus_ring(mut self, color: Color, width: f32, offset: f32) -> Self {
        self.ext().states[1].ring = Some(Ring { color, width, offset });
        self
    }

    /// A ring around the border box while the pointer is over the node.
    pub fn hover_ring(mut self, color: Color, width: f32, offset: f32) -> Self {
        self.ext().states[0].ring = Some(Ring { color, width, offset });
        self
    }

    // text props
    /// Text colour.
    pub fn color(self, v: impl IntoReactive<Color>) -> Self {
        self.prop(v, |e, v| e.tstyle.color = v, Change::TextColor)
    }

    /// Font size, in pixels.
    pub fn size(self, v: impl IntoReactive<f32>) -> Self {
        self.prop(v, |e, v| e.tstyle.size = v, Change::TextSize)
    }

    /// Font weight (100..=900).
    pub fn weight(self, v: impl IntoReactive<u16>) -> Self {
        self.prop(v, |e, v| e.tstyle.weight = v, Change::TextWeight)
    }

    /// Italic face.
    pub fn italic(self, v: impl IntoReactive<bool>) -> Self {
        self.prop(v, |e, v| e.tstyle.italic = v, Change::TextItalic)
    }

    /// Horizontal alignment of the text lines inside the node's box.
    pub fn text_align(self, v: impl IntoReactive<TextAlign>) -> Self {
        self.prop(v, |e, v| e.tstyle.align = v, Change::TextAlign)
    }

    /// Never wrap at the box width (shorthand for `white_space(WhiteSpace::NoWrap)`; `false`
    /// goes back to wrapping unless another mode was chosen).
    pub fn nowrap(self, v: impl IntoReactive<bool>) -> Self {
        use crate::style::WhiteSpace::*;
        self.prop(
            v,
            |e, v| {
                e.tstyle.white_space = match (v, e.tstyle.white_space) {
                    (true, _) => NoWrap,
                    (false, NoWrap) => Normal,
                    (false, keep) => keep,
                }
            },
            Change::TextNoWrap,
        )
    }

    /// Whitespace handling: wrap at spaces (default), never wrap (`NoWrap`, also `PRE`) or wrap
    /// keeping runs of spaces (`PreWrap`). See [`WhiteSpace`].
    pub fn white_space(self, v: impl IntoReactive<crate::style::WhiteSpace>) -> Self {
        self.prop(v, |e, v| e.tstyle.white_space = v, Change::TextWhiteSpace)
    }

    /// Where wrapping text may break inside a word: `Normal` (only a too-long word is broken),
    /// `KeepAll` (never) or `BreakAll` (anywhere). See [`WordBreak`].
    pub fn word_break(self, v: impl IntoReactive<crate::style::WordBreak>) -> Self {
        self.prop(v, |e, v| e.tstyle.word_break = v, Change::TextWordBreak)
    }

    /// Line height in pixels (default `1.2 * size`). The TypeScript `lineHeight` read values up to 4
    /// as a multiple of the font size; here a multiple is `size * 1.5` worked out by the caller
    /// (`class("leading-normal")` does it for you).
    pub fn line_height(self, v: impl IntoReactive<f32>) -> Self {
        self.prop(v, |e, v| e.tstyle.line_height = v, Change::TextLineHeight)
    }

    /// Font family fallback list, e.g. `"JetBrains Mono, monospace"`.
    pub fn family(mut self, families: &str) -> Self {
        self.family = Some(families.to_owned());
        self
    }

    /// Horizontal and vertical overflow behaviour.
    pub fn overflow(self, v: impl IntoReactive<[Overflow; 2]>) -> Self {
        self.prop(v, |e, v| e.style.overflow = v, Change::Overflow)
    }

    /// Clip children to the box.
    pub fn clip(self) -> Self {
        self.overflow([Overflow::Hidden; 2])
    }

    /// A vertically scrolling box (wheel, keys, or a bound offset).
    pub fn scroll_y(self) -> Self {
        self.overflow([Overflow::Visible, Overflow::Scroll])
    }

    /// A horizontally scrolling box.
    pub fn scroll_x(self) -> Self {
        self.overflow([Overflow::Scroll, Overflow::Visible])
    }

    /// Bind the scroll offset `[x, y]`.
    pub fn scroll_offset(self, v: impl IntoReactive<[f32; 2]>) -> Self {
        self.prop(v, |e, v| e.ext().scroll = v, Change::Scroll)
    }

    /// Remove the box from layout and paint.
    pub fn hidden(self, v: impl IntoReactive<bool>) -> Self {
        self.prop(v, |e, v| e.style.hidden = v, Change::Hidden)
    }

    /// Take the box out of the flex flow and place it `(left, top)` from the parent's origin.
    /// It paints in tree order, so a later absolute box covers earlier siblings.
    pub fn absolute(self, x: f32, y: f32) -> Self {
        self.prop(Some([x, y]), |e, v| e.style.abs = v, Change::Position)
    }

    /// Scrollbar thumb colour (transparent hides it).
    pub fn scrollbar(self, v: impl IntoReactive<Color>) -> Self {
        self.prop(v, |e, v| e.style.scrollbar = v, Change::Scrollbar)
    }

    /// A divider line of `width` px and colour `color` between each pair of adjacent children:
    /// horizontal in a column, vertical in a row, across the whole box. It is painted, not laid
    /// out: it takes no space, sits in the middle of the `gap` when the gap is at least as wide
    /// as the line and otherwise over the leading edge of the later child. `width` 0 removes it.
    pub fn border_between(self, v: impl IntoReactive<crate::style::Border>) -> Self {
        self.prop(
            v,
            |e, v| {
                let aux = e.aux.get_or_insert_with(Default::default);
                aux.divider = (v.width > 0.0).then_some(v);
            },
            Change::BorderBetween,
        )
    }

    /// Lines the wheel scrolls this container per tick (default 1; a line is one terminal row,
    /// `App::set_cell_size`). Larger scrolls faster, `0.5` half a line. Only the container the
    /// wheel scrolls is affected, so a nested scroll view keeps its own speed. The app-wide cap
    /// (`AppConfig::scroll_speed`) still applies on top.
    pub fn scroll_speed(mut self, lines: f32) -> Self {
        self.aux.get_or_insert_with(Default::default).scroll_speed = (lines != 1.0).then_some(lines.max(0.0));
        self
    }

    /// Can take keyboard focus (Tab order is tree order).
    pub fn focusable(mut self) -> Self {
        self.ext().focusable = true;
        self
    }

    /// Makes the text inside this element selectable with the pointer: press and drag highlights
    /// the characters between the two points, across every text node of the element in tree
    /// order and across wrapped lines, and releasing copies them to the clipboard (OSC 52). Put
    /// it on a text node for that text alone, or on a container for everything in it.
    /// `App::selected_text` returns the selection: text on separate rows is joined with
    /// newlines, a soft wrap adds nothing.
    pub fn selectable(mut self) -> Self {
        self.ext().selectable = true;
        self
    }

    /// A glow while the node is hovered.
    pub fn hover_glow(mut self, g: Glow) -> Self {
        self.ext().states[0].glow = Some(g);
        self
    }

    /// Background colour while hovered.
    pub fn hover_bg(mut self, c: Color) -> Self {
        self.ext().states[0].bg = Some(c);
        self
    }

    /// Border colour while hovered.
    pub fn hover_border(mut self, c: Color) -> Self {
        self.ext().states[0].border = Some(c);
        self
    }

    /// Text colour while hovered.
    pub fn hover_color(mut self, c: Color) -> Self {
        self.ext().states[0].text = Some(c);
        self
    }

    /// Paint overrides while the node has keyboard focus (the focus-visible hook).
    /// A glow while the node has focus.
    pub fn focus_glow(mut self, g: Glow) -> Self {
        self.ext().states[1].glow = Some(g);
        self
    }

    /// Background colour while focused.
    pub fn focus_bg(mut self, c: Color) -> Self {
        self.ext().states[1].bg = Some(c);
        self
    }

    /// Border colour while focused.
    pub fn focus_border(mut self, c: Color) -> Self {
        self.ext().states[1].border = Some(c);
        self
    }

    /// Text colour while focused.
    pub fn focus_color(mut self, c: Color) -> Self {
        self.ext().states[1].text = Some(c);
        self
    }

    /// Paint overrides while the mouse button is held on the node.
    /// A glow while the node is activeed.
    pub fn active_glow(mut self, g: Glow) -> Self {
        self.ext().states[2].glow = Some(g);
        self
    }

    /// Background colour while pressed.
    pub fn active_bg(mut self, c: Color) -> Self {
        self.ext().states[2].bg = Some(c);
        self
    }

    /// Border colour while pressed.
    pub fn active_border(mut self, c: Color) -> Self {
        self.ext().states[2].border = Some(c);
        self
    }

    /// Text colour while pressed.
    pub fn active_color(mut self, c: Color) -> Self {
        self.ext().states[2].text = Some(c);
        self
    }

    /// Handlers of one class on one element chain: setting a second one runs it after the
    /// first, so layers (a styled component's visuals, a headless component's behaviour) can each
    /// add theirs. `stop_propagation` only affects ancestors, never the chain.
    fn on(mut self, class: Class, f: impl for<'a> Fn(&mut Event<'a>) + 'static) -> Self {
        let f = guarded_handler(f);
        let handlers: &mut Handlers = &mut self.ext().handlers;
        let next: crate::events::Handler = match handlers.get(class).cloned() {
            Some(prev) => Rc::new(move |e: &mut Event<'_>| {
                prev(e);
                f(e);
            }) as crate::events::Handler,
            None => f,
        };
        handlers.set(class, next);
        self
    }

    /// The pointer moved over the node or a descendant (hover motion; a held button does not
    /// matter). Bubbles. While a node holds the pointer capture it receives `Drag` instead.
    /// `on_enter`/`on_leave` report the pointer joining or leaving the node's subtree once;
    /// this reports every movement inside it.
    pub fn on_mouse_move(self, f: impl for<'a> Fn(&mut Event<'a>) + 'static) -> Self {
        self.on_motion(crate::events::Motion::Move, f)
    }

    /// The pointer arrived on this node, or a descendant, coming from a different node (the DOM's
    /// `mouseover`: it bubbles and fires again when the pointer crosses between children, unlike
    /// `on_enter`).
    pub fn on_mouse_over(self, f: impl for<'a> Fn(&mut Event<'a>) + 'static) -> Self {
        self.on_motion(crate::events::Motion::Over, f)
    }

    /// The pointer left this node, or a descendant, for a different node (the DOM's `mouseout`;
    /// bubbles, unlike `on_leave`).
    pub fn on_mouse_out(self, f: impl for<'a> Fn(&mut Event<'a>) + 'static) -> Self {
        self.on_motion(crate::events::Motion::Out, f)
    }

    fn on_motion(mut self, class: crate::events::Motion, f: impl for<'a> Fn(&mut Event<'a>) + 'static) -> Self {
        self.motion.get_or_insert_with(Default::default).add(class, guarded_handler(f));
        self
    }

    /// Mouse released over the node it was pressed on, or Enter/Space on the focused node.
    pub fn on_press(self, f: impl for<'a> Fn(&mut Event<'a>) + 'static) -> Self {
        self.on(Class::Press, f)
    }

    /// Handler for a mouse button pressed over the node.
    pub fn on_mouse_down(self, f: impl for<'a> Fn(&mut Event<'a>) + 'static) -> Self {
        self.on(Class::MouseDown, f)
    }

    /// Handler for a mouse button released over the node.
    pub fn on_mouse_up(self, f: impl for<'a> Fn(&mut Event<'a>) + 'static) -> Self {
        self.on(Class::MouseUp, f)
    }

    /// The pointer entered the node or a descendant.
    pub fn on_enter(self, f: impl for<'a> Fn(&mut Event<'a>) + 'static) -> Self {
        self.on(Class::Enter, f)
    }

    /// Handler for the pointer leaving the node.
    pub fn on_leave(self, f: impl for<'a> Fn(&mut Event<'a>) + 'static) -> Self {
        self.on(Class::Leave, f)
    }

    /// A key reached the node (it is focused, or an ancestor of the focused node).
    pub fn on_key(self, f: impl for<'a> Fn(&mut Event<'a>) + 'static) -> Self {
        self.on(Class::Key, f)
    }

    /// Handler for pasted text.
    pub fn on_paste(self, f: impl for<'a> Fn(&mut Event<'a>) + 'static) -> Self {
        self.on(Class::Paste, f)
    }

    /// A wheel tick over the node.
    pub fn on_scroll(self, f: impl for<'a> Fn(&mut Event<'a>) + 'static) -> Self {
        self.on(Class::Scroll, f)
    }

    /// The pointer moved while the node holds the pointer capture (see `Event::capture_pointer`).
    pub fn on_drag(self, f: impl for<'a> Fn(&mut Event<'a>) + 'static) -> Self {
        self.on(Class::Drag, f)
    }

    /// Handler for the node gaining keyboard focus.
    pub fn on_focus(self, f: impl for<'a> Fn(&mut Event<'a>) + 'static) -> Self {
        self.on(Class::Focus, f)
    }

    /// Handler for the node losing keyboard focus.
    pub fn on_blur(self, f: impl for<'a> Fn(&mut Event<'a>) + 'static) -> Self {
        self.on(Class::Blur, f)
    }

    /// Mount this element in the overlay layer (above the whole scene) next to `anchor` instead
    /// of where it appears in the tree; `gap` pixels from the anchor, flipping to the other side
    /// when it would leave the frame. The element's own position in the tree stays an empty
    /// placeholder that owns it: when the placeholder goes away, so does the element.
    pub fn portal(mut self, anchor: Anchor, placement: Placement, align: Alignment, gap: f32) -> Self {
        self.portal = Some(PortalSpec { anchor, placement, align, gap });
        self
    }

    /// How an image or canvas sits in its box.
    pub fn fit(self, v: impl IntoReactive<Fit>) -> Self {
        self.prop(
            v,
            |e, v| {
                if let Some(i) = &mut e.image {
                    i.fit = v;
                }
            },
            Change::ImageFit,
        )
    }

    fn grid_mut(&mut self) -> &mut GridContainer {
        self.ext().grid.get_or_insert_with(GridContainer::default)
    }

    /// Lay the children out as a CSS grid with these column tracks.
    pub fn grid_columns(mut self, tracks: Vec<Track>) -> Self {
        self.grid_mut().columns = tracks;
        self
    }

    /// Row tracks of a grid container.
    pub fn grid_rows(mut self, tracks: Vec<Track>) -> Self {
        self.grid_mut().rows = tracks;
        self
    }

    /// Size of the implicit columns/rows (cycled).
    pub fn grid_auto(mut self, columns: Vec<Track>, rows: Vec<Track>) -> Self {
        let g = self.grid_mut();
        g.auto_columns = columns;
        g.auto_rows = rows;
        self
    }

    /// Auto-placement direction of a grid container.
    pub fn grid_flow(mut self, flow: Flow) -> Self {
        self.grid_mut().flow = flow;
        self
    }

    /// Column gap and row gap.
    pub fn grid_gap(mut self, column: f32, row: f32) -> Self {
        self.grid_mut().gaps = Some([column, row]);
        self
    }

    /// Named template areas, one string per row (`"head head"`, `"nav main"`, `.` is empty).
    pub fn grid_areas(mut self, rows: &[&str]) -> Self {
        self.grid_mut().areas = rows.iter().map(|r| (*r).to_owned()).collect();
        self
    }

    /// Horizontal alignment of items in their cells.
    /// Alignment of the grid items inside their cells across the block axis (default: stretch).
    pub fn grid_align_items(mut self, v: Align) -> Self {
        self.grid_mut().align_items = Some(v);
        self
    }

    /// Default horizontal alignment of items within their grid cells.
    pub fn grid_justify_items(mut self, v: Align) -> Self {
        self.grid_mut().justify_items = Some(v);
        self
    }

    /// Distribution of the grid's columns within the container.
    pub fn grid_justify_content(mut self, v: Justify) -> Self {
        self.grid_mut().justify_content = Some(v);
        self
    }

    /// Distribution of the grid's rows within the container.
    pub fn grid_align_content(mut self, v: Justify) -> Self {
        self.grid_mut().align_content = Some(v);
        self
    }

    /// Item: column `start..end` lines (1-based), either may be `Line::Span(n)` or `Line::Auto`.
    pub fn grid_col(mut self, start: Line, end: Line) -> Self {
        self.style.grid_item.col = [start, end];
        self
    }

    /// Row placement of a grid item, from line `start` to line `end`.
    pub fn grid_row(mut self, start: Line, end: Line) -> Self {
        self.style.grid_item.row = [start, end];
        self
    }

    /// Span `n` columns from the auto-placed position.
    pub fn col_span(self, n: u16) -> Self {
        self.grid_col(Line::Auto, Line::Span(n))
    }

    /// Span `n` grid rows.
    pub fn row_span(self, n: u16) -> Self {
        self.grid_row(Line::Auto, Line::Span(n))
    }

    /// Occupy the template area `name`.
    pub fn grid_area(mut self, name: &str) -> Self {
        self.ext().grid_area = Some(name.to_owned());
        self
    }

    /// This grid item's own horizontal alignment within its cell.
    pub fn justify_self(mut self, v: Align) -> Self {
        self.style.grid_item.justify_self = Some(v);
        self
    }

    /// Run `f` with the node's id when it is created (a ref: keep the id to reveal or measure it).
    pub fn on_mount(mut self, f: impl FnOnce(NodeId) + 'static) -> Self {
        self.binds.push(Box::new(f));
        self
    }

    /// Appends one child.
    pub fn child(mut self, c: impl Into<El>) -> Self {
        self.children.push(c.into());
        self
    }

    /// Appends several children.
    pub fn children(mut self, c: impl IntoChildren) -> Self {
        c.push_into(&mut self.children);
        self
    }
}

/// A handler as stored on a node: inside an error boundary a panicking handler is contained there
/// (see `error`); with no boundary live it is stored as is.
fn guarded_handler(f: impl for<'a> Fn(&mut Event<'a>) + 'static) -> crate::events::Handler {
    match crate::error::guard_for_new_closure() {
        None => Rc::new(f),
        Some(b) => Rc::new(move |e: &mut Event<'_>| {
            crate::error::guarded(&b, crate::error::Source::Update, || f(e));
        }),
    }
}

impl From<f32> for Dim {
    fn from(v: f32) -> Self {
        Dim::Px(v)
    }
}

impl Tree {
    /// Instantiate `el` (and its subtree) as nodes, create the effects of its reactive props
    /// and return its id. Must run inside the reactive root (`App::new` does).
    pub fn mount(&mut self, mut el: El) -> NodeId {
        let Some(spec) = el.portal.take() else { return self.mount_plain(el) };
        el.style.abs = Some([0.0, 0.0]);
        let content = self.mount_plain(el);
        let overlay = self.ensure_overlay();
        self.append(overlay, content);
        self.portals.push((content, spec));
        // Hidden (display none): no space, never hoisted, and no absolute box whose removal could leave
        // its parent a childless container.
        let holder = self.create_box(Style { hidden: true, ..Style::default() });
        if let Some(node) = self.node_mut(holder) {
            node.ext_mut().portal = Some(content);
        }
        holder
    }

    fn mount_plain(&mut self, el: El) -> NodeId {
        let mut tstyle = el.tstyle;
        if let Some(f) = &el.family {
            tstyle.family = self.family_id(f);
        }
        let id = match (el.text, el.image) {
            (_, Some(data)) => self.create_image(el.style, data),
            (Some(content), None) => self.create_text_with(content, tstyle, el.style),
            (None, None) => self.create_box(el.style),
        };
        if let Some(fx) = el.fx {
            if let Some(node) = self.node_mut(id) {
                node.fx = Some(fx);
            }
        }
        if let Some(ext) = el.ext {
            let grid = ext.grid.is_some() || ext.grid_area.is_some();
            if let Some(node) = self.node_mut(id) {
                node.ext = Some(ext);
            }
            if grid {
                self.refresh_layout_style(id);
            }
        }
        for child in el.children {
            let c = self.mount(child);
            self.append(id, c);
        }
        if let Some(motion) = el.motion {
            self.motion.insert(id, motion);
        }
        if let Some(aux) = el.aux {
            self.aux.insert(id, aux);
        }
        for bind in el.binds {
            bind(id);
        }
        id
    }
}
