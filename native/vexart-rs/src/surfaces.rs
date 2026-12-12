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
//! the filtered children of one parent surface in paint order, split where the surfaces together
//! would cover more than [`area_budget`] pixels.
//!
//! The split is about the GPU timeline, not about memory. A group's chain (snapshot, blur,
//! blur) needs every surface of the group drawn, and the parent needs the chain, so a group is a
//! serial stretch the GPU cannot overlap with anything that is not in it; smaller groups let the
//! chain of one overlap with the drawing of the next. Measured at 1080p (Apple GPU, blur 16
//! on panels covering 64% of the target): one group for everything was 30% slower than not
//! batching at all for four tall panels and 15% faster for twelve small ones; groups of a
//! quarter of the target kept the twelve at 31% faster, took the four back to the unbatched time
//! and still saved the passes (and the driver memory per pass) the batches exist for.

use crate::paint::Op;

/// The share of the target's area one group may cover, as a divisor: a quarter.
const GROUP_AREA_DIVISOR: u64 = 4;

/// How many pixels the surfaces of one group may cover together on a `width` x `height` target.
pub(crate) fn area_budget(width: u32, height: u32) -> u64 {
    u64::from(width) * u64::from(height) / GROUP_AREA_DIVISOR
}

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
    area: u64,
    group: Option<usize>,
    group_area: u64,
}

/// How the tests make the plan, to compare what batching does with what it replaces.
#[cfg(all(test, feature = "gpu-tests"))]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) enum Grouping {
    /// The rule.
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
    /// Group the surfaces of `ops` (a balanced sequence of `Push` and `Pop`). A group is closed
    /// when its surfaces' pixels would exceed `area_budget` (see [`area_budget`]); a surface
    /// larger than that is a group of its own.
    pub(crate) fn build(&mut self, ops: impl Iterator<Item = Op>, area_budget: u64) {
        self.links.clear();
        self.groups_used = 0;
        self.stack.clear();
        self.stack.push(Frame { push: usize::MAX, area: 0, group: None, group_area: 0 });
        for (i, op) in ops.enumerate() {
            self.links.push(None);
            match op {
                Op::Push { w, h } => self.stack.push(Frame { push: i, area: u64::from(w) * u64::from(h), group: None, group_area: 0 }),
                Op::Pop { radii, filter, .. } => {
                    let Some(child) = self.stack.pop() else { continue };
                    let grouped = filter.is_some_and(|f| !f.is_identity()) && radii.iter().all(|&r| r == radii[0]);
                    #[cfg(all(test, feature = "gpu-tests"))]
                    let (grouped, area_budget) = match self.grouping {
                        Grouping::Batched => (grouped, area_budget),
                        Grouping::Alone => (grouped, 0),
                        Grouping::Off => (false, area_budget),
                    };
                    if grouped {
                        self.add(child.push, child.area, i, area_budget);
                    }
                }
                _ => {}
            }
        }
        self.stack.clear();
    }

    /// Put the surface that opened at segment `push` (closed at `pop`) in its parent's open group.
    fn add(&mut self, push: usize, area: u64, pop: usize, area_budget: u64) {
        let Some(parent) = self.stack.last_mut() else { return };
        let fits = parent.group.is_some_and(|_| parent.group_area + area <= area_budget);
        let group = match parent.group {
            Some(group) if fits => group,
            _ => {
                let group = self.groups_used;
                self.groups_used += 1;
                if self.groups.len() < self.groups_used {
                    self.groups.push(Vec::new());
                }
                self.groups[group].clear();
                parent.group = Some(group);
                parent.group_area = 0;
                group
            }
        };
        parent.group_area += area;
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

    fn build(ops: &[Op], budget: u64) -> SurfaceBatches {
        let mut batches = SurfaceBatches::default();
        batches.build(ops.iter().copied(), budget);
        batches
    }

    #[test]
    fn test_filtered_siblings_form_one_group_whatever_lies_between_them() {
        // draw, A(filtered), draw, T(transform only), B(filtered), draw
        let ops = [Op::Draw, push(10, 10), pop(Some(BLUR)), Op::Draw, push(5, 5), pop(None), push(10, 10), pop(Some(BLUR)), Op::Draw];
        let b = build(&ops, 10_000);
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
        assert_eq!(build(&ops, 10_000).groups(), 0);
    }

    #[test]
    fn test_surfaces_in_different_parents_are_in_different_groups_and_inner_ones_come_first() {
        // A(filtered) holds C and D (filtered); B(filtered) is A's sibling.
        let ops = [push(100, 100), push(10, 10), pop(Some(BLUR)), push(10, 10), pop(Some(BLUR)), pop(Some(BLUR)), push(100, 100), pop(Some(BLUR))];
        let b = build(&ops, 1_000_000);
        // The inner pair closes first, so it is group 0; A and B are group 1.
        assert_eq!(b.group(0), &[1, 3]);
        assert_eq!(b.group(1), &[0, 6]);
        assert_eq!(b.member(0).map(|m| (m.group, m.index, m.pop)), Some((1, 0, 5)));
    }

    #[test]
    fn test_a_group_closes_when_its_surfaces_would_cover_more_than_the_budget() {
        let ops: Vec<Op> = (0..5).flat_map(|_| [push(10, 10), pop(Some(BLUR))]).collect();
        let b = build(&ops, 250);
        assert_eq!((0..b.groups()).map(|g| b.group(g).len()).collect::<Vec<_>>(), vec![2, 2, 1]);
        // A surface bigger than the budget is a group of its own.
        let big = [push(100, 100), pop(Some(BLUR)), push(1, 1), pop(Some(BLUR))];
        assert_eq!(build(&big, 50).groups(), 2);
    }

    #[test]
    fn test_the_buffers_are_reused_and_a_new_build_forgets_the_old_one() {
        let mut b = SurfaceBatches::default();
        b.build([push(2, 2), pop(Some(BLUR))].into_iter(), 100);
        assert_eq!(b.groups(), 1);
        b.build([Op::Draw].into_iter(), 100);
        assert_eq!((b.groups(), b.member(0), b.group(0).len()), (0, None, 0));
    }
}
