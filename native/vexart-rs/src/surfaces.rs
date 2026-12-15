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

/// The size of the view a surface is drawn in, or `None` when it is drawn onto a target of its own.
///
/// A view is drawn with the exact variant of the engine's paint shaders and a target of its own
/// with the interpolated one, so the two are not byte for byte the same picture. Which one a
/// surface gets therefore decides its pixels, and it must be a function of the surface alone: its
/// size and the ops inside it (`ops`, from after its `Op::Push` up to its `Op::Pop`), never the
/// frame's size, the surfaces beside it, how many there are, nor what the atlas holds. Then a
/// surface has the same pixels whether the frame is repainted whole or in part, and whatever else
/// is on screen with it.
///
/// A surface is drawn in a view when all it holds is plain draws and pictures: a nested surface,
/// a backdrop or a clip needs a pass or a texture of its own, which a view has not. A surface with
/// no area has nothing to draw in a view.
pub(crate) fn view_size(push: Op, mut ops: impl Iterator<Item = Op>) -> Option<(u32, u32)> {
    let Op::Push { w, h } = push else { return None };
    let plain = ops.all(|op| matches!(op, Op::Draw | Op::Image { .. }));
    (plain && w > 0 && h > 0).then_some((w, h))
}

/// A cell of an atlas page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cell {
    /// The page (one atlas target) the cell is in.
    pub(crate) page: usize,
    /// `[x, y, w, h]` in the page.
    pub(crate) rect: [u32; 4],
}

/// Where the surfaces of a group sit in the cells of atlas targets: `cells[i]` is the cell of
/// `sizes[i]`, or `None` exactly when `sizes[i]` is `None` (see [`view_size`]); `pages` are the
/// atlas sizes.
///
/// The atlas is the engine's view feature ([`vexart_core::Context::create_target_view`]): every
/// surface of a filter batch is drawn into its cell of one target in one render pass, instead of
/// one target and pass each. Cells touch: a view clips what is drawn in it to its rectangle and
/// every filter pass reads only its own surface's rectangle, so nothing is needed between them.
/// Cells are laid out in shelves (rows) in order, before anything is drawn, in pages no wider and
/// no taller than `limit` (the larger side of the main target, so an atlas is not a bigger texture
/// than the frame already needs). A surface that does not fit what is left of a page starts the
/// next page, and one larger than `limit` has a page of its own of exactly its size: where a
/// surface goes decides only which texture it is drawn in, never whether it is drawn in a view,
/// because that would make its pixels depend on its neighbours.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Atlas {
    pub(crate) cells: Vec<Option<Cell>>,
    pub(crate) pages: Vec<(u32, u32)>,
}

impl Atlas {
    pub(crate) fn pack(sizes: &[Option<(u32, u32)>], limit: u32) -> Self {
        let mut atlas = Self { cells: Vec::with_capacity(sizes.len()), pages: Vec::new() };
        // The shelf cursor of the page being filled: where the next cell goes on the current shelf,
        // the top of the shelf and its height. `None` when the next cell opens a page.
        let mut cursor: Option<(u32, u32, u32)> = None;
        for size in sizes {
            let Some(&(w, h)) = size.as_ref() else {
                atlas.cells.push(None);
                continue;
            };
            if w > limit || h > limit {
                atlas.cells.push(Some(Cell { page: atlas.pages.len(), rect: [0, 0, w, h] }));
                atlas.pages.push((w, h));
                cursor = None;
                continue;
            }
            // On the current shelf, else on a new shelf below it, else on a new page.
            let spot = cursor.and_then(|(x, y, shelf)| {
                if x + w <= limit && y + h <= limit {
                    Some((x, y, shelf))
                } else if y + shelf + h <= limit {
                    Some((0, y + shelf, 0))
                } else {
                    None
                }
            });
            let (x, y, shelf) = spot.unwrap_or_else(|| {
                atlas.pages.push((0, 0));
                (0, 0, 0)
            });
            let page = atlas.pages.len() - 1;
            atlas.cells.push(Some(Cell { page, rect: [x, y, w, h] }));
            let extent = &mut atlas.pages[page];
            *extent = (extent.0.max(x + w), extent.1.max(y + h));
            cursor = Some((x + w, y, shelf.max(h)));
        }
        atlas
    }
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

    fn overlap(a: [u32; 4], b: [u32; 4]) -> bool {
        a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
    }

    /// A deterministic spread of sizes, some of them `None`.
    fn sizes(n: u32, seed: u32) -> Vec<Option<(u32, u32)>> {
        (0..n).map(|i| (!(i + seed).is_multiple_of(7)).then_some((20 + ((i + seed) * 37) % 90, 10 + ((i + seed) * 53) % 70))).collect()
    }

