//! Portals: content mounted in the frame's overlay layer, drawn above the scene and positioned
//! against an anchor (menus, popovers, tooltips, dialogs).
//!
//! `el.portal(anchor, placement, gap)` leaves an empty absolute placeholder where `el` appears
//! in the tree and mounts `el` itself as a child of the overlay, a full-frame, hit-transparent
//! box that is always the last child of the frame root, so it paints and hits above everything
//! else. After each layout the portal's position is resolved: the content goes on the requested
//! side of its anchor, flips to the opposite side when it would leave the frame, and is clamped
//! into the frame on the other axis; if that moved it, layout runs once more. The placeholder's
//! removal (a `show` turning false, a list row leaving) removes the content with it.

use crate::tree::NodeId;
use std::cell::Cell;
use std::rc::Rc;

/// What a portal is positioned against.
#[derive(Clone)]
pub enum Anchor {
    /// Positioned against this node.
    Node(NodeId),
    /// A node known only after it is mounted (see `El::on_mount`).
    Ref(Rc<Cell<Option<NodeId>>>),
    /// A fixed point of the frame, in pixels.
    Point(f32, f32),
}

impl Anchor {
    /// A cell to fill from `on_mount` and hand to `Anchor::Ref`.
    pub fn cell() -> Rc<Cell<Option<NodeId>>> {
        Rc::new(Cell::new(None))
    }
}

/// Which side of the anchor the content opens on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Placement {
    /// Under the anchor.
    #[default]
    Below,
    /// Over the anchor.
    Above,
    /// To the right of the anchor.
    Right,
    /// To the left of the anchor.
    Left,
}

/// Where the content sits along the anchor's edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Alignment {
    /// Aligned to the start edge of the anchor.
    #[default]
    Start,
    /// Centered on the anchor.
    Center,
    /// Aligned to the end edge of the anchor.
    End,
}

/// Where and how a portal is placed.
#[derive(Clone)]
pub struct PortalSpec {
    /// What the portal is positioned against.
    pub anchor: Anchor,
    /// Side of the anchor the content opens on.
    pub placement: Placement,
    /// Alignment along the anchor edge.
    pub align: Alignment,
    /// Distance between anchor and content in pixels.
    pub gap: f32,
}

/// The top-left corner for content of size `size` next to the anchor rectangle `a`
/// (`[x, y, w, h]`) inside a frame of `frame`.
pub fn place(spec: &PortalSpec, a: [f32; 4], size: [f32; 2], frame: [f32; 2]) -> [f32; 2] {
    let along = |start: f32, len: f32, want: f32| match spec.align {
        Alignment::Start => start,
        Alignment::Center => start + (len - want) / 2.0,
        Alignment::End => start + len - want,
    };
    let [w, h] = size;
    let side = |p: Placement| match p {
        Placement::Below => [along(a[0], a[2], w), a[1] + a[3] + spec.gap],
        Placement::Above => [along(a[0], a[2], w), a[1] - h - spec.gap],
        Placement::Right => [a[0] + a[2] + spec.gap, along(a[1], a[3], h)],
        Placement::Left => [a[0] - w - spec.gap, along(a[1], a[3], h)],
    };
    let fits = |p: [f32; 2], pl: Placement| match pl {
        Placement::Below => p[1] + h <= frame[1],
        Placement::Above => p[1] >= 0.0,
        Placement::Right => p[0] + w <= frame[0],
        Placement::Left => p[0] >= 0.0,
    };
    let want = spec.placement;
    let mut pos = side(want);
    if !fits(pos, want) {
        let flipped = match want {
            Placement::Below => Placement::Above,
            Placement::Above => Placement::Below,
            Placement::Right => Placement::Left,
            Placement::Left => Placement::Right,
        };
        let other = side(flipped);
        if fits(other, flipped) {
            pos = other;
        }
    }
    [pos[0].min(frame[0] - w).max(0.0), pos[1].min(frame[1] - h).max(0.0)]
}
