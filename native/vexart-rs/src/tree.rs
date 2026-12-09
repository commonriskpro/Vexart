//! The retained node tree: an arena of nodes addressed by `(index, generation)` handles.
//!
//! Every property change goes through `Tree::apply(Change)`, which compares with the stored
//! value and marks the node `LAYOUT` or `PAINT` dirty only if something really changed.
//! There is no tree diff anywhere: a signal write produces one `Change` for one node.

use crate::events::Handlers;
use crate::media::{Fit, ImageData, PixelBuf, Release, Source, State};
use crate::portal::{self, Anchor, PortalSpec};
use crate::style::*;
use std::ops::Range;
use sycamore_reactive::NodeHandle;
use taffy::{AvailableSpace, NodeId as TaffyId, TaffyTree};
use vexart_core::{BackdropFilter, Color};

const NONE: u32 = u32::MAX;

/// Handle of a node. Stale handles (the slot was freed, maybe reused) are rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeId {
    pub(crate) idx: u32,
    gen: u32,
}

impl NodeId {
    /// The handle as one number (slot in the low half, generation in the high half): a stable
    /// name for tools that talk about nodes from outside the process.
    pub fn to_raw(self) -> u64 {
        (u64::from(self.gen) << 32) | u64::from(self.idx)
    }

    /// The handle [`to_raw`](Self::to_raw) produced. A number that names no live node is
    /// rejected by [`Tree::node`] like any stale handle.
    pub fn from_raw(raw: u64) -> NodeId {
        NodeId { idx: raw as u32, gen: (raw >> 32) as u32 }
    }
}

/// A change of one property of one node. Small and `'static`, so a reactive effect can queue it.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    /// Width of the box.
    Width(Dim),
    /// Height of the box.
    Height(Dim),
    /// Space between children, in pixels.
    Gap(f32),
    /// Padding `[top, right, bottom, left]` in pixels.
    Padding([f32; 4]),
    /// Flex-grow factor.
    Grow(f32),
    /// Main axis of the children.
    Direction(Dir),
    /// Cross-axis alignment of the children.
    AlignItems(Align),
    /// Distribution along the main axis.
    Justify(Justify),
    /// Background colour.
    Bg(Color),
    /// Corner radii `[top-left, top-right, bottom-right, bottom-left]` in pixels.
    Radius([f32; 4]),
    /// Uniform border.
    Border(Border),
    /// Per-side border widths `[top, right, bottom, left]`.
    BorderSides(Option<[f32; 4]>),
    /// Layout-only minimum border width.
    BorderReserve(f32),
    /// Margin `[top, right, bottom, left]` in pixels.
    Margin([f32; 4]),
    /// Minimum `[width, height]` in pixels.
    Min([Option<f32>; 2]),
    /// Maximum `[width, height]` in pixels.
    Max([Option<f32>; 2]),
    /// Flex-shrink factor (`None`: default rule).
    Shrink(Option<f32>),
    /// Own cross-axis alignment.
    AlignSelf(Option<Align>),
    /// Gradient fill.
    Gradient(Option<GradientFill>),
    /// One shadow: sets the first slot and clears the others.
    Shadow(Option<BoxShadow>),
    /// All shadow slots, painted first to last.
    Shadows([Option<BoxShadow>; MAX_SHADOWS]),
    /// Outer glow.
    Glow(Option<Glow>),
    /// Opacity multiplier, 0.0..=1.0.
    Opacity(f32),
    /// 2D transform.
    Transform(Option<Transform>),
    /// CSS-like filter on the box's own pixels.
    Filter(Option<BackdropFilter>),
    /// Filter on what was painted behind the box.
    Backdrop(Option<BackdropFilter>),
    /// Stacking order among siblings.
    Z(i32),
    /// Whether hit-testing passes through the box.
    Passthrough(bool),
    /// Whether a text node ends in an ellipsis instead of overflowing.
    TextEllipsis(bool),
    /// Line clamp of a text node (0: no limit).
    TextMaxLines(u16),
    /// The source file of an image node.
    ImageSrc(String),
    /// How an image is fitted to its box.
    ImageFit(Fit),
    /// New pixels of a canvas node.
    CanvasPixels(PixelBuf),
    /// Text colour.
    TextColor(Color),
    /// Font size in pixels.
    TextSize(f32),
    /// Font weight (100..=900).
    TextWeight(u16),
    /// Italic face.
    TextItalic(bool),
    /// Horizontal alignment of text.
    TextAlign(TextAlign),
    /// Whether text never wraps at the box width.
    TextNoWrap(bool),
    /// Whitespace handling of a text node.
    TextWhiteSpace(crate::style::WhiteSpace),
    /// Word breaking of a text node.
    TextWordBreak(crate::style::WordBreak),
    /// Line height in pixels (0: derived from the size).
    TextLineHeight(f32),
    /// New content of a text node.
    Text(String),
    /// Horizontal and vertical overflow.
    Overflow([Overflow; 2]),
    /// Whether the node takes part in layout and paint.
    Hidden(bool),
    /// Absolute `(left, top)` position, or `None` for in-flow.
    Position(Option<[f32; 2]>),
    /// Scrollbar thumb colour.
    Scrollbar(Color),
    /// Scroll offset `[x, y]` of a scroll container (paint only; clamped when painted).
    Scroll([f32; 2]),
    /// Divider drawn between the children of a box (width 0 removes it); paint only.
    BorderBetween(crate::style::Border),
}

/// Rarely used per-node settings, kept in a table of the tree (`Tree::aux`) so a node that uses
/// none of them pays nothing: the table is empty until an element sets one.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Aux {
    /// Divider drawn between the children (`El::border_between`).
    pub divider: Option<crate::style::Border>,
    /// Wheel lines per tick of a scroll container (`El::scroll_speed`).
    pub scroll_speed: Option<f32>,
}

impl Change {
    /// Whether the change can move or resize anything (needs a layout pass).
    pub fn affects_layout(&self) -> bool {
        matches!(
            self,
            Change::Width(_)
                | Change::Height(_)
                | Change::Gap(_)
                | Change::Padding(_)
                | Change::Grow(_)
                | Change::Direction(_)
                | Change::AlignItems(_)
                | Change::Justify(_)
                | Change::TextSize(_)
                | Change::TextWeight(_)
                | Change::TextItalic(_)
                | Change::TextNoWrap(_)
                | Change::TextWhiteSpace(_)
                | Change::TextWordBreak(_)
                | Change::TextEllipsis(_)
                | Change::TextMaxLines(_)
                | Change::Border(_)
                | Change::BorderSides(_)
                | Change::BorderReserve(_)
                | Change::Margin(_)
                | Change::Min(_)
                | Change::Max(_)
                | Change::Shrink(_)
                | Change::AlignSelf(_)
                | Change::TextLineHeight(_)
                | Change::Text(_)
                | Change::Overflow(_)
                | Change::Hidden(_)
                | Change::Position(_)
        )
    }
}

/// Dirty bit: the node needs a layout pass.
pub const DIRTY_LAYOUT: u8 = 1;
/// Dirty bit: the node needs repainting.
pub const DIRTY_PAINT: u8 = 2;

/// Interaction state bits kept on a node (`Node::flags`).
pub const FLAG_HOVER: u8 = 1;
/// Set while the node holds keyboard focus.
pub const FLAG_FOCUS: u8 = 2;
/// Set while the node is pressed.
pub const FLAG_ACTIVE: u8 = 4;
/// Some child has been `hidden` or absolutely positioned at some point: child positions are
/// no longer monotonic, so the binary search over children is off for this node.
pub const FLAG_IRREGULAR: u8 = 8;
/// Some child has a non-zero `z`: paint and hit order are not tree order.
pub const FLAG_ZORDER: u8 = 16;
/// A text node with `ellipsis` (listed in `Tree::ellipsis` until it is freed).
pub const FLAG_ELLIPSIS: u8 = 32;

/// What a node is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A container with children.
    Box,
    /// A run of text.
    Text,
    /// A decoded image or a canvas (see `image`).
    Image,
}

/// Cached measurements of a text node. NaN means "not measured".
#[derive(Clone, Copy)]
pub(crate) struct TextCache {
    /// Unwrapped width and height, and the longest-word width (min-content).
    pub nat_w: f32,
    pub nat_h: f32,
    pub min_w: f32,
    /// Last wrapped measurement: the width limit it was made for and its result.
    pub lim: f32,
    pub lim_w: f32,
    pub lim_h: f32,
    /// Width the ellipsis of this node was last resolved for (NaN: stale).
    pub ell_for: f32,
}

impl TextCache {
    const EMPTY: TextCache = TextCache { nat_w: f32::NAN, nat_h: f32::NAN, min_w: f32::NAN, lim: f32::NAN, lim_w: 0.0, lim_h: 0.0, ell_for: f32::NAN };
}

/// Per-node data only interactive, dynamic or stateful nodes need.
#[derive(Default)]
pub struct Ext {
    /// Event handlers of the node.
    pub handlers: Handlers,
    /// Whether the node can take keyboard focus.
    pub focusable: bool,
    /// A text node the pointer can select by dragging.
    pub selectable: bool,
    /// Scroll offset `[x, y]` (raw; clamped when used).
    pub scroll: [f32; 2],
    /// Paint overrides: hover, focus, active.
    pub states: [StatePaint; 3],
    /// Dynamic children (`show` / `each`).
    pub region: Option<crate::dynamic::Region>,
    /// Reactive scope of a dynamically mounted node, disposed with it.
    pub scope: Option<NodeHandle>,
    /// The visible, truncated text (ending in an ellipsis) of a text node that does not fit.
    pub ellipsized: Option<String>,
    /// Image / canvas data of an image node.
    pub image: Option<ImageData>,
    /// On a portal's placeholder: the content mounted in the overlay.
    pub portal: Option<NodeId>,
    /// Grid container data (this node lays its children out as a CSS grid).
    pub grid: Option<crate::grid::GridContainer>,
    /// Name of the template area this node occupies in a grid parent.
    pub grid_area: Option<String>,
}

/// One node of the tree: its style, text, layout state and optional extras.
pub struct Node {
    gen: u32,
    alive: bool,
    parent: u32,
    pub(crate) children: Vec<u32>,
    pub(crate) taffy: TaffyId,
    /// What kind of node this is.
    pub kind: Kind,
    /// Box style (layout and paint).
    pub style: Style,
    /// Text style (used by text nodes).
    pub tstyle: TextStyle,
    /// Text content (text nodes).
    pub text: String,
    pub(crate) tcache: TextCache,
    /// Pending work, `DIRTY_*` bits.
    pub dirty: u8,
    /// Interaction and bookkeeping bits, `FLAG_*`.
    pub flags: u8,
    /// Extent of the node and everything it paints or can be hit at, relative to its own
    /// top-left: `[min_x, min_y, max_x, max_y]`. Equals the box unless children overflow it.
    pub(crate) reach: [f32; 4],
    /// Layout rectangle relative to the parent, snapped to whole pixels (`round_pass`).
    rl: [f32; 4],
    /// Unrounded absolute `[x, y, w, h]` the last `round_pass` saw (NaN: never), and whether
    /// the node is on the path from a node marked for layout (`round_pass` descends there).
    ab: [f32; 4],
    on_path: bool,
    /// The box size `reach` was computed for (NaN: never), and whether something below this
    /// node changed layout since (see `update_reach`).
    reach_size: [f32; 2],
    reach_stale: bool,
    pub(crate) ext: Option<Box<Ext>>,
    /// Gradient, shadows, glow, transform and filters; `None` for the many boxes without any.
    pub(crate) fx: Option<Box<Fx>>,
}

