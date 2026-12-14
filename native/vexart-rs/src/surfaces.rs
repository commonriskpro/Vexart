//! Which filtered surfaces are drawn together.
//!
//! A surface with a filter (blur, colour chain) is a target of its own that the engine filters
//! when it is composited into its parent. Filtering them one by one costs several render passes
//! each; surfaces that share a parent are filtered in one batch instead
//! ([`vexart_core::Context::filter_surfaces`]): all their targets are drawn first, then filtered
//! together, then composited into the parent one by one, in paint order.
//!
//! That reordering is safe without any overlap analysis: a surface is drawn into a target of its
//! own, from nothing, so its pixels do not depend on anything its parent has drawn; the parent
//! only ever reads the filtered result, when the surface's quad is drawn, and the quads keep
//! paint order. A surface that holds filtered surfaces of its own is a parent for those, and
//! drawn (with its group) before it is filtered, so filtered results nest.
//!
//! This module only decides the grouping, from the plan's [`Op`]s, with no GPU: each group is
//! the filtered children of one parent surface in paint order, all of them.
//!
//! A group has no size cap. Groups used to be capped at a quarter of the target's pixels, to let
//! the GPU overlap the chain of one group (snapshot, blur, blur) with the drawing of later
//! surfaces. That overlap exists only when the work is submitted in pieces; a frame is one
//! submit now, the GPU starts when recording ends, and a cap only costs passes, driver memory
//! and CPU (1080p, blur 16, interleaved medians: one group against groups of a quarter, frame p50
//! 4.48 against 4.84 ms for twelve panels, 3.37 against 4.51 ms for four tall ones; CPU per
//! frame 3.12 against 3.34 and 2.29 against 3.26 ms; memory footprint 109 against 133 and 87
//! against 125 MB). Surfaces too many or too large for one set of atlases are split by the
//! engine at the texture limit, which is where a real bound is.

use crate::paint::Op;

/// A filtered surface that is drawn as part of a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Member {
    /// The segment of the surface's `Op::Pop`.
    pub(crate) pop: usize,
    /// The group the surface belongs to.
    pub(crate) group: usize,
    /// Its position in the group, in paint order.
    pub(crate) index: usize,
}

/// A surface being walked: where it opened and the group of its filtered children that is still
/// accepting members.
struct Frame {
    push: usize,
    group: Option<usize>,
}

/// How the tests make the plan, to compare what batching does with what it replaces.
#[cfg(all(test, feature = "gpu-tests"))]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) enum Grouping {
    /// The rule: one group per parent.
    #[default]
    Batched,
    /// Every filtered surface is a group of its own: the batched path, no sharing.
    Alone,
    /// No surface is grouped: each is filtered when it is composited (what the engine did before
    /// surfaces were batched).
    Off,
}

/// The grouping of one frame's surfaces; the buffers are reused from frame to frame.
#[derive(Default)]
pub(crate) struct SurfaceBatches {
    #[cfg(all(test, feature = "gpu-tests"))]
    pub(crate) grouping: Grouping,
    /// Per segment: the `Member` when it is the `Op::Push` of a grouped surface.
    links: Vec<Option<Member>>,
    /// Per group: the segments of its members' `Op::Push`, in paint order.
    groups: Vec<Vec<usize>>,
    groups_used: usize,
    stack: Vec<Frame>,
}

impl SurfaceBatches {
    /// Group the surfaces of `ops` (a balanced sequence of `Push` and `Pop`): the filtered
    /// surfaces that share a parent are one group.
    pub(crate) fn build(&mut self, ops: impl Iterator<Item = Op>) {
        self.links.clear();
        self.groups_used = 0;
        self.stack.clear();
        self.stack.push(Frame { push: usize::MAX, group: None });
        for (i, op) in ops.enumerate() {
            self.links.push(None);
            match op {
                Op::Push { .. } => self.stack.push(Frame { push: i, group: None }),
                Op::Pop { radii, filter, .. } => {
                    let Some(child) = self.stack.pop() else { continue };
                    let grouped = filter.is_some_and(|f| !f.is_identity()) && radii.iter().all(|&r| r == radii[0]);
                    #[cfg(all(test, feature = "gpu-tests"))]
                    let (grouped, alone) = match self.grouping {
                        Grouping::Batched => (grouped, false),
                        Grouping::Alone => (grouped, true),
                        Grouping::Off => (false, false),
                    };
                    #[cfg(not(all(test, feature = "gpu-tests")))]
                    let alone = false;
                    if grouped {
                        self.add(child.push, i, alone);
                    }
                }
                _ => {}
            }
        }
        self.stack.clear();
    }

