//! The retained node tree: an arena of nodes addressed by `(index, generation)` handles.
//!
//! Every property change goes through `Tree::apply(Change)`, which compares with the stored
//! value and marks the node `LAYOUT` or `PAINT` dirty only if something really changed.
//! There is no tree diff anywhere: a signal write produces one `Change` for one node.

use crate::events::Handlers;
use crate::style::*;
use std::ops::Range;
use sycamore_reactive::NodeHandle;
use taffy::{AvailableSpace, NodeId as TaffyId, TaffyTree};
use vexart_core::Color;

const NONE: u32 = u32::MAX;

/// Handle of a node. Stale handles (the slot was freed, maybe reused) are rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeId {
    idx: u32,
    gen: u32,
}

/// A change of one property of one node. Small and `'static`, so a reactive effect can queue it.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    Width(Dim),
    Height(Dim),
    Gap(f32),
    Padding([f32; 4]),
    Grow(f32),
    Direction(Dir),
    AlignItems(Align),
    Justify(Justify),
    Bg(Color),
    Radius([f32; 4]),
    Border(Border),
    Gradient(Option<LinearGradient>),
    Shadow(Option<BoxShadow>),
    TextColor(Color),
    TextSize(f32),
    TextWeight(u16),
    TextItalic(bool),
    TextAlign(TextAlign),
    TextNoWrap(bool),
    TextLineHeight(f32),
    Text(String),
    Overflow([Overflow; 2]),
    Hidden(bool),
    Position(Option<[f32; 2]>),
    Scrollbar(Color),
    /// Scroll offset `[x, y]` of a scroll container (paint only; clamped when painted).
    Scroll([f32; 2]),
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
                | Change::TextLineHeight(_)
                | Change::Text(_)
                | Change::Overflow(_)
                | Change::Hidden(_)
                | Change::Position(_)
        )
    }
}

pub const DIRTY_LAYOUT: u8 = 1;
pub const DIRTY_PAINT: u8 = 2;

/// Interaction state bits kept on a node (`Node::flags`).
pub const FLAG_HOVER: u8 = 1;
pub const FLAG_FOCUS: u8 = 2;
pub const FLAG_ACTIVE: u8 = 4;
/// Some child has been `hidden` or absolutely positioned at some point: child positions are
/// no longer monotonic, so the binary search over children is off for this node.
pub const FLAG_IRREGULAR: u8 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Box,
    Text,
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
}

impl TextCache {
    const EMPTY: TextCache = TextCache { nat_w: f32::NAN, nat_h: f32::NAN, min_w: f32::NAN, lim: f32::NAN, lim_w: 0.0, lim_h: 0.0 };
}

/// Per-node data only interactive, dynamic or stateful nodes need.
#[derive(Default)]
pub struct Ext {
    pub handlers: Handlers,
    pub focusable: bool,
    /// Scroll offset `[x, y]` (raw; clamped when used).
    pub scroll: [f32; 2],
    /// Paint overrides: hover, focus, active.
    pub states: [StatePaint; 3],
    /// Dynamic children (`show` / `each`).
    pub region: Option<crate::dynamic::Region>,
    /// Reactive scope of a dynamically mounted node, disposed with it.
    pub scope: Option<NodeHandle>,
}

pub struct Node {
    gen: u32,
    alive: bool,
    parent: u32,
    pub(crate) children: Vec<u32>,
    pub(crate) taffy: TaffyId,
    pub kind: Kind,
    pub style: Style,
    pub tstyle: TextStyle,
    pub text: String,
    pub(crate) tcache: TextCache,
    pub dirty: u8,
    pub flags: u8,
    pub(crate) ext: Option<Box<Ext>>,
}

impl Node {
    pub fn ext(&self) -> Option<&Ext> {
        self.ext.as_deref()
    }

    pub fn ext_mut(&mut self) -> &mut Ext {
        self.ext.get_or_insert_with(Default::default)
    }

    pub fn scroll(&self) -> [f32; 2] {
        self.ext.as_ref().map_or([0.0; 2], |e| e.scroll)
    }

    /// Whether this box clips its children.
    pub fn clips(&self) -> bool {
        self.style.overflow != [Overflow::Visible; 2]
    }

    pub fn scrolls(&self) -> [bool; 2] {
        [self.style.overflow[0] == Overflow::Scroll, self.style.overflow[1] == Overflow::Scroll]
    }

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
    /// Font family fallback lists (NUL separated); index 0 is `sans-serif`.
    pub(crate) families: Vec<String>,
    /// Scratch stack for subtree removal.
    stack: Vec<u32>,
}

impl Default for Tree {
    fn default() -> Self {
        Self::new()
    }
}

