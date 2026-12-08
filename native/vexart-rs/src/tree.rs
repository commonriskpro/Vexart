//! The retained node tree: an arena of nodes addressed by `(index, generation)` handles.
//!
//! Every property change goes through `Tree::apply(Change)`, which compares with the stored
//! value and marks the node `LAYOUT` or `PAINT` dirty only if something really changed.
//! There is no tree diff anywhere: a signal write produces one `Change` for one node.

use crate::style::*;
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
    Text(String),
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
                | Change::Text(_)
        )
    }
}

pub const DIRTY_LAYOUT: u8 = 1;
pub const DIRTY_PAINT: u8 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Box,
    Text,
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
    /// Cached unwrapped width of the text (NaN when it must be measured again).
    natural_width: f32,
    pub dirty: u8,
}

/// Measures a text node: `(node, known size, available space) -> content size`.
pub type MeasureFn<'a> =
    dyn FnMut(&mut Node, taffy::Size<Option<f32>>, taffy::Size<AvailableSpace>) -> taffy::Size<f32> + 'a;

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
        }
    }

    fn alloc(&mut self, kind: Kind, style: Style, tstyle: TextStyle, text: String) -> NodeId {
        let ttyle = to_taffy(&style);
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
                    natural_width: f32::NAN,
                    dirty: 0,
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
        node.natural_width = f32::NAN;
        node.dirty = 0;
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

    fn live(&self, id: NodeId) -> bool {
        self.nodes.get(id.idx as usize).is_some_and(|n| n.alive && n.gen == id.gen)
    }

    pub fn set_root(&mut self, id: NodeId) {
        self.root = id.idx;
        self.layout_dirty = true;
        self.paint_dirty = true;
    }

    pub fn root(&self) -> Option<NodeId> {
        self.nodes.get(self.root as usize).map(|n| NodeId { idx: self.root, gen: n.gen })
    }

    /// Append `child` (which must have no parent) to `parent`.
    pub fn append(&mut self, parent: NodeId, child: NodeId) {
        assert!(self.live(parent) && self.live(child), "append of a stale handle");
        assert_eq!(self.nodes[child.idx as usize].parent, NONE, "child already has a parent");
        self.nodes[child.idx as usize].parent = parent.idx;
        self.nodes[parent.idx as usize].children.push(child.idx);
        let (pt, ct) = (self.nodes[parent.idx as usize].taffy, self.nodes[child.idx as usize].taffy);
        self.taffy.add_child(pt, ct).expect("taffy add_child");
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
        let mut stack = vec![id.idx];
        while let Some(idx) = stack.pop() {
            let node = &mut self.nodes[idx as usize];
            stack.append(&mut node.children);
            node.alive = false;
            node.gen = node.gen.wrapping_add(1);
            node.dirty = 0;
            let taffy = node.taffy;
            let _ = self.taffy.remove(taffy);
            self.free.push(idx);
        }
        if self.root == id.idx {
            self.root = NONE;
        }
    }

    fn mark(&mut self, idx: u32, bits: u8) {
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

    /// Apply one property change. Returns whether the stored value changed; an equal value
    /// marks nothing. A layout change re-styles the taffy node (which invalidates its cached
    /// layout and its ancestors'); a paint change marks only the frame for repaint.
    pub fn apply(&mut self, id: NodeId, change: Change) -> bool {
        if !self.live(id) {
            return false;
        }
        let affects_layout = change.affects_layout();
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
            Change::TextColor(v) => replace(&mut node.tstyle.color, v),
            Change::TextSize(v) => {
                let changed = replace(&mut node.tstyle.size, v);
                node.natural_width = f32::NAN;
                changed
            }
            Change::TextWeight(v) => {
                let changed = replace(&mut node.tstyle.weight, v);
                node.natural_width = f32::NAN;
                changed
            }
            Change::Text(v) => {
                if node.text == v {
                    false
                } else {
                    node.text = v;
                    node.natural_width = f32::NAN;
                    true
                }
            }
        };
        if !changed {
            return false;
        }
        if affects_layout {
            let taffy = node.taffy;
            if node.kind == Kind::Box {
                let style = to_taffy(&node.style);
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

    pub(crate) fn slot(&self, id: NodeId) -> u32 {
        id.idx
    }

    pub fn len(&self) -> usize {
        self.nodes.len() - self.free.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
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
        let Self { nodes, taffy, .. } = self;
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
                                measure(&mut nodes[*idx as usize], known, avail)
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

    pub fn children(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        let list: &[u32] = self.node(id).map_or(&[], |n| n.children.as_slice());
        list.iter().map(|&i| NodeId { idx: i, gen: self.nodes[i as usize].gen })
    }
}

impl Node {
    pub fn natural_width(&self) -> Option<f32> {
        (!self.natural_width.is_nan()).then_some(self.natural_width)
    }

    pub fn set_natural_width(&mut self, w: f32) {
        self.natural_width = w;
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

pub(crate) fn to_taffy(s: &Style) -> taffy::Style {
    use taffy::{AlignItems, FlexDirection, JustifyContent, LengthPercentage as Lp};
    taffy::Style {
        display: taffy::Display::Flex,
        flex_direction: match s.dir {
            Dir::Row => FlexDirection::Row,
            Dir::Column => FlexDirection::Column,
        },
        size: taffy::Size { width: dim(s.width), height: dim(s.height) },
        padding: taffy::Rect {
            top: Lp::length(s.padding[0]),
            right: Lp::length(s.padding[1]),
            bottom: Lp::length(s.padding[2]),
            left: Lp::length(s.padding[3]),
        },
        gap: taffy::Size { width: Lp::length(s.gap), height: Lp::length(s.gap) },
        flex_grow: s.grow,
        flex_shrink: 0.0,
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