    /// Put the surface that opened at segment `push` (closed at `pop`) in its parent's group; with
    /// `alone` (tests) in a group of its own.
    fn add(&mut self, push: usize, pop: usize, alone: bool) {
        let Some(parent) = self.stack.last_mut() else { return };
        let group = match parent.group {
            Some(group) if !alone => group,
            _ => {
                let group = self.groups_used;
                self.groups_used += 1;
                if self.groups.len() < self.groups_used {
                    self.groups.push(Vec::new());
                }
                self.groups[group].clear();
                parent.group = Some(group);
                group
            }
        };
        let index = self.groups[group].len();
        self.groups[group].push(push);
        self.links[push] = Some(Member { pop, group, index });
    }

    /// The membership of the surface that opens at segment `push`, if it is drawn in a group.
    pub(crate) fn member(&self, push: usize) -> Option<Member> {
        self.links.get(push).copied().flatten()
    }

    /// The segments of the `Op::Push` of group `group`'s surfaces, in paint order.
    pub(crate) fn group(&self, group: usize) -> &[usize] {
        self.groups[..self.groups_used].get(group).map_or(&[], Vec::as_slice)
    }

    /// Groups of the last build.
    #[cfg(test)]
    pub(crate) fn groups(&self) -> usize {
        self.groups_used
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vexart_core::BackdropFilter;

    const BLUR: BackdropFilter = BackdropFilter { blur: 8.0, ..BackdropFilter::IDENTITY };

    fn push(w: u32, h: u32) -> Op {
        Op::Push { w, h }
    }

    fn pop(filter: Option<BackdropFilter>) -> Op {
        Op::Pop { corners: [[0.0; 2]; 4], radii: [0.0; 4], filter, opacity: 1.0 }
    }

    fn build(ops: &[Op]) -> SurfaceBatches {
        let mut batches = SurfaceBatches::default();
        batches.build(ops.iter().copied());
        batches
    }

    #[test]
    fn test_filtered_siblings_form_one_group_whatever_lies_between_them() {
        // draw, A(filtered), draw, T(transform only), B(filtered), draw
        let ops = [Op::Draw, push(10, 10), pop(Some(BLUR)), Op::Draw, push(5, 5), pop(None), push(10, 10), pop(Some(BLUR)), Op::Draw];
        let b = build(&ops);
        assert_eq!(b.groups(), 1);
        assert_eq!(b.group(0), &[1, 6]);
        assert_eq!(b.member(1), Some(Member { pop: 2, group: 0, index: 0 }));
        assert_eq!(b.member(6), Some(Member { pop: 7, group: 0, index: 1 }));
        assert_eq!(b.member(4), None, "a surface without a filter is composited as it comes");
    }

    #[test]
    fn test_a_filter_that_applies_nothing_or_a_rounded_mask_is_not_grouped() {
        let masked = Op::Pop { corners: [[0.0; 2]; 4], radii: [4.0, 0.0, 0.0, 0.0], filter: Some(BLUR), opacity: 1.0 };
        let ops = [push(4, 4), pop(Some(BackdropFilter::IDENTITY)), push(4, 4), masked, push(4, 4), pop(Some(BackdropFilter { blur: f32::NAN, ..BackdropFilter::IDENTITY }))];
        assert_eq!(build(&ops).groups(), 0);
    }

    #[test]
    fn test_surfaces_in_different_parents_are_in_different_groups_and_inner_ones_come_first() {
        // A(filtered) holds C and D (filtered); B(filtered) is A's sibling.
        let ops = [push(100, 100), push(10, 10), pop(Some(BLUR)), push(10, 10), pop(Some(BLUR)), pop(Some(BLUR)), push(100, 100), pop(Some(BLUR))];
        let b = build(&ops);
        // The inner pair closes first, so it is group 0; A and B are group 1.
        assert_eq!(b.group(0), &[1, 3]);
        assert_eq!(b.group(1), &[0, 6]);
        assert_eq!(b.member(0).map(|m| (m.group, m.index, m.pop)), Some((1, 0, 5)));
    }

    #[test]
    fn test_a_group_has_no_size_cap() {
        // Many and large: still one group per parent.
        let ops: Vec<Op> = (0..40).flat_map(|i| [push(4000 + i, 3000), pop(Some(BLUR))]).collect();
        let b = build(&ops);
        assert_eq!((b.groups(), b.group(0).len()), (1, 40));
    }

    #[test]
    fn test_the_buffers_are_reused_and_a_new_build_forgets_the_old_one() {
        let mut b = SurfaceBatches::default();
        b.build([push(2, 2), pop(Some(BLUR))].into_iter());
        assert_eq!(b.groups(), 1);
        b.build([Op::Draw].into_iter());
        assert_eq!((b.groups(), b.member(0), b.group(0).len()), (0, None, 0));
    }
}