impl Node {
    /// The node's visual effects (none when it has no `Fx`).
    pub fn fx(&self) -> &Fx {
        self.fx.as_deref().unwrap_or(&Fx::NONE)
    }

    /// The extra data of the node, if it has any.
    pub fn ext(&self) -> Option<&Ext> {
        self.ext.as_deref()
    }

    /// The extra data of the node, created on first use.
    pub fn ext_mut(&mut self) -> &mut Ext {
        self.ext.get_or_insert_with(Default::default)
    }

    /// Scroll offset `[x, y]` in pixels (raw, not clamped).
    pub fn scroll(&self) -> [f32; 2] {
        self.ext.as_ref().map_or([0.0; 2], |e| e.scroll)
    }

    /// Whether this box clips its children.
    pub fn clips(&self) -> bool {
        self.style.overflow != [Overflow::Visible; 2]
    }

    /// Per-axis `[x, y]` whether the box scrolls (overflow `Scroll`).
    pub fn scrolls(&self) -> [bool; 2] {
        [self.style.overflow[0] == Overflow::Scroll, self.style.overflow[1] == Overflow::Scroll]
    }

    /// Whether the node can take keyboard focus.
    pub fn focusable(&self) -> bool {
        self.ext.as_ref().is_some_and(|e| e.focusable)
    }

    /// The paint override for state `which` (0 hover, 1 focus, 2 active).
    fn state(&self, which: usize) -> Option<&StatePaint> {
        self.ext.as_ref().map(|e| &e.states[which])
    }

    /// Background colour after applying the active state overrides (active > focus > hover).
    pub fn eff_bg(&self) -> Color {
        if self.flags & (FLAG_HOVER | FLAG_FOCUS | FLAG_ACTIVE) != 0 {
            for (bit, which) in [(FLAG_ACTIVE, 2), (FLAG_FOCUS, 1), (FLAG_HOVER, 0)] {
                if self.flags & bit != 0 {
                    if let Some(c) = self.state(which).and_then(|s| s.bg) {
                        return c;
                    }
                }
            }
        }
        self.style.bg
    }

    /// Border colour after applying the active state overrides (active > focus > hover).
    pub fn eff_border(&self) -> Color {
        if self.flags & (FLAG_HOVER | FLAG_FOCUS | FLAG_ACTIVE) != 0 {
            for (bit, which) in [(FLAG_ACTIVE, 2), (FLAG_FOCUS, 1), (FLAG_HOVER, 0)] {
                if self.flags & bit != 0 {
                    if let Some(c) = self.state(which).and_then(|s| s.border) {
                        return c;
                    }
                }
            }
        }
        self.style.border.color
    }

    /// The glow to draw now: that of the active state, else the node's own.
    pub fn eff_glow(&self) -> Option<Glow> {
        if self.flags & (FLAG_HOVER | FLAG_FOCUS | FLAG_ACTIVE) != 0 {
            for (bit, which) in [(FLAG_ACTIVE, 2), (FLAG_FOCUS, 1), (FLAG_HOVER, 0)] {
                if self.flags & bit != 0 {
                    if let Some(g) = self.state(which).and_then(|s| s.glow) {
                        return Some(g);
                    }
                }
            }
        }
        self.fx().glow
    }

    /// Text colour after applying the active state overrides (active > focus > hover).
    pub fn eff_text_color(&self) -> Color {
        if self.flags & (FLAG_HOVER | FLAG_FOCUS | FLAG_ACTIVE) != 0 {
            for (bit, which) in [(FLAG_ACTIVE, 2), (FLAG_FOCUS, 1), (FLAG_HOVER, 0)] {
                if self.flags & bit != 0 {
                    if let Some(c) = self.state(which).and_then(|s| s.text) {
                        return c;
                    }
                }
            }
        }
        self.tstyle.color
    }

    /// The ring to draw around the border box now: the focus ring, else the hover ring.
    pub fn ring(&self) -> Option<Ring> {
        if self.flags & (FLAG_HOVER | FLAG_FOCUS) == 0 {
            return None;
        }
        let e = self.ext.as_ref()?;
        if self.flags & FLAG_FOCUS != 0 {
            if let Some(r) = e.states[1].ring {
                return Some(r);
            }
        }
        if self.flags & FLAG_HOVER != 0 { e.states[0].ring } else { None }
    }

    /// Whether any paint override exists for the state (so a state change needs a repaint).
    pub fn has_state_paint(&self, which: usize) -> bool {
        self.state(which).is_some_and(|s| *s != StatePaint::default())
    }
}

/// Measures a text node: `(node, known size, available space) -> content size`.
pub type MeasureFn<'a> =
    dyn FnMut(&mut Node, &[String], taffy::Size<Option<f32>>, taffy::Size<AvailableSpace>) -> taffy::Size<f32> + 'a;

/// The arena, the taffy layout tree mirroring it, and the dirty bookkeeping.
pub struct Tree {
    pub(crate) nodes: Vec<Node>,
    free: Vec<u32>,
    pub(crate) taffy: TaffyTree<u32>,
    root: u32,
    /// Nodes made dirty since the last frame, in order of first change.
    dirty_nodes: Vec<u32>,
    layout_dirty: bool,
    paint_dirty: bool,
    /// Painted selection: for each selected text node (by index), the highlighted rectangles
    /// `[x, y, w, h]` inside it, one per wrapped line. Empty when nothing is selected.
    pub(crate) sel_hl: std::collections::HashMap<u32, Vec<[f32; 4]>>,
    /// Font family fallback lists (NUL separated); index 0 is `sans-serif`.
    pub(crate) families: Vec<String>,
    /// Scratch stack for subtree removal.
    stack: Vec<u32>,
    round_stack: Vec<(u32, f32, f32)>,
    /// Text nodes with an ellipsis (stale entries are dropped when seen).
    pub(crate) ellipsis: Vec<u32>,
    /// Set by a layout pass: `reach` of every node must be recomputed.
    reach_dirty: bool,
    /// Image nodes whose `src` needs loading, canvases with new pixels, textures to give back.
    pub(crate) image_requests: Vec<u32>,
    pub(crate) canvas_dirty: Vec<u32>,
    pub(crate) image_releases: Vec<Release>,
    /// Nodes using each image file.
    image_users: std::collections::HashMap<String, u32>,
    /// The overlay layer (full-frame, hit-transparent, last child of the root) once a portal needs it.
    overlay: u32,
    pub(crate) portals: Vec<(NodeId, PortalSpec)>,
    /// `on_mouse_move` / `on_mouse_over` / `on_mouse_out` handlers: empty (and free) until an
    /// element registers one.
    pub(crate) motion: std::collections::HashMap<NodeId, Box<crate::events::MotionHandlers>>,
    /// Dividers and per-container scroll speeds (see [`Aux`]).
    pub(crate) aux: std::collections::HashMap<NodeId, Aux>,
}

impl Default for Tree {
    fn default() -> Self {
        Self::new()
    }
}

/// Text measurement callback: `(node, families, text, wrap width)` to `(width, height)`.
pub type TextMeasure<'a> = dyn FnMut(&Node, &[String], &str, Option<f32>) -> (f32, f32) + 'a;

impl Tree {
    /// An empty tree with no root.
    pub fn new() -> Self {
        Self {
            nodes: Vec::new(),
            free: Vec::new(),
            taffy: {
                // Pixel snapping is ours (`round_pass`): it has to follow the TypeScript engine.
                let mut t = TaffyTree::new();
                t.disable_rounding();
                t
            },
            root: NONE,
            dirty_nodes: Vec::new(),
            layout_dirty: true,
            paint_dirty: true,
            sel_hl: std::collections::HashMap::new(),
            families: vec!["sans-serif".to_owned()],
            stack: Vec::new(),
            round_stack: Vec::new(),
            ellipsis: Vec::new(),
            reach_dirty: true,
            image_requests: Vec::new(),
            canvas_dirty: Vec::new(),
            image_releases: Vec::new(),
            image_users: std::collections::HashMap::new(),
            overlay: NONE,
            portals: Vec::new(),
            motion: std::collections::HashMap::new(),
            aux: std::collections::HashMap::new(),
        }
    }

    /// The highlight rectangles (relative to the node) painted for the selected part of a text
    /// node, one per wrapped line; empty when none of it is selected.
    pub fn selection_rects(&self, id: NodeId) -> &[[f32; 4]] {
        self.sel_hl.get(&id.idx).map_or(&[], Vec::as_slice)
    }