    #[test]
    fn test_cells_fill_shelves_and_do_not_overlap_or_leave_their_page() {
        let sizes = sizes(40, 0);
        let atlas = Atlas::pack(&sizes, 200);
        assert!(atlas.pages.len() > 1, "forty surfaces of this size do not fit one page of 200");
        let placed: Vec<Cell> = atlas.cells.iter().flatten().copied().collect();
        for (i, a) in placed.iter().enumerate() {
            let (pw, ph) = atlas.pages[a.page];
            assert!(a.rect[0] + a.rect[2] <= pw && a.rect[1] + a.rect[3] <= ph && pw <= 200 && ph <= 200);
            for b in placed[i + 1..].iter().filter(|b| b.page == a.page) {
                assert!(!overlap(a.rect, b.rect), "{a:?} overlaps {b:?}");
            }
        }
        // Each page is exactly as big as what is in it, and each cell has the size asked for.
        for (page, &(pw, ph)) in atlas.pages.iter().enumerate() {
            let own: Vec<&Cell> = placed.iter().filter(|c| c.page == page).collect();
            assert_eq!(pw, own.iter().map(|c| c.rect[0] + c.rect[2]).max().unwrap_or(0));
            assert_eq!(ph, own.iter().map(|c| c.rect[1] + c.rect[3]).max().unwrap_or(0));
        }
        for (cell, size) in atlas.cells.iter().zip(&sizes) {
            assert_eq!(cell.map(|c| (c.rect[2], c.rect[3])), *size);
        }
    }

    #[test]
    fn test_a_surface_larger_than_the_limit_has_a_page_of_exactly_its_size() {
        let atlas = Atlas::pack(&[Some((10, 10)), None, Some((300, 5)), Some((5, 300)), Some((10, 10))], 100);
        assert_eq!(
            atlas.cells,
            vec![
                Some(Cell { page: 0, rect: [0, 0, 10, 10] }),
                None,
                Some(Cell { page: 1, rect: [0, 0, 300, 5] }),
                Some(Cell { page: 2, rect: [0, 0, 5, 300] }),
                Some(Cell { page: 3, rect: [0, 0, 10, 10] }),
            ]
        );
        assert_eq!(atlas.pages, vec![(10, 10), (300, 5), (5, 300), (10, 10)]);
    }

    #[test]
    fn test_a_full_page_starts_the_next_one_and_keeps_taking_cells() {
        let atlas = Atlas::pack(&[Some((60, 60)), Some((60, 60)), Some((60, 60)), Some((30, 30))], 100);
        // One per shelf, a shelf of 60 does not fit twice in 100: a page each, and the small one
        // goes after the third on its page.
        let pages: Vec<usize> = atlas.cells.iter().flatten().map(|c| c.page).collect();
        assert_eq!(pages, vec![0, 1, 2, 2]);
        assert_eq!(atlas.cells[3], Some(Cell { page: 2, rect: [60, 0, 30, 30] }));
    }

    #[test]
    fn test_an_empty_group_has_no_atlas() {
        assert_eq!(Atlas::pack(&[], 100), Atlas::default());
        assert_eq!(Atlas::pack(&[None], 100), Atlas { cells: vec![None], pages: vec![] });
    }

    /// Whether a surface is drawn in a view is decided by the surface alone: whatever else is in
    /// the batch, in whatever order, however many, however small the page limit (which follows the
    /// frame's size), a surface that is `Some` in the sizes is in a cell and one that is `None` is not.
    /// That is what keeps a surface's pixels the same in a partial frame and a whole one.
    #[test]
    fn test_the_choice_between_a_view_and_a_target_of_its_own_depends_on_the_surface_only() {
        for limit in [1, 7, 64, 100, 257, 4096] {
            for n in [0, 1, 2, 5, 40] {
                for seed in 0..4 {
                    let asked = sizes(n, seed);
                    let atlas = Atlas::pack(&asked, limit);
                    for (cell, size) in atlas.cells.iter().zip(&asked) {
                        assert_eq!(cell.is_some(), size.is_some(), "limit {limit}, {n} surfaces, seed {seed}");
                    }
                    // Each surface alone gets the same answer as in the batch.
                    for size in &asked {
                        assert_eq!(Atlas::pack(&[*size], limit).cells[0].is_some(), size.is_some());
                    }
                }
            }
        }
    }

    #[test]
    fn test_what_a_surface_holds_decides_whether_it_is_drawn_in_a_view_and_nothing_else_does() {
        let push = Op::Push { w: 30, h: 20 };
        let image = Op::Image { rect: [0.0; 4], image: vexart_core::ImageId::from_raw(1), fit: [0.0; 2], radius: 0.0, opacity: 1.0 };
        let pop = Op::Pop { corners: [[0.0; 2]; 4], radii: [0.0; 4], filter: None, opacity: 1.0 };
        let plain = [Op::Draw, image, Op::Draw];
        assert_eq!(view_size(push, plain.into_iter()), Some((30, 20)));
        assert_eq!(view_size(push, std::iter::empty()), Some((30, 20)), "an empty surface is plain");
        // The same ops surrounded by anything else give the same answer: the function sees only the surface.
        assert_eq!(view_size(push, plain.into_iter().chain([Op::Draw])), Some((30, 20)));
        // A nested surface, or anything else that needs a pass or a texture of its own, is not in a view.
        assert_eq!(view_size(push, [Op::Draw, push, Op::Draw, pop].into_iter()), None);
        assert_eq!(view_size(push, [Op::Draw, pop].into_iter()), None);
        // Nothing to draw in a surface without area; and only a push starts one.
        assert_eq!(view_size(Op::Push { w: 0, h: 20 }, plain.into_iter()), None);
        assert_eq!(view_size(Op::Push { w: 30, h: 0 }, plain.into_iter()), None);
        assert_eq!(view_size(Op::Draw, plain.into_iter()), None);
    }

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