impl Tree {
    pub fn new() -> Self {
        Self {
            nodes: Vec::new(),
            free: Vec::new(),
            taffy: TaffyTree::new(),
            root: NONE,
            dirty_nodes: Vec::new(),
            layout_dirty: true,
            paint_dirty: true,
            families: vec!["sans-serif".to_owned()],
            stack: Vec::new(),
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
        let ttyle = if kind == Kind::Box { to_taffy(&style) } else { text_to_taffy(&style) };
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
        let id = NodeId { idx, gen: node.gen };
        // A new node needs layout and paint like any change.
        self.mark(idx, DIRTY_LAYOUT | DIRTY_PAINT);
        id
    }

    pub fn create_box(&mut self, style: Style) -> NodeId {
        self.alloc(Kind::Box, style, TextStyle::default(), String::new())
    }

    pub fn create_text(&mut self, text: String, tstyle: TextStyle) -> NodeId {
        self.alloc(Kind::Text, Style::default(), tstyle, text)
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

    pub fn set_root(&mut self, id: NodeId) {
        self.root = id.idx;
        self.layout_dirty = true;
        self.paint_dirty = true;
    }

    pub fn root(&self) -> Option<NodeId> {
        self.nodes.get(self.root as usize).map(|n| NodeId { idx: self.root, gen: n.gen })
    }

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
        let cs = &self.nodes[child.idx as usize].style;
        if cs.hidden || cs.abs.is_some() {
            self.nodes[parent.idx as usize].flags |= FLAG_IRREGULAR;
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
            self.mark(parent, DIRTY_LAYOUT | DIRTY_PAINT);
        }
        let mut stack = std::mem::take(&mut self.stack);
        stack.push(id.idx);
        while let Some(idx) = stack.pop() {
            let node = &mut self.nodes[idx as usize];
            stack.append(&mut node.children);
            node.alive = false;
            node.gen = node.gen.wrapping_add(1);
            node.dirty = 0;
            node.flags = 0;
            node.ext = None;
            node.text = String::new();
            let taffy = node.taffy;
            let _ = self.taffy.remove(taffy);
            self.free.push(idx);
        }
        self.stack = stack;
        if self.root == id.idx {
            self.root = NONE;
        }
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
        let affects_layout = change.affects_layout();
        let is_box_change = matches!(change, Change::Hidden(_) | Change::Position(_));
        let idx = id.idx;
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
            Change::Gradient(v) => replace(&mut node.style.gradient, v),
            Change::Shadow(v) => replace(&mut node.style.shadow, v),
            Change::Scrollbar(v) => replace(&mut node.style.scrollbar, v),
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
                let changed = replace(&mut node.tstyle.nowrap, v);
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
        if affects_layout {
            let node = &self.nodes[idx as usize];
            let taffy = node.taffy;
            if node.kind == Kind::Box {
                let style = to_taffy(&node.style);
                self.taffy.set_style(taffy, style).expect("taffy set_style");
            } else if is_box_change {
                let style = text_to_taffy(&node.style);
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

    pub fn needs_layout(&self) -> bool {
        self.layout_dirty
    }

    pub fn needs_paint(&self) -> bool {
        self.paint_dirty
    }

    /// Nodes marked dirty since the last `finish_frame`, with their dirty bits.
    pub fn dirty(&self) -> impl Iterator<Item = (NodeId, u8)> + '_ {
        self.dirty_nodes.iter().map(|&i| (NodeId { idx: i, gen: self.nodes[i as usize].gen }, self.nodes[i as usize].dirty))
    }

    pub fn dirty_bits(&self, id: NodeId) -> u8 {
        if self.live(id) { self.nodes[id.idx as usize].dirty } else { 0 }
    }

    pub fn node(&self, id: NodeId) -> Option<&Node> {
        self.live(id).then(|| &self.nodes[id.idx as usize])
    }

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
                                measure(&mut nodes[*idx as usize], families, known, avail)
                            }
                            _ => taffy::Size::ZERO,
                        }
                    })
                },
            )
            .expect("taffy layout");
        true
    }

    /// Layout of a node relative to its parent: `(x, y, w, h)`.
    pub fn rect(&self, id: NodeId) -> Option<[f32; 4]> {
        let node = self.node(id)?;
        let l = self.taffy.layout(node.taffy).ok()?;
        Some([l.location.x, l.location.y, l.size.width, l.size.height])
    }

    /// Layout rectangle of the slot `idx`, relative to its parent.
    #[inline]
    pub(crate) fn lay(&self, idx: u32) -> [f32; 4] {
        let l = self.taffy.layout(self.nodes[idx as usize].taffy).expect("layout");
        [l.location.x, l.location.y, l.size.width, l.size.height]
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

    pub fn children(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        let list: &[u32] = self.node(id).map_or(&[], |n| n.children.as_slice());
        list.iter().map(|&i| NodeId { idx: i, gen: self.nodes[i as usize].gen })
    }

    /// Largest scroll offsets of the slot `idx` (zero on an axis that does not scroll).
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
        if !self.live(id) {
            return;
        }
        let size = self.lay(id.idx);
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

    /// The deepest node under the pixel `(px, py)`; later siblings win (they paint on top).
    /// Descends only into nodes whose rectangle contains the point, so content overflowing
    /// its parent's box is not hit-testable.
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
        if px < x || py < y || px >= x + l[2] || py >= y + l[3] {
            return None;
        }
        if node.kind == Kind::Box && !node.children.is_empty() {
            let s = self.scroll_eff(idx);
            let (cx, cy) = (x - s[0], y - s[1]);
            let (lo, hi) = if node.style.dir == Dir::Column { (py - cy, py - cy + 0.001) } else { (px - cx, px - cx + 0.001) };
            let range = self.child_range(idx, lo, hi);
            for &c in node.children[range].iter().rev() {
                if let Some(h) = self.hit(c, cx, cy, px, py) {
                    return Some(h);
                }
            }
        }
        Some(idx)
    }

    /// Focusable, visible nodes in tree order (the Tab order).
    pub fn focus_order(&self, out: &mut Vec<NodeId>) {
        out.clear();
        if self.root == NONE {
            return;
        }
        let mut stack = vec![self.root];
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

fn replace<T: PartialEq>(slot: &mut T, value: T) -> bool {
    if *slot == value {
        return false;
    }
    *slot = value;
    true
}

fn dim(d: Dim) -> taffy::Dimension {
    match d {
        Dim::Auto => taffy::Dimension::auto(),
        Dim::Px(v) => taffy::Dimension::length(v),
        Dim::Pct(v) => taffy::Dimension::percent(v / 100.0),
    }
}

/// Text leaves shrink (and so wrap) when their row is too narrow, down to their longest word.
pub(crate) fn text_to_taffy(s: &Style) -> taffy::Style {
    taffy::Style { flex_shrink: 1.0, ..to_taffy(s) }
}

pub(crate) fn to_taffy(s: &Style) -> taffy::Style {
    use taffy::{AlignItems, FlexDirection, JustifyContent, LengthPercentage as Lp};
    let ov = |o: Overflow| match o {
        Overflow::Visible => taffy::Overflow::Visible,
        Overflow::Hidden => taffy::Overflow::Hidden,
        Overflow::Scroll => taffy::Overflow::Scroll,
    };
    let clips = s.overflow != [Overflow::Visible; 2];
    taffy::Style {
        display: if s.hidden { taffy::Display::None } else { taffy::Display::Flex },
        position: if s.abs.is_some() { taffy::Position::Absolute } else { taffy::Position::Relative },
        inset: match s.abs {
            Some([x, y]) => taffy::Rect {
                left: taffy::LengthPercentageAuto::length(x),
                top: taffy::LengthPercentageAuto::length(y),
                right: taffy::LengthPercentageAuto::auto(),
                bottom: taffy::LengthPercentageAuto::auto(),
            },
            None => taffy::Rect::auto(),
        },
        overflow: taffy::Point { x: ov(s.overflow[0]), y: ov(s.overflow[1]) },
        flex_direction: match s.dir {
            Dir::Row => FlexDirection::Row,
            Dir::Column => FlexDirection::Column,
        },
        size: taffy::Size { width: dim(s.width), height: dim(s.height) },
        // A clipping box has an automatic minimum size of zero, so it could be squeezed away by
        // its parent; an explicit pixel size is rigid.
        min_size: taffy::Size {
            width: match s.width {
                Dim::Px(v) if clips => taffy::LengthPercentageAuto::length(v),
                _ => taffy::LengthPercentageAuto::auto(),
            },
            height: match s.height {
                Dim::Px(v) if clips => taffy::LengthPercentageAuto::length(v),
                _ => taffy::LengthPercentageAuto::auto(),
            },
        },
        padding: taffy::Rect {
            top: Lp::length(s.padding[0]),
            right: Lp::length(s.padding[1]),
            bottom: Lp::length(s.padding[2]),
            left: Lp::length(s.padding[3]),
        },
        gap: taffy::Size { width: Lp::length(s.gap), height: Lp::length(s.gap) },
        flex_grow: s.grow,
        // A clipping box may be squeezed by its parent (its content scrolls instead); with a
        // grow factor it starts from zero like CSS `flex: 1`.
        flex_shrink: if clips { 1.0 } else { 0.0 },
        flex_basis: if clips && s.grow > 0.0 { taffy::Dimension::length(0.0) } else { taffy::Dimension::auto() },
        align_items: match s.align {
            Align::Stretch => AlignItems::STRETCH,
            Align::Start => AlignItems::FLEX_START,
            Align::Center => AlignItems::CENTER,
            Align::End => AlignItems::FLEX_END,
        },
        justify_content: match s.justify {
            Justify::Start => JustifyContent::FLEX_START,
            Justify::Center => JustifyContent::CENTER,
            Justify::End => JustifyContent::FLEX_END,
            Justify::SpaceBetween => JustifyContent::SPACE_BETWEEN,
            Justify::SpaceAround => JustifyContent::SPACE_AROUND,
        },
        ..taffy::Style::default()
    }
}