    /// The visible text nodes under `root` (itself included), in document order. A hidden
    /// container hides its subtree.
    pub(crate) fn text_nodes(&self, root: NodeId, out: &mut Vec<NodeId>) {
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            let Some(n) = self.node(id) else { continue };
            if n.style.hidden {
                continue;
            }
            if n.kind == Kind::Text && !n.text.is_empty() {
                out.push(id);
            }
            let kids: Vec<NodeId> = self.children(id).collect();
            stack.extend(kids.into_iter().rev());
        }
    }

    /// Index of a font family fallback list (families separated by `,`), registering it once.
    pub fn family_id(&mut self, families: &str) -> u16 {
        let list = families.split(',').map(str::trim).collect::<Vec<_>>().join("\0");
        if let Some(i) = self.families.iter().position(|f| *f == list) {
            return i as u16;
        }
        self.families.push(list);
        (self.families.len() - 1) as u16
    }

    fn alloc(&mut self, kind: Kind, style: Style, tstyle: TextStyle, text: String) -> NodeId {
        let ttyle = if kind == Kind::Text { text_to_taffy(&style) } else { to_taffy(&style, None) };
        let idx = match self.free.pop() {
            Some(idx) => idx,
            None => {
                self.nodes.push(Node {
                    gen: 0,
                    alive: false,
                    parent: NONE,
                    children: Vec::new(),
                    taffy: TaffyId::new(0),
                    kind,
                    style,
                    tstyle: TextStyle::default(),
                    text: String::new(),
                    tcache: TextCache::EMPTY,
                    dirty: 0,
                    flags: 0,
                    reach: [0.0; 4],
                    rl: [0.0; 4],
                    ab: [f32::NAN; 4],
                    on_path: true,
                    fx: None,
                    reach_size: [f32::NAN; 2],
                    reach_stale: true,
                    ext: None,
                });
                (self.nodes.len() - 1) as u32
            }
        };
        let taffy = self.taffy.new_leaf_with_context(ttyle, idx).expect("taffy leaf");
        let node = &mut self.nodes[idx as usize];
        node.alive = true;
        node.parent = NONE;
        node.children.clear();
        node.taffy = taffy;
        node.kind = kind;
        node.style = style;
        node.tstyle = tstyle;
        node.text = text;
        node.tcache = TextCache::EMPTY;
        node.dirty = 0;
        node.flags = 0;
        node.ext = None;
        node.reach = [0.0; 4];
        node.fx = None;
        node.reach_size = [f32::NAN; 2];
        node.reach_stale = true;
        if kind == Kind::Text && (node.tstyle.ellipsis || node.tstyle.max_lines > 0) {
            node.flags |= FLAG_ELLIPSIS;
            self.ellipsis.push(idx);
        }
        let id = NodeId { idx, gen: node.gen };
        // A new node needs layout and paint like any change.
        self.mark(idx, DIRTY_LAYOUT | DIRTY_PAINT);
        id
    }

    /// Creates a box node with `style` (not yet attached).
    pub fn create_box(&mut self, style: Style) -> NodeId {
        self.alloc(Kind::Box, style, TextStyle::default(), String::new())
    }

    /// Creates a text node with the given content and style (not yet attached).
    pub fn create_text(&mut self, text: String, tstyle: TextStyle) -> NodeId {
        self.alloc(Kind::Text, Style::default(), tstyle, text)
    }

    /// An image (decoded from `src`) or a canvas node.
    pub fn create_image(&mut self, style: Style, data: ImageData) -> NodeId {
        let loads = data.state == State::Loading;
        if data.source == Source::File && !data.src.is_empty() {
            *self.image_users.entry(data.src.clone()).or_default() += 1;
        }
        let id = self.alloc(Kind::Image, style, TextStyle::default(), String::new());
        let idx = id.idx;
        self.nodes[idx as usize].ext_mut().image = Some(data);
        if loads {
            self.image_requests.push(idx);
        }
        id
    }

    fn acquire_src(&mut self, src: &str) {
        if !src.is_empty() {
            *self.image_users.entry(src.to_owned()).or_default() += 1;
        }
    }

    /// One node stopped using `src`; the last one frees the texture.
    fn release_src(&mut self, src: String) {
        if src.is_empty() {
            return;
        }
        let Some(n) = self.image_users.get_mut(&src) else { return };
        *n -= 1;
        if *n == 0 {
            self.image_users.remove(&src);
            self.image_releases.push(Release::Src(src));
        }
    }

    /// The `src` of a live image node.
    pub(crate) fn image_src(&self, id: NodeId) -> Option<String> {
        if !self.live(id) {
            return None;
        }
        let img = self.nodes[id.idx as usize].ext()?.image.as_ref()?;
        (img.source == Source::File).then(|| img.src.clone())
    }

    /// Pending canvas pixels, the canvas size and the texture they replace.
    pub(crate) fn canvas_take(&mut self, id: NodeId) -> Option<crate::media::CanvasTake> {
        let img = self.nodes[id.idx as usize].ext.as_mut()?.image.as_mut()?;
        let px = img.pixels.take()?;
        Some((px, img.size, img.id.take()))
    }

    pub(crate) fn canvas_uploaded(&mut self, id: NodeId, tex: Option<vexart_core::ImageId>) {
        if let Some(img) = self.nodes[id.idx as usize].ext.as_mut().and_then(|e| e.image.as_mut()) {
            img.id = tex;
            img.rev = img.rev.wrapping_add(1);
        }
        self.mark(id.idx, DIRTY_PAINT);
    }

    /// Nodes (live) currently using the file `src`.
    pub fn image_users(&self, src: &str) -> u32 {
        self.image_users.get(src).copied().unwrap_or(0)
    }

    /// The node in slot `idx`, if it is alive.
    pub(crate) fn live_slot(&self, idx: u32) -> Option<NodeId> {
        self.nodes.get(idx as usize).filter(|n| n.alive).map(|n| NodeId { idx, gen: n.gen })
    }

    /// A decode finished (or failed): record the natural size and texture of an image node.
    pub(crate) fn image_loaded(&mut self, id: NodeId, size: Option<[u32; 2]>, texture: Option<vexart_core::ImageId>) {
        if !self.live(id) {
            return;
        }
        let idx = id.idx;
        if let Some(img) = self.nodes[idx as usize].ext.as_mut().and_then(|e| e.image.as_mut()) {
            match size {
                Some(s) => {
                    img.state = State::Ready;
                    img.size = s;
                    img.id = texture;
                    img.rev = img.rev.wrapping_add(1);
                }
                None => img.state = State::Failed,
            }
        }
        let taffy = self.nodes[idx as usize].taffy;
        self.taffy.mark_dirty(taffy).expect("taffy mark_dirty");
        self.mark(idx, DIRTY_LAYOUT | DIRTY_PAINT);
    }

    /// Make every image node showing the file `src` display the texture `tex` (the next frame
    /// of an animation): a paint change only, the size does not change.
    pub(crate) fn show_image_frame(&mut self, src: &str, tex: Option<vexart_core::ImageId>) {
        let hits: Vec<u32> = (0..self.nodes.len() as u32)
            .filter(|&i| {
                let n = &self.nodes[i as usize];
                n.alive && n.ext.as_ref().and_then(|e| e.image.as_ref()).is_some_and(|d| d.source == Source::File && d.src == src && d.state == State::Ready)
            })
            .collect();
        for idx in hits {
            if let Some(img) = self.nodes[idx as usize].ext.as_mut().and_then(|e| e.image.as_mut()) {
                img.id = tex;
                img.rev = img.rev.wrapping_add(1);
            }
            self.mark(idx, DIRTY_PAINT);
        }
    }

    /// A text node that also carries box properties (`hidden`, `abs`).
    pub fn create_text_with(&mut self, text: String, tstyle: TextStyle, style: Style) -> NodeId {
        self.alloc(Kind::Text, style, tstyle, text)
    }

    pub(crate) fn live(&self, id: NodeId) -> bool {
        self.nodes.get(id.idx as usize).is_some_and(|n| n.alive && n.gen == id.gen)
    }

    pub(crate) fn id_of(&self, idx: u32) -> NodeId {
        NodeId { idx, gen: self.nodes[idx as usize].gen }
    }

    /// Makes `id` the root of the tree.
    pub fn set_root(&mut self, id: NodeId) {
        self.root = id.idx;
        self.layout_dirty = true;
        self.paint_dirty = true;
    }

    /// The root node, if one is set.
    pub fn root(&self) -> Option<NodeId> {
        self.nodes.get(self.root as usize).map(|n| NodeId { idx: self.root, gen: n.gen })
    }

    /// The parent of `id`, if it has one.
    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        let n = self.node(id)?;
        (n.parent != NONE).then(|| self.id_of(n.parent))
    }

    /// Append `child` (which must have no parent) to `parent`.
    pub fn append(&mut self, parent: NodeId, child: NodeId) {
        let at = self.nodes[parent.idx as usize].children.len();
        self.insert_at(parent, child, at);
    }

    /// Insert `child` (which must have no parent) into `parent` at child index `at`.
    pub fn insert_at(&mut self, parent: NodeId, child: NodeId, at: usize) {
        assert!(self.live(parent) && self.live(child), "append of a stale handle");
        assert_eq!(self.nodes[child.idx as usize].parent, NONE, "child already has a parent");
        let at = at.min(self.nodes[parent.idx as usize].children.len());
        self.nodes[child.idx as usize].parent = parent.idx;
        self.nodes[parent.idx as usize].children.insert(at, child.idx);
        let (pt, ct) = (self.nodes[parent.idx as usize].taffy, self.nodes[child.idx as usize].taffy);
        self.taffy.insert_child_at_index(pt, at, ct).expect("taffy insert");
        self.resync_align(child.idx);
        {
            // A parent that sizes itself to its content fills its own parent when a child grows.
            let cs = &self.nodes[child.idx as usize].style;
            if (cs.width == Dim::Grow || cs.height == Dim::Grow) && self.nodes[parent.idx as usize].parent != NONE {
                self.resync_align(parent.idx);
            }
        }
        let (hidden, abs, z) = {
            let cs = &self.nodes[child.idx as usize].style;
            (cs.hidden, cs.abs.is_some(), cs.z)
        };
        if hidden || abs || z != 0 {
            self.nodes[parent.idx as usize].flags |= FLAG_IRREGULAR;
        }
        if z != 0 {
            self.nodes[parent.idx as usize].flags |= FLAG_ZORDER;
        }
        self.mark(parent.idx, DIRTY_LAYOUT | DIRTY_PAINT);
    }

    /// Reorder the children of `parent` to `order` (a permutation of its child ids).
    pub fn reorder(&mut self, parent: NodeId, order: &[NodeId]) {
        if !self.live(parent) {
            return;
        }
        let idx = parent.idx as usize;
        debug_assert_eq!(order.len(), self.nodes[idx].children.len());
        self.nodes[idx].children.clear();
        self.nodes[idx].children.extend(order.iter().map(|id| id.idx));
        let ids: Vec<TaffyId> = order.iter().map(|id| self.nodes[id.idx as usize].taffy).collect();
        let pt = self.nodes[idx].taffy;
        self.taffy.set_children(pt, &ids).expect("taffy set_children");
        self.mark(parent.idx, DIRTY_LAYOUT | DIRTY_PAINT);
    }

    /// The overlay layer, created and attached to the root on first use.
    pub fn ensure_overlay(&mut self) -> NodeId {
        if self.overlay == NONE {
            let id = self.create_box(Style {
                abs: Some([0.0, 0.0]),
                passthrough: true,
                width: Dim::Px(0.0),
                height: Dim::Px(0.0),
                ..Style::default()
            });
            self.overlay = id.idx;
        }
        let id = self.id_of(self.overlay);
        if self.nodes[self.overlay as usize].parent == NONE && self.root != NONE {
            let root = self.id_of(self.root);
            let (w, h) = (self.nodes[self.root as usize].style.width, self.nodes[self.root as usize].style.height);
            self.apply(id, Change::Width(w));
            self.apply(id, Change::Height(h));
            self.append(root, id);
        }
        id
    }

    /// Keep an existing overlay attached to the root and as large as it (call once the root exists).
    pub fn sync_overlay(&mut self) {
        if self.overlay != NONE {
            self.ensure_overlay();
            let id = self.id_of(self.overlay);
            let (w, h) = (self.nodes[self.root as usize].style.width, self.nodes[self.root as usize].style.height);
            self.apply(id, Change::Width(w));
            self.apply(id, Change::Height(h));
        }
    }

    /// Resolve the position of every portal against its anchor; returns whether one moved (the
    /// caller lays out again).
    pub fn place_portals(&mut self, frame: [f32; 2]) -> bool {
        let mut portals = std::mem::take(&mut self.portals);
        portals.retain(|(c, _)| self.live(*c));
        let mut moved = false;
        for (content, spec) in &portals {
            let anchor = match &spec.anchor {
                Anchor::Node(n) => self.abs_rect(*n),
                Anchor::Ref(c) => c.get().and_then(|n| self.abs_rect(n)),
                Anchor::Point(x, y) => Some([*x, *y, 0.0, 0.0]),
            };
            let Some(a) = anchor else { continue };
            let l = self.lay(content.idx);
            let pos = portal::place(spec, a, [l[2], l[3]], frame);
            let cur = self.nodes[content.idx as usize].style.abs;
            if cur != Some(pos) {
                moved |= self.apply(*content, Change::Position(Some(pos)));
            }
        }
        self.portals = portals;
        moved
    }

    /// Remove `id` and its whole subtree, returning the slots to the free list.
    pub fn remove(&mut self, id: NodeId) {
        if !self.live(id) {
            return;
        }
        let parent = self.nodes[id.idx as usize].parent;
        if parent != NONE {
            let pidx = parent as usize;
            self.nodes[pidx].children.retain(|&c| c != id.idx);
            let (pt, ct) = (self.nodes[pidx].taffy, self.nodes[id.idx as usize].taffy);
            let _ = self.taffy.remove_child(pt, ct);
            // taffy keeps, per container, the list of its absolute children from the last layout and
            // refreshes it only when the container runs the flex algorithm. A container that has just
            // lost its last child, or that is hidden, never does, so the list would keep naming a
            // removed node and the final rounding pass would read it. Start such a container's
            // layout state afresh so no dangling entry can survive.
            if self.taffy.hoisted_children(pt).is_ok_and(|h| h.contains(&ct)) {
                self.renew_layout_node(parent);
            }
            self.mark(parent, DIRTY_LAYOUT | DIRTY_PAINT);
        }
        let mut stack = std::mem::take(&mut self.stack);
        let mut orphans: Vec<NodeId> = Vec::new();
        stack.push(id.idx);
        while let Some(idx) = stack.pop() {
            let node = &mut self.nodes[idx as usize];
            if !self.motion.is_empty() {
                self.motion.remove(&NodeId { idx, gen: node.gen });
            }
            if !self.aux.is_empty() {
                self.aux.remove(&NodeId { idx, gen: node.gen });
            }
            stack.append(&mut node.children);
            node.alive = false;
            node.gen = node.gen.wrapping_add(1);
            node.dirty = 0;
            node.flags = 0;
            let image = node.ext.as_mut().and_then(|e| e.image.take());
            if let Some(content) = node.ext.as_ref().and_then(|e| e.portal) {
                orphans.push(content);
            }
            node.ext = None;
            node.text = String::new();
            let taffy = node.taffy;
            let _ = self.taffy.remove(taffy);
            self.free.push(idx);
            if let Some(img) = image {
                match (img.source, img.id) {
                    (Source::File, _) => self.release_src(img.src),
                    (Source::Canvas, Some(tex)) => self.image_releases.push(Release::Id(tex)),
                    (Source::Canvas, None) => {}
                }
            }
        }
        self.stack = stack;
        if self.root == id.idx {
            self.root = NONE;
        }
        // A portal's content lives elsewhere (in the overlay) and goes with its placeholder.
        for content in orphans {
            self.remove(content);
        }
    }

    /// Replace the taffy node of `idx` by an equivalent fresh one (same style, context, parent slot
    /// and children), dropping everything taffy remembered about the old node.
    fn renew_layout_node(&mut self, idx: u32) {
        let old = self.nodes[idx as usize].taffy;
        let style = self.taffy.style(old).expect("taffy style").clone();
        let kids = self.taffy.children(old).expect("taffy children");
        let new = self.taffy.new_leaf_with_context(style, idx).expect("taffy leaf");
        let parent = self.nodes[idx as usize].parent;
        if parent != NONE {
            let pt = self.nodes[parent as usize].taffy;
            let at = self.taffy.children(pt).expect("taffy children").iter().position(|c| *c == old);
            if let Some(at) = at {
                self.taffy.replace_child_at_index(pt, at, new).expect("taffy replace");
            }
        }
        let _ = self.taffy.remove(old);
        self.taffy.set_children(new, &kids).expect("taffy set_children");
        self.nodes[idx as usize].taffy = new;
    }

    pub(crate) fn mark(&mut self, idx: u32, bits: u8) {
        let node = &mut self.nodes[idx as usize];
        if node.dirty == 0 {
            self.dirty_nodes.push(idx);
        }
        node.dirty |= bits;
        self.paint_dirty = true;
        if bits & DIRTY_LAYOUT != 0 {
            self.layout_dirty = true;
        }
    }

    /// Forget every cached text measurement and lay out again (`clearTextCache`).
    pub(crate) fn reset_text_measures(&mut self) {
        for i in 0..self.nodes.len() {
            if !self.nodes[i].alive || self.nodes[i].kind != Kind::Text {
                continue;
            }
            self.nodes[i].tcache = TextCache::EMPTY;
            let taffy = self.nodes[i].taffy;
            self.taffy.mark_dirty(taffy).expect("taffy mark_dirty");
            self.mark(i as u32, DIRTY_LAYOUT | DIRTY_PAINT);
        }
    }

    /// Repaint the next frame even if no node changed.
    pub fn mark_all_paint(&mut self) {
        self.paint_dirty = true;
    }

    /// Apply one property change. Returns whether the stored value changed; an equal value
    /// marks nothing. A layout change re-styles the taffy node (which invalidates its cached
    /// layout and its ancestors'); a paint change marks only the frame for repaint.
    pub fn apply(&mut self, id: NodeId, change: Change) -> bool {
        if !self.live(id) {
            return false;
        }
        if let Change::BorderBetween(v) = change {
            let aux = self.aux.entry(id).or_default();
            let next = (v.width > 0.0).then_some(v);
            let changed = std::mem::replace(&mut aux.divider, next) != next;
            if *aux == Aux::default() {
                self.aux.remove(&id);
            }
            if changed {
                self.mark(id.idx, DIRTY_PAINT);
            }
            return changed;
        }
        let affects_layout = change.affects_layout();
        let is_box_change = matches!(change, Change::Hidden(_) | Change::Position(_) | Change::Width(_) | Change::Height(_) | Change::AlignSelf(_));
        let is_dir_change = matches!(change, Change::Direction(_));
        let idx = id.idx;
        let mut src_change: Option<(String, String)> = None;
        let node = &mut self.nodes[idx as usize];
        let changed = match change {
            Change::Width(v) => replace(&mut node.style.width, v),
            Change::Height(v) => replace(&mut node.style.height, v),
            Change::Gap(v) => replace(&mut node.style.gap, v),
            Change::Padding(v) => replace(&mut node.style.padding, v),
            Change::Grow(v) => replace(&mut node.style.grow, v),
            Change::Direction(v) => replace(&mut node.style.dir, v),
            Change::AlignItems(v) => replace(&mut node.style.align, v),
            Change::Justify(v) => replace(&mut node.style.justify, v),
            Change::Bg(v) => replace(&mut node.style.bg, v),
            Change::Radius(v) => replace(&mut node.style.radius, v),
            Change::Border(v) => replace(&mut node.style.border, v),
            Change::BorderSides(v) => replace(&mut node.style.border_sides, v),
            Change::BorderReserve(v) => replace(&mut node.style.border_reserve, v),
            Change::Margin(v) => replace(&mut node.style.margin, v),
            Change::Min(v) => replace(&mut node.style.min, v),
            Change::Max(v) => replace(&mut node.style.max, v),
            Change::Shrink(v) => replace(&mut node.style.shrink, v),
            Change::AlignSelf(v) => replace(&mut node.style.align_self, v),
            Change::Gradient(v) => fx_set(node, |f| &mut f.gradient, v),
            Change::Shadow(v) => fx_set(node, |f| &mut f.shadows, [v, None, None, None]),
            Change::Shadows(v) => fx_set(node, |f| &mut f.shadows, v),
            Change::Glow(v) => fx_set(node, |f| &mut f.glow, v),
            Change::Opacity(v) => replace(&mut node.style.opacity, v.clamp(0.0, 1.0)),
            Change::Transform(v) => fx_set(node, |f| &mut f.transform, v),
            Change::Filter(v) => fx_set(node, |f| &mut f.filter, v),
            Change::Backdrop(v) => fx_set(node, |f| &mut f.backdrop, v),
            Change::Passthrough(v) => replace(&mut node.style.passthrough, v),
            Change::Z(v) => {
                let changed = replace(&mut node.style.z, v);
                let parent = node.parent;
                if changed && v != 0 && parent != NONE {
                    self.nodes[parent as usize].flags |= FLAG_IRREGULAR | FLAG_ZORDER;
                }
                changed
            }
            Change::ImageSrc(v) => {
                let img = node.ext_mut().image.get_or_insert_with(|| ImageData::file(String::new(), Fit::Contain));
                if img.src == v {
                    false
                } else {
                    let old = std::mem::replace(&mut img.src, v.clone());
                    img.state = if v.is_empty() { State::Empty } else { State::Loading };
                    img.size = [0; 2];
                    img.id = None;
                    src_change = Some((old, v));
                    true
                }
            }
            Change::ImageFit(v) => {
                let img = node.ext_mut().image.get_or_insert_with(|| ImageData::file(String::new(), Fit::Contain));
                replace(&mut img.fit, v)
            }
            Change::CanvasPixels(v) => {
                let img = node.ext_mut().image.get_or_insert_with(|| ImageData::canvas(0, 0, Fit::Fill));
                img.pixels = Some(v.0);
                self.canvas_dirty.push(idx);
                true
            }
            Change::TextEllipsis(v) => {
                let changed = replace(&mut node.tstyle.ellipsis, v);
                node.tcache = TextCache::EMPTY;
                if v && node.flags & FLAG_ELLIPSIS == 0 {
                    node.flags |= FLAG_ELLIPSIS;
                    self.ellipsis.push(idx);
                }
                changed
            }
            Change::TextMaxLines(v) => {
                let changed = replace(&mut node.tstyle.max_lines, v);
                node.tcache = TextCache::EMPTY;
                if v > 0 && node.flags & FLAG_ELLIPSIS == 0 {
                    node.flags |= FLAG_ELLIPSIS;
                    self.ellipsis.push(idx);
                }
                changed
            }
            Change::Scrollbar(v) => replace(&mut node.style.scrollbar, v),
            Change::BorderBetween(_) => unreachable!("handled before the node is borrowed"),
            Change::TextColor(v) => replace(&mut node.tstyle.color, v),
            Change::TextAlign(v) => replace(&mut node.tstyle.align, v),
            Change::TextSize(v) => {
                let changed = replace(&mut node.tstyle.size, v);
                node.tcache = TextCache::EMPTY;
                changed
            }
            Change::TextWeight(v) => {
                let changed = replace(&mut node.tstyle.weight, v);
                node.tcache = TextCache::EMPTY;
                changed
            }
            Change::TextItalic(v) => {
                let changed = replace(&mut node.tstyle.italic, v);
                node.tcache = TextCache::EMPTY;
                changed
            }
            Change::TextNoWrap(v) => {
                use crate::style::WhiteSpace::*;
                let next = match (v, node.tstyle.white_space) {
                    (true, _) => NoWrap,
                    (false, NoWrap) => Normal,
                    (false, keep) => keep,
                };
                let changed = replace(&mut node.tstyle.white_space, next);
                node.tcache = TextCache::EMPTY;
                changed
            }
            Change::TextWhiteSpace(v) => {
                let changed = replace(&mut node.tstyle.white_space, v);
                node.tcache = TextCache::EMPTY;
                changed
            }
            Change::TextWordBreak(v) => {
                let changed = replace(&mut node.tstyle.word_break, v);
                node.tcache = TextCache::EMPTY;
                changed
            }
            Change::TextLineHeight(v) => {
                let changed = replace(&mut node.tstyle.line_height, v);
                node.tcache = TextCache::EMPTY;
                changed
            }
            Change::Text(v) => {
                if node.text == v {
                    false
                } else {
                    node.text = v;
                    node.tcache = TextCache::EMPTY;
                    true
                }
            }
            Change::Overflow(v) => replace(&mut node.style.overflow, v),
            Change::Hidden(v) => {
                let changed = replace(&mut node.style.hidden, v);
                if changed && v {
                    let parent = node.parent;
                    if parent != NONE {
                        self.nodes[parent as usize].flags |= FLAG_IRREGULAR;
                    }
                }
                changed
            }
            Change::Position(v) => {
                let changed = replace(&mut node.style.abs, v);
                if changed && v.is_some() {
                    let parent = node.parent;
                    if parent != NONE {
                        self.nodes[parent as usize].flags |= FLAG_IRREGULAR;
                    }
                }
                changed
            }
            Change::Scroll(v) => replace(&mut node.ext_mut().scroll, v),
        };
        if !changed {
            return false;
        }
        if let Some((old, new)) = src_change {
            self.release_src(old);
            if !new.is_empty() {
                self.acquire_src(&new);
                self.image_requests.push(idx);
            }
        }
        if affects_layout {
            let node = &self.nodes[idx as usize];
            let taffy = node.taffy;
            if node.kind != Kind::Text {
                let mut style = to_taffy(&node.style, node.ext.as_deref());
                self.adapt_to_parent(idx, &mut style);
                self.taffy.set_style(taffy, style).expect("taffy set_style");
                if is_dir_change {
                    self.resync_children_align(idx);
                }
            } else if is_box_change {
                let mut style = text_to_taffy(&node.style);
                self.adapt_to_parent(idx, &mut style);
                self.taffy.set_style(taffy, style).expect("taffy set_style");
            } else {
                // Text content/size changed: only the measure result is stale.
                self.taffy.mark_dirty(taffy).expect("taffy mark_dirty");
            }
            self.mark(idx, DIRTY_LAYOUT | DIRTY_PAINT);
        } else {
            self.mark(idx, DIRTY_PAINT);
        }
        true
    }

    /// Re-derive the layout style of `id` after its extension data (grid) was set.
    pub(crate) fn refresh_layout_style(&mut self, id: NodeId) {
        let node = &self.nodes[id.idx as usize];
        let mut style = to_taffy(&node.style, node.ext.as_deref());
        self.adapt_to_parent(id.idx, &mut style);
        let taffy = node.taffy;
        self.taffy.set_style(taffy, style).expect("taffy set_style");
        self.mark(id.idx, DIRTY_LAYOUT | DIRTY_PAINT);
    }

    /// Adjust the layout style of `idx` to the parent it sits in. The TypeScript engine lays a
    /// column box with an automatic width out as a block: it fills a column parent whatever the
    /// parent's alignment, while rows, text and images keep to their content; and `"grow"` means
    /// flex-grow along the parent's main axis but stretch across it. An explicit `align_self`
    /// always wins.
    fn adapt_to_parent(&self, idx: u32, style: &mut taffy::Style) {
        let node = &self.nodes[idx as usize];
        if node.parent == NONE {
            return;
        }
        let parent = self.nodes[node.parent as usize].style.dir;
        let (w, h) = (node.style.width, node.style.height);
        let boxed = node.kind == Kind::Box && node.style.abs.is_none();
        // A box that spreads its children along its own main axis (end, centre, space-*) is laid
        // out by the TypeScript engine as if it filled the parent's width: its children sit where
        // that fill would put them. Filling is the faithful reading of that.
        let spreads = node.style.justify != Justify::Start;
        // ... and so does one whose own children grow along its main axis.
        let grows = |dim: fn(&Style) -> Dim| node.children.iter().any(|&c| dim(&self.nodes[c as usize].style) == Dim::Grow);
        let fills_by_child = boxed && node.kind == Kind::Box && grows(if node.style.dir == Dir::Row { |s| s.width } else { |s| s.height });
        let (cross, main) = match parent {
            Dir::Column => (w == Dim::Grow || (boxed && w == Dim::Auto && (node.style.dir == Dir::Column || spreads || fills_by_child)), h == Dim::Grow),
            Dir::Row => (h == Dim::Grow || (boxed && h == Dim::Auto && node.style.dir == Dir::Column && (spreads || fills_by_child)), w == Dim::Grow),
        };
        if cross && style.align_self.is_none() {
            style.align_self = Some(taffy::AlignSelf::STRETCH);
        }
        if main {
            style.flex_grow = style.flex_grow.max(1.0);
            style.flex_shrink = style.flex_shrink.max(1.0);
            // `grow` shares the free space like `flex: 1`: from a zero basis, so siblings that
            // grow end up equal whatever their content.
            if style.flex_basis == taffy::Dimension::auto() {
                style.flex_basis = taffy::Dimension::length(0.0);
            }
        }
        // Sized to its content across a column, a box never grows past its parent (the fit-content
        // clamp of the TypeScript engine: the row of cards wraps its text instead of overflowing).
        if parent == Dir::Column && w == Dim::Auto && !cross && node.style.abs.is_none() && style.max_size.width == taffy::LengthPercentageAuto::auto() {
            style.max_size.width = taffy::LengthPercentageAuto::percent(1.0);
        }
        // A box that sizes itself to its content (no width / height on the parent's main axis)
        // gives way when its siblings do not fit, down to its minimum content; one with a size of
        // its own keeps it. This is what makes two cards in a row share the row.
        let along = if parent == Dir::Row { w } else { h };
        if node.kind == Kind::Box && along == Dim::Auto && node.style.shrink.is_none() && node.style.abs.is_none() {
            style.flex_shrink = style.flex_shrink.max(1.0);
        }
    }

    /// Re-derive the layout style of every child of `idx` (its direction changed).
    fn resync_children_align(&mut self, idx: u32) {
        for i in 0..self.nodes[idx as usize].children.len() {
            self.resync_align(self.nodes[idx as usize].children[i]);
        }
    }

    /// Re-derive the layout style of `idx` after it was attached to a parent.
    fn resync_align(&mut self, idx: u32) {
        let node = &self.nodes[idx as usize];
        let taffy = node.taffy;
        let mut want = if node.kind == Kind::Text { text_to_taffy(&node.style) } else { to_taffy(&node.style, node.ext.as_deref()) };
        self.adapt_to_parent(idx, &mut want);
        if self.taffy.style(taffy).expect("taffy style") != &want {
            self.taffy.set_style(taffy, want).expect("taffy set_style");
        }
    }

    /// Whether the next frame needs a layout pass.
    pub fn needs_layout(&self) -> bool {
        self.layout_dirty
    }

    /// Whether the next frame needs repainting.
    pub fn needs_paint(&self) -> bool {
        self.paint_dirty
    }

    /// Nodes marked dirty since the last `finish_frame`, with their dirty bits.
    pub fn dirty(&self) -> impl Iterator<Item = (NodeId, u8)> + '_ {
        self.dirty_nodes.iter().map(|&i| (NodeId { idx: i, gen: self.nodes[i as usize].gen }, self.nodes[i as usize].dirty))
    }

    /// Dirty bits (`DIRTY_*`) of `id`; 0 if the handle is stale.
    pub fn dirty_bits(&self, id: NodeId) -> u8 {
        if self.live(id) { self.nodes[id.idx as usize].dirty } else { 0 }
    }

    /// The node `id` refers to, or `None` for a stale handle.
    pub fn node(&self, id: NodeId) -> Option<&Node> {
        self.live(id).then(|| &self.nodes[id.idx as usize])
    }

    /// Mutable access to the node `id` refers to, or `None` for a stale handle.
    pub fn node_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        if self.live(id) { Some(&mut self.nodes[id.idx as usize]) } else { None }
    }

    pub(crate) fn slot(&self, id: NodeId) -> u32 {
        id.idx
    }

    /// Live nodes.
    pub fn len(&self) -> usize {
        self.nodes.len() - self.free.len()
    }

    /// Whether the tree has no live nodes.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Nodes of the taffy layout tree (equals `len()` when nothing leaks).
    pub fn layout_node_count(&self) -> usize {
        self.taffy.total_node_count()
    }

    /// Clear every dirty flag (after the frame consumed them). Keeps the allocations.
    pub fn finish_frame(&mut self) {
        for &idx in &self.dirty_nodes {
            self.nodes[idx as usize].dirty = 0;
        }
        self.dirty_nodes.clear();
        self.layout_dirty = false;
        self.paint_dirty = false;
    }

    /// Run taffy over the tree if anything layout-relevant changed. `measure` returns the
    /// content size of a text node given the known/available size.
    pub fn compute_layout(
        &mut self,
        width: f32,
        height: f32,
        measure: &mut MeasureFn<'_>,
    ) -> bool {
        if !self.layout_dirty || self.root == NONE {
            return false;
        }
        let root = self.nodes[self.root as usize].taffy;
        let Self { nodes, taffy, families, .. } = self;
        taffy
            .compute_layout_with_measure(
                root,
                taffy::Size { width: AvailableSpace::Definite(width), height: AvailableSpace::Definite(height) },
                |inputs, _id, ctx, style| {
                    taffy::compute_leaf_layout(inputs, style, |_, _| 0.0, |known, avail| {
                        if let (Some(w), Some(h)) = (known.width, known.height) {
                            return taffy::Size { width: w, height: h };
                        }
                        match ctx {
                            Some(idx) if nodes[*idx as usize].kind == Kind::Text => {
                                // The engine asserts on non-finite sizes: a measure of a NaN text size
                                // or a NaN wrap width must come out as an empty box.
                                let m = measure(&mut nodes[*idx as usize], families, known, avail);
                                taffy::Size { width: nz(m.width), height: nz(m.height) }
                            }
                            Some(idx) if nodes[*idx as usize].kind == Kind::Image => image_size(&nodes[*idx as usize], known),
                            _ => taffy::Size::ZERO,
                        }
                    })
                },
            )
            .expect("taffy layout");
        self.round_pass();
        self.reach_dirty = true;
        true
    }

    /// Snap the layout to whole pixels the way the TypeScript engine (Flexily, Yoga-compatible)
    /// does: a node's position relative to its parent is rounded on its own, except for text
    /// leaves, which are floored (Yoga floors the position of measured leaves, so a label
    /// centred in an odd-sized box sits one pixel higher, not lower); its size is the difference
    /// of its rounded absolute edges, so neighbours share exact boundaries.
    ///
    /// Incremental: a node is visited when its parent was visited and either it is on the path
    /// from a node marked for layout to the root (`on_path`) or its unrounded absolute box
    /// differs from the one last seen. A node that kept its box keeps its subtree's layout (a
    /// layout depends on the box and on the dirty nodes below, which are on the path), so a
    /// one-leaf change costs the children of the nodes on its path, not the whole tree.
    fn round_pass(&mut self) {
        for i in 0..self.dirty_nodes.len() {
            let mut cur = self.dirty_nodes[i];
            if self.nodes[cur as usize].dirty & DIRTY_LAYOUT == 0 {
                continue;
            }
            while cur != NONE {
                self.nodes[cur as usize].on_path = true;
                cur = self.nodes[cur as usize].parent;
            }
        }
        let mut work = std::mem::take(&mut self.round_stack);
        work.clear();
        work.push((self.root, 0.0f32, 0.0f32));
        while let Some((idx, ax, ay)) = work.pop() {
            let node = &self.nodes[idx as usize];
            let l = self.taffy.layout(node.taffy).expect("layout");
            let (x, y) = (ax + l.location.x, ay + l.location.y);
            let ab = [x, y, l.size.width, l.size.height];
            let descend = idx == self.root || node.on_path || node.ab != ab;
            let snap: fn(f32) -> f32 = if node.kind == Kind::Text { f32::floor } else { f32::round };
            let rl = [snap(l.location.x), snap(l.location.y), (x + l.size.width).round() - x.round(), (y + l.size.height).round() - y.round()];
            let node = &mut self.nodes[idx as usize];
            node.rl = rl;
            node.ab = ab;
            node.on_path = false;
            if descend {
                for &c in &self.nodes[idx as usize].children {
                    work.push((c, x, y));
                }
            }
        }
        self.round_stack = work;
    }

    /// Layout of a node relative to its parent: `(x, y, w, h)`.
    pub fn rect(&self, id: NodeId) -> Option<[f32; 4]> {
        Some(self.node(id)?.rl)
    }

    /// Layout rectangle of the slot `idx`, relative to its parent.
    #[inline]
    pub(crate) fn lay(&self, idx: u32) -> [f32; 4] {
        self.nodes[idx as usize].rl
    }

    /// Absolute rectangle of a node in target pixels, with the scroll offsets of its
    /// ancestors applied.
    pub fn abs_rect(&self, id: NodeId) -> Option<[f32; 4]> {
        if !self.live(id) {
            return None;
        }
        let mut r = self.lay(id.idx);
        let mut cur = self.nodes[id.idx as usize].parent;
        while cur != NONE {
            let p = self.lay(cur);
            let s = self.nodes[cur as usize].scroll();
            let max = self.scroll_max(cur);
            r[0] += p[0] - s[0].clamp(0.0, max[0]);
            r[1] += p[1] - s[1].clamp(0.0, max[1]);
            cur = self.nodes[cur as usize].parent;
        }
        Some(r)
    }

    /// The children of `id` in tree order (empty for a stale handle).
    pub fn children(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        let list: &[u32] = self.node(id).map_or(&[], |n| n.children.as_slice());
        list.iter().map(|&i| NodeId { idx: i, gen: self.nodes[i as usize].gen })
    }

    /// Largest scroll offsets of the slot `idx` (zero on an axis that does not scroll).
    /// How far a box can scroll on each axis.
    pub fn scroll_max_of(&self, id: NodeId) -> [f32; 2] {
        if self.live(id) { self.scroll_max(id.idx) } else { [0.0; 2] }
    }

    pub(crate) fn scroll_max(&self, idx: u32) -> [f32; 2] {
        let node = &self.nodes[idx as usize];
        if !node.clips() {
            return [0.0; 2];
        }
        let Ok(l) = self.taffy.layout(node.taffy) else { return [0.0; 2] };
        let sc = node.scrolls();
        [
            if sc[0] { l.scroll_width() } else { 0.0 },
            if sc[1] { l.scroll_height() } else { 0.0 },
        ]
    }

    /// The clamped scroll offsets in effect for the slot `idx`.
    pub(crate) fn scroll_eff(&self, idx: u32) -> [f32; 2] {
        let node = &self.nodes[idx as usize];
        let s = node.scroll();
        if s == [0.0; 2] {
            return s;
        }
        let max = self.scroll_max(idx);
        [s[0].clamp(0.0, max[0]), s[1].clamp(0.0, max[1])]
    }

    /// Scroll by `(dx, dy)` pixels; returns whether the offset changed.
    pub fn scroll_by(&mut self, id: NodeId, dx: f32, dy: f32) -> bool {
        if !self.live(id) {
            return false;
        }
        let cur = self.scroll_eff(id.idx);
        let max = self.scroll_max(id.idx);
        let next = [(cur[0] + dx).clamp(0.0, max[0]), (cur[1] + dy).clamp(0.0, max[1])];
        self.apply(id, Change::Scroll(next))
    }

    /// The scroll offset `[x, y]` of `id` in pixels, clamped to the scrollable range.
    pub fn scroll_offset(&self, id: NodeId) -> [f32; 2] {
        if self.live(id) { self.scroll_eff(id.idx) } else { [0.0; 2] }
    }

    /// Whether the node is a scroll container that can move further along `(dx, dy)`.
    pub fn can_scroll(&self, id: NodeId, dx: f32, dy: f32) -> bool {
        if !self.live(id) {
            return false;
        }
        let (cur, max) = (self.scroll_eff(id.idx), self.scroll_max(id.idx));
        (dy > 0.0 && cur[1] < max[1]) || (dy < 0.0 && cur[1] > 0.0) || (dx > 0.0 && cur[0] < max[0]) || (dx < 0.0 && cur[0] > 0.0)
    }

    /// Scroll the ancestors of `id` so that the node is inside their viewports.
    pub fn scroll_into_view(&mut self, id: NodeId) {
        self.scroll_into_view_padded(id, 0.0);
    }

    /// Like `scroll_into_view`, keeping `pad` pixels between the node and the viewport edge.
    pub fn scroll_into_view_padded(&mut self, id: NodeId, pad: f32) {
        if !self.live(id) {
            return;
        }
        let mut size = self.lay(id.idx);
        size[0] -= pad;
        size[1] -= pad;
        size[2] += 2.0 * pad;
        size[3] += 2.0 * pad;
        // Position of the node in the content coordinates of the ancestor being looked at.
        let (mut x, mut y) = (size[0], size[1]);
        let mut cur = self.nodes[id.idx as usize].parent;
        while cur != NONE {
            let node = &self.nodes[cur as usize];
            if node.clips() {
                let l = self.lay(cur);
                let max = self.scroll_max(cur);
                let s = self.scroll_eff(cur);
                let mut next = s;
                for (axis, (pos, len, view)) in [(x, size[2], l[2]), (y, size[3], l[3])].into_iter().enumerate() {
                    if max[axis] > 0.0 {
                        if pos < s[axis] {
                            next[axis] = pos;
                        } else if pos + len > s[axis] + view {
                            next[axis] = pos + len - view;
                        }
                        next[axis] = next[axis].clamp(0.0, max[axis]);
                    }
                }
                if next != s {
                    let cid = self.id_of(cur);
                    self.apply(cid, Change::Scroll(next));
                }
                // Continue outwards from the viewport's own position.
                x = l[0] + x - next[0];
                y = l[1] + y - next[1];
            } else {
                let l = self.lay(cur);
                x += l[0];
                y += l[1];
            }
            cur = self.nodes[cur as usize].parent;
        }
    }

    /// Children of the slot `idx` whose extent along the main axis may intersect `[lo, hi]`
    /// (in the node's content coordinates). Binary search over the monotonic child
    /// positions for long lists; every child otherwise.
    pub(crate) fn child_range(&self, idx: u32, lo: f32, hi: f32) -> Range<usize> {
        let node = &self.nodes[idx as usize];
        let n = node.children.len();
        if n < 24 || node.flags & FLAG_IRREGULAR != 0 {
            return 0..n;
        }
        let col = node.style.dir == Dir::Column;
        let span = |i: usize| {
            let l = self.lay(node.children[i]);
            if col { (l[1], l[3]) } else { (l[0], l[2]) }
        };
        // First child whose end is past `lo`.
        let (mut a, mut b) = (0, n);
        while a < b {
            let m = (a + b) / 2;
            let (p, s) = span(m);
            if p + s <= lo { a = m + 1 } else { b = m }
        }
        let start = a;
        // First child (from `start`) that begins at or after `hi`.
        let (mut a, mut b) = (start, n);
        while a < b {
            let m = (a + b) / 2;
            if span(m).0 < hi { a = m + 1 } else { b = m }
        }
        start..a
    }

    /// The union of the (visible) children's boxes, relative to the node's own top-left.
    pub(crate) fn content_extent(&self, idx: u32) -> [f32; 4] {
        let node = &self.nodes[idx as usize];
        let mut r = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for &c in &node.children {
            if self.nodes[c as usize].style.hidden {
                continue;
            }
            let l = self.lay(c);
            r = [r[0].min(l[0]), r[1].min(l[1]), r[2].max(l[0] + l[2]), r[3].max(l[1] + l[3])];
        }
        if r[0] > r[2] { [0.0; 4] } else { r }
    }

    /// Character index along the single-line text descendants of `row` nearest to frame x `x`
    /// (see `events::Probe::char_index`): finds the text node under `x`, then the prefix whose
    /// measured width is closest.
    pub fn char_index_in(&self, row: NodeId, x: f32, measure: &mut TextMeasure) -> Option<usize> {
        let mut texts = Vec::new();
        let mut stack = vec![row];
        while let Some(id) = stack.pop() {
            let n = self.node(id)?;
            if !n.text.is_empty() && !n.style.hidden {
                texts.push(id);
            }
            let kids: Vec<NodeId> = self.children(id).collect();
            stack.extend(kids.into_iter().rev());
        }
        let mut offset = 0usize;
        for (k, &id) in texts.iter().enumerate() {
            let r = self.abs_rect(id)?;
            let node = self.node(id)?;
            let n = node.text.chars().count();
            let last = k + 1 == texts.len();
            if x > r[0] + r[2] && !last {
                offset += n;
                continue;
            }
            if x <= r[0] {
                return Some(offset);
            }
            let dx = x - r[0];
            // Smallest prefix whose width reaches dx, then the nearer of it and its predecessor.
            let ends: Vec<usize> = node.text.char_indices().map(|(i, _)| i).skip(1).chain(std::iter::once(node.text.len())).collect();
            let (mut lo, mut hi) = (0usize, n);
            while lo < hi {
                let mid = (lo + hi) / 2;
                let w = measure(node, &self.families, &node.text[..ends[mid]], None).0;
                if w >= dx {
                    hi = mid;
                } else {
                    lo = mid + 1;
                }
            }
            // `lo` is the 0-based char whose end reaches dx (n when none): the caret goes to its
            // start or its end, whichever is nearer.
            if lo >= n {
                return Some(offset + n);
            }
            let end_w = measure(node, &self.families, &node.text[..ends[lo]], None).0;
            let start_w = if lo == 0 { 0.0 } else { measure(node, &self.families, &node.text[..ends[lo - 1]], None).0 };
            return Some(offset + if dx - start_w < end_w - dx { lo } else { lo + 1 });
        }
        Some(offset)
    }

    /// Recompute the truncated text of every `ellipsis` / `max_lines` text node whose width
    /// changed (after a layout pass). `measure(node, families, text, wrap)` is the `(width,
    /// height)` of `text` in the node's font on one line (`wrap` `None`) or wrapped at `wrap`.
    pub fn resolve_ellipsis(&mut self, measure: &mut TextMeasure) {
        let mut list = std::mem::take(&mut self.ellipsis);
        list.sort_unstable();
        list.dedup();
        let mut scratch = String::new();
        list.retain(|&idx| {
            let node = &self.nodes[idx as usize];
            if !node.alive || node.flags & FLAG_ELLIPSIS == 0 {
                return false;
            }
            let lines = node.tstyle.max_lines;
            if !node.tstyle.ellipsis && lines == 0 {
                self.nodes[idx as usize].flags &= !FLAG_ELLIPSIS;
                if let Some(e) = self.nodes[idx as usize].ext.as_mut() {
                    e.ellipsized = None;
                }
                return false;
            }
            let width = self.lay(idx)[2];
            let node = &self.nodes[idx as usize];
            if node.tcache.ell_for == width || node.tcache.nat_w.is_nan() {
                return true;
            }
            // One line (`ellipsis`, or a single-line clamp) compares widths; several lines compare
            // the wrapped height with the clamp.
            let wrap = (!node.tstyle.ellipsis && lines > 1).then_some(width);
            let cap = f32::from(lines.max(1)) * node.tstyle.line_px();
            let fits = match wrap {
                None => node.tcache.nat_w <= width + 0.5,
                Some(w) => node.tcache.nat_w <= w + 0.5 || measure(node, &self.families, &node.text, Some(w)).1 <= cap + 0.5,
            };
            let mut cut = None;
            if !fits {
                // Longest prefix (in chars) that, with the ellipsis, still fits.
                let ends: Vec<usize> = node.text.char_indices().map(|(i, _)| i).skip(1).chain(std::iter::once(node.text.len())).collect();
                let (mut lo, mut hi) = (0usize, ends.len());
                while lo < hi {
                    let mid = (lo + hi).div_ceil(2);
                    scratch.clear();
                    scratch.push_str(&node.text[..ends[mid - 1]]);
                    scratch.push('\u{2026}');
                    let (w, h) = measure(node, &self.families, &scratch, wrap);
                    let ok = if wrap.is_some() { h <= cap + 0.5 } else { w <= width };
                    if ok {
                        lo = mid;
                    } else {
                        hi = mid - 1;
                    }
                }
                let keep = if lo == 0 { 0 } else { ends[lo - 1] };
                let mut out = node.text[..keep].trim_end().to_owned();
                out.push('\u{2026}');
                cut = Some(out);
            }
            let node = &mut self.nodes[idx as usize];
            node.tcache.ell_for = width;
            let changed = node.ext().and_then(|e| e.ellipsized.as_ref()) != cut.as_ref();
            if changed || node.ext.is_some() {
                node.ext_mut().ellipsized = cut;
            }
            if changed {
                self.mark(idx, DIRTY_PAINT);
            }
            true
        });
        self.ellipsis = list;
    }

    /// Bring `reach` up to date after a layout pass. A node reaches its own box plus whatever
    /// its children reach; a clipping node reaches only its own box.
    ///
    /// Incremental: a node's reach is a function of its own size and of its children's
    /// positions and reaches, so it is recomputed only when it is on the path from a node
    /// marked for layout this frame up to the root (`reach_stale`), or when its size is not the
    /// one it was computed for. Everything else returns its stored value, so a one-leaf change
    /// costs the children of the nodes on that path rather than the whole tree.
    pub fn update_reach(&mut self) {
        if !self.reach_dirty || self.root == NONE {
            return;
        }
        self.reach_dirty = false;
        for i in 0..self.dirty_nodes.len() {
            let mut cur = self.dirty_nodes[i];
            if self.nodes[cur as usize].dirty & DIRTY_LAYOUT == 0 {
                continue;
            }
            // No early exit at an already stale node: a hidden subtree keeps its stale flag
            // while its ancestors are recomputed and cleared.
            while cur != NONE {
                self.nodes[cur as usize].reach_stale = true;
                cur = self.nodes[cur as usize].parent;
            }
        }
        self.reach_of(self.root);
    }

    fn reach_of(&mut self, idx: u32) -> [f32; 4] {
        let l = self.lay(idx);
        let node = &self.nodes[idx as usize];
        if !node.reach_stale && node.reach_size == [l[2], l[3]] {
            return node.reach;
        }
        let mut r = [0.0, 0.0, l[2], l[3]];
        if node.kind == Kind::Box && !node.children.is_empty() {
            let clips = node.clips();
            let n = node.children.len();
            for i in 0..n {
                let c = self.nodes[idx as usize].children[i];
                if self.nodes[c as usize].style.hidden {
                    continue;
                }
                let cr = self.reach_of(c);
                if !clips {
                    let cl = self.lay(c);
                    r[0] = r[0].min(cl[0] + cr[0]);
                    r[1] = r[1].min(cl[1] + cr[1]);
                    r[2] = r[2].max(cl[0] + cr[2]);
                    r[3] = r[3].max(cl[1] + cr[3]);
                }
            }
        }
        let node = &mut self.nodes[idx as usize];
        node.reach = r;
        node.reach_size = [l[2], l[3]];
        node.reach_stale = false;
        r
    }

    /// The deepest node under the pixel `(px, py)`; later (and higher `z`) siblings win. A node
    /// is entered when the point is inside the box *or* inside what its children reach, so
    /// content overflowing its parent can be hit; a clipping node confines its children to its
    /// own box.
    pub fn hit_test(&self, px: f32, py: f32) -> Option<NodeId> {
        if self.root == NONE {
            return None;
        }
        self.hit(self.root, 0.0, 0.0, px, py).map(|i| self.id_of(i))
    }

    fn hit(&self, idx: u32, ox: f32, oy: f32, px: f32, py: f32) -> Option<u32> {
        let node = &self.nodes[idx as usize];
        if node.style.hidden {
            return None;
        }
        let l = self.lay(idx);
        let (x, y) = (ox + l[0], oy + l[1]);
        // A transformed box is hit where it is drawn: map the pointer back through the inverse.
        let (px, py) = match node.fx().transform.filter(|t| !t.is_identity()) {
            Some(t) => {
                let (cx, cy) = (x + l[2] * t.origin[0], y + l[3] * t.origin[1]);
                let (sin, cos) = t.rotate.to_radians().sin_cos();
                let (ux, uy) = (px - cx - t.translate[0], py - cy - t.translate[1]);
                let (rx, ry) = (ux * cos + uy * sin, -ux * sin + uy * cos);
                if t.scale[0] == 0.0 || t.scale[1] == 0.0 {
                    return None;
                }
                let (sx, sy) = (rx / t.scale[0], ry / t.scale[1]);
                let (kx, ky) = (t.skew[0].to_radians().tan(), t.skew[1].to_radians().tan());
                let det = 1.0 - kx * ky;
                if det.abs() < 1e-6 {
                    return None;
                }
                (cx + (sx - kx * sy) / det, cy + (sy - ky * sx) / det)
            }
            None => (px, py),
        };
        let reach = node.reach;
        if px < x + reach[0] || py < y + reach[1] || px >= x + reach[2] || py >= y + reach[3] {
            return None;
        }
        let inside = px >= x && py >= y && px < x + l[2] && py < y + l[3];
        if node.kind == Kind::Box && !node.children.is_empty() && (inside || !node.clips()) {
            let s = self.scroll_eff(idx);
            let (cx, cy) = (x - s[0], y - s[1]);
            if node.flags & FLAG_ZORDER != 0 {
                let mut order: Vec<u32> = node.children.clone();
                order.sort_by_key(|&c| self.nodes[c as usize].style.z);
                for &c in order.iter().rev() {
                    if let Some(h) = self.hit(c, cx, cy, px, py) {
                        return Some(h);
                    }
                }
            } else {
                let (lo, hi) = if node.style.dir == Dir::Column { (py - cy, py - cy + 0.001) } else { (px - cx, px - cx + 0.001) };
                let range = if node.flags & FLAG_IRREGULAR == 0 && node.children.len() >= 24 {
                    self.child_range(idx, lo, hi)
                } else {
                    0..node.children.len()
                };
                for &c in node.children[range].iter().rev() {
                    if let Some(h) = self.hit(c, cx, cy, px, py) {
                        return Some(h);
                    }
                }
            }
        }
        (inside && !node.style.passthrough).then_some(idx)
    }

    /// Focusable, visible nodes in tree order (the Tab order).
    pub fn focus_order(&self, out: &mut Vec<NodeId>) {
        self.focus_order_in(None, out)
    }

    /// Focusable nodes in tree order under `scope` (the whole tree when `None`).
    pub fn focus_order_in(&self, scope: Option<NodeId>, out: &mut Vec<NodeId>) {
        out.clear();
        let start = match scope {
            Some(s) if self.live(s) => s.idx,
            Some(_) => return,
            None => self.root,
        };
        if start == NONE {
            return;
        }
        let mut stack = vec![start];
        while let Some(i) = stack.pop() {
            let node = &self.nodes[i as usize];
            if node.style.hidden {
                continue;
            }
            if node.focusable() {
                out.push(self.id_of(i));
            }
            stack.extend(node.children.iter().rev().copied());
        }
    }

    /// Whether `id` is `ancestor` or inside it.
    pub fn is_within(&self, id: NodeId, ancestor: NodeId) -> bool {
        if !self.live(id) || !self.live(ancestor) {
            return false;
        }
        let mut cur = id.idx;
        while cur != NONE {
            if cur == ancestor.idx {
                return true;
            }
            cur = self.nodes[cur as usize].parent;
        }
        false
    }

    /// Set or clear interaction `flag` bits on a node; marks it paint-dirty when the state has
    /// a paint override. Returns whether the bits changed.
    pub fn set_flag(&mut self, id: NodeId, flag: u8, on: bool) -> bool {
        if !self.live(id) {
            return false;
        }
        let node = &mut self.nodes[id.idx as usize];
        let had = node.flags & flag != 0;
        if had == on {
            return false;
        }
        if on { node.flags |= flag } else { node.flags &= !flag }
        let which = match flag {
            FLAG_HOVER => 0,
            FLAG_FOCUS => 1,
            _ => 2,
        };
        if node.has_state_paint(which) {
            self.mark(id.idx, DIRTY_PAINT);
        }
        true
    }
}

/// Content size of an image node: its natural size, scaled to keep the aspect ratio when only one
/// dimension is known.
fn image_size(node: &Node, known: taffy::Size<Option<f32>>) -> taffy::Size<f32> {
    let [iw, ih] = node.ext().and_then(|e| e.image.as_ref()).map_or([0, 0], |i| i.size).map(|v| v as f32);
    let (w, h) = match (known.width, known.height) {
        (Some(w), Some(h)) => (w, h),
        (Some(w), None) => (w, if iw > 0.0 { w * ih / iw } else { 0.0 }),
        (None, Some(h)) => (if ih > 0.0 { h * iw / ih } else { 0.0 }, h),
        (None, None) => (iw, ih),
    };
    taffy::Size { width: w, height: h }
}

fn replace<T: PartialEq>(slot: &mut T, value: T) -> bool {
    if *slot == value {
        return false;
    }
    *slot = value;
    true
}

/// A length the layout engine accepts: finite and not negative (taffy asserts on both).
fn nz(v: f32) -> f32 {
    if v.is_finite() && v > 0.0 { v } else { 0.0 }
}

/// A finite offset or margin (negative allowed).
fn fin(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

fn dim(d: Dim) -> taffy::Dimension {
    match d {
        Dim::Auto => taffy::Dimension::auto(),
        Dim::Px(v) => taffy::Dimension::length(nz(v)),
        Dim::Pct(v) => taffy::Dimension::percent(v / 100.0),
        Dim::Grow => taffy::Dimension::auto(),
    }
}

/// Text leaves shrink (and so wrap) when their row is too narrow, down to their longest word.
pub(crate) fn text_to_taffy(s: &Style) -> taffy::Style {
    taffy::Style { flex_shrink: s.shrink.unwrap_or(1.0), ..to_taffy(s, None) }
}

/// Set one effect field, allocating the node's effect block only when the value is not the
/// default; returns whether it changed.
fn fx_set<T: PartialEq + Copy>(node: &mut Node, field: fn(&mut Fx) -> &mut T, v: T) -> bool {
    let mut none = Fx::NONE;
    let cur = match node.fx.as_deref_mut() {
        Some(f) => *field(f),
        None => *field(&mut none),
    };
    if cur == v {
        return false;
    }
    *field(node.fx.get_or_insert_with(|| Box::new(Fx::NONE))) = v;
    true
}

pub(crate) fn to_taffy(s: &Style, ext: Option<&Ext>) -> taffy::Style {
    use taffy::{AlignItems, FlexDirection, JustifyContent, LengthPercentage as Lp, LengthPercentageAuto as Lpa};
    let ov = |o: Overflow| match o {
        Overflow::Visible => taffy::Overflow::Visible,
        Overflow::Hidden => taffy::Overflow::Hidden,
        Overflow::Scroll => taffy::Overflow::Scroll,
    };
    let align = |a: Align| match a {
        Align::Stretch => AlignItems::STRETCH,
        Align::Start => AlignItems::FLEX_START,
        Align::Center => AlignItems::CENTER,
        Align::End => AlignItems::FLEX_END,
    };
    let clips = s.overflow != [Overflow::Visible; 2];
    let bw = s.layout_border_widths();
    // An explicit pixel size of a clipping box is rigid: it has no automatic minimum otherwise.
    let rigid = |d: Dim| match d {
        Dim::Px(v) if clips => Lpa::length(nz(v)),
        _ => Lpa::auto(),
    };
    let min_of = |explicit: Option<f32>, d: Dim| match explicit {
        Some(v) => Lpa::length(nz(v)),
        None => rigid(d),
    };
    let max_of = |explicit: Option<f32>| match explicit {
        Some(v) => Lpa::length(nz(v)),
        None => Lpa::auto(),
    };
    let grid = ext.and_then(|e| e.grid.as_ref());
    let mut style = taffy::Style {
        display: if s.hidden {
            taffy::Display::None
        } else if grid.is_some() {
            taffy::Display::Grid
        } else {
            taffy::Display::Flex
        },
        position: if s.abs.is_some() { taffy::Position::Absolute } else { taffy::Position::Relative },
        inset: match s.abs {
            Some([x, y]) => taffy::Rect {
                left: Lpa::length(fin(x)),
                top: Lpa::length(fin(y)),
                right: Lpa::auto(),
                bottom: Lpa::auto(),
            },
            None => taffy::Rect::auto(),
        },
        overflow: taffy::Point { x: ov(s.overflow[0]), y: ov(s.overflow[1]) },
        flex_direction: match s.dir {
            Dir::Row => FlexDirection::Row,
            Dir::Column => FlexDirection::Column,
        },
        size: taffy::Size { width: dim(s.width), height: dim(s.height) },
        min_size: taffy::Size { width: min_of(s.min[0], s.width), height: min_of(s.min[1], s.height) },
        max_size: taffy::Size { width: max_of(s.max[0]), height: max_of(s.max[1]) },
        padding: taffy::Rect {
            top: Lp::length(nz(s.padding[0])),
            right: Lp::length(nz(s.padding[1])),
            bottom: Lp::length(nz(s.padding[2])),
            left: Lp::length(nz(s.padding[3])),
        },
        border: taffy::Rect {
            top: Lp::length(nz(bw[0])),
            right: Lp::length(nz(bw[1])),
            bottom: Lp::length(nz(bw[2])),
            left: Lp::length(nz(bw[3])),
        },
        margin: taffy::Rect {
            top: Lpa::length(fin(s.margin[0])),
            right: Lpa::length(fin(s.margin[1])),
            bottom: Lpa::length(fin(s.margin[2])),
            left: Lpa::length(fin(s.margin[3])),
        },
        gap: taffy::Size { width: Lp::length(nz(s.gap)), height: Lp::length(nz(s.gap)) },
        flex_grow: s.grow,
        // A clipping box may be squeezed by its parent (its content scrolls instead); with a
        // grow factor it starts from zero like CSS `flex: 1`.
        flex_shrink: s.shrink.unwrap_or(if clips { 1.0 } else { 0.0 }),
        flex_wrap: if s.wrap { taffy::FlexWrap::Wrap } else { taffy::FlexWrap::NoWrap },
        flex_basis: if (clips || s.basis0) && s.grow > 0.0 { taffy::Dimension::length(0.0) } else { taffy::Dimension::auto() },
        align_items: align(s.align),
        align_self: s.align_self.map(align),
        justify_content: match s.justify {
            Justify::Start => JustifyContent::FLEX_START,
            Justify::Center => JustifyContent::CENTER,
            Justify::End => JustifyContent::FLEX_END,
            Justify::SpaceBetween => JustifyContent::SPACE_BETWEEN,
            Justify::SpaceAround => JustifyContent::SPACE_AROUND,
            Justify::SpaceEvenly => JustifyContent::SPACE_EVENLY,
        },
        ..taffy::Style::default()
    };
    if let Some(g) = grid {
        use crate::grid;
        let content = |j: Justify| match j {
            Justify::Start => taffy::JustifyContent::START,
            Justify::Center => taffy::JustifyContent::CENTER,
            Justify::End => taffy::JustifyContent::END,
            Justify::SpaceBetween => taffy::JustifyContent::SPACE_BETWEEN,
            Justify::SpaceAround => taffy::JustifyContent::SPACE_AROUND,
            Justify::SpaceEvenly => taffy::JustifyContent::SPACE_EVENLY,
        };
        let items = |a: Align| match a {
            Align::Stretch => AlignItems::STRETCH,
            Align::Start => AlignItems::START,
            Align::Center => AlignItems::CENTER,
            Align::End => AlignItems::END,
        };
        style.grid_template_columns = grid::template(&g.columns);
        style.grid_template_rows = grid::template(&g.rows);
        style.grid_auto_columns = grid::auto_tracks(&g.auto_columns);
        style.grid_auto_rows = grid::auto_tracks(&g.auto_rows);
        style.grid_auto_flow = match g.flow {
            grid::Flow::Row => taffy::GridAutoFlow::Row,
            grid::Flow::Column => taffy::GridAutoFlow::Column,
            grid::Flow::RowDense => taffy::GridAutoFlow::RowDense,
            grid::Flow::ColumnDense => taffy::GridAutoFlow::ColumnDense,
        };
        style.grid_template_areas = grid::areas(&g.areas);
        if let Some([cx, ry]) = g.gaps {
            style.gap = taffy::Size { width: Lp::length(nz(cx)), height: Lp::length(nz(ry)) };
        }
        style.justify_items = items(g.justify_items.unwrap_or(Align::Stretch));
        style.justify_content = g.justify_content.map_or(taffy::AlignContent::NORMAL, content);
        style.align_content = g.align_content.map_or(taffy::AlignContent::NORMAL, content);
        style.align_items = items(g.align_items.unwrap_or(Align::Stretch));
    }
    let item = &s.grid_item;
    if !item.is_default() {
        style.grid_row = crate::grid::placement(item.row);
        style.grid_column = crate::grid::placement(item.col);
        style.justify_self = item.justify_self.map(|a| match a {
            Align::Stretch => taffy::AlignSelf::STRETCH,
            Align::Start => taffy::AlignSelf::START,
            Align::Center => taffy::AlignSelf::CENTER,
            Align::End => taffy::AlignSelf::END,
        });
    }
    if let Some(area) = ext.and_then(|e| e.grid_area.as_deref()) {
        let [row, col] = crate::grid::area_placement(area);
        style.grid_row = row;
        style.grid_column = col;
    }
    style
}
