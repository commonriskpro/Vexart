// native/vexart-core/src/composite/damage.rs
// Damage rectangles of the retained final target: the geometry the partial-emission mode
// plans with (merge policy, area threshold) and the per-target ledger of what changed since
// the terminal last saw the target. Pure data and arithmetic; no GPU access.

/// An axis-aligned pixel rectangle in a target's coordinates (origin top-left, y down).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PixelRect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl PixelRect {
    pub const fn new(x: u32, y: u32, w: u32, h: u32) -> Self {
        Self { x, y, w, h }
    }

    /// The whole of a `width` x `height` target.
    pub const fn whole(width: u32, height: u32) -> Self {
        Self { x: 0, y: 0, w: width, h: height }
    }

    pub const fn is_empty(&self) -> bool {
        self.w == 0 || self.h == 0
    }

    pub fn area(&self) -> u64 {
        u64::from(self.w) * u64::from(self.h)
    }

    /// Exclusive right edge (saturating).
    pub fn right(&self) -> u32 {
        self.x.saturating_add(self.w)
    }

    /// Exclusive bottom edge (saturating).
    pub fn bottom(&self) -> u32 {
        self.y.saturating_add(self.h)
    }

    /// The part of `self` inside a `width` x `height` target; `None` when nothing is left.
    pub fn clamped(&self, width: u32, height: u32) -> Option<Self> {
        let x = self.x.min(width);
        let y = self.y.min(height);
        let right = self.right().min(width);
        let bottom = self.bottom().min(height);
        let rect = Self { x, y, w: right - x, h: bottom - y };
        (!rect.is_empty()).then_some(rect)
    }

    /// The smallest rectangle containing both.
    pub fn union(&self, other: &Self) -> Self {
        if self.is_empty() {
            return *other;
        }
        if other.is_empty() {
            return *self;
        }
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Self { x, y, w: self.right().max(other.right()) - x, h: self.bottom().max(other.bottom()) - y }
    }

    /// Whether the two share at least one pixel.
    pub fn overlaps(&self, other: &Self) -> bool {
        !self.is_empty()
            && !other.is_empty()
            && self.x < other.right()
            && other.x < self.right()
            && self.y < other.bottom()
            && other.y < self.bottom()
    }
}

/// What a patch frame and a whole frame cost, in the units the planner compares them in. The
/// planner has no thresholds of its own: every decision (merge two rectangles, send a frame
/// whole) is "which of the two options costs less under these three numbers".
///
/// * A frame sent as patches pays `rect_ns` for every rectangle (a render-pass scissor, a
///   compute slice, a shared-memory segment created, mapped, written and unlinked by the
///   terminal, an escape sequence) and `patch_pixel_ps` for every pixel of every rectangle
///   (recomposed, unpremultiplied and read back, copied into the segment, copied again by the
///   terminal).
/// * A whole frame pays `full_pixel_ps` for every pixel of the target (read back, hashed
///   while it is copied, copied by the terminal) and nothing per rectangle.
///
/// The defaults are measured (producer wall clock plus the CPU of an emulated SHM consumer, on an
/// Apple M-series GPU, 1920x1080, SHM ring): 7.4 us per rectangle, 1.85 ns per patched pixel,
/// 0.80 ns per pixel of a whole frame. `full_pixel_ps` is net of the fixed cost a patch frame
/// pays as well, so the two sides of the comparison are what differs between the options. How
/// they were measured and how to repeat it is in `docs/NATIVE-ENGINE.md` (6.5, "The patch-or-whole decision").
/// A terminal or machine whose costs differ materially can pass its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DamagePolicy {
    /// Fixed cost of one more patch rectangle, in nanoseconds.
    pub rect_ns: u32,
    /// Cost of one pixel of a patch rectangle, in picoseconds.
    pub patch_pixel_ps: u32,
    /// Cost of one pixel of a whole frame, in picoseconds.
    pub full_pixel_ps: u32,
}

impl Default for DamagePolicy {
    fn default() -> Self {
        Self { rect_ns: 7_400, patch_pixel_ps: 1_850, full_pixel_ps: 800 }
    }
}

impl DamagePolicy {
    fn rect_ps(&self) -> i64 {
        i64::from(self.rect_ns) * 1_000
    }

    /// Cost of presenting exactly `rects` as patches, in picoseconds.
    pub(crate) fn patch_cost_ps(&self, rects: &[PixelRect]) -> u64 {
        let pixels: u64 = rects.iter().map(PixelRect::area).sum();
        rects.len() as u64 * self.rect_ps() as u64 + pixels * u64::from(self.patch_pixel_ps)
    }

    /// Cost of presenting a `width` x `height` target whole, in picoseconds.
    pub(crate) fn full_cost_ps(&self, width: u32, height: u32) -> u64 {
        u64::from(width) * u64::from(height) * u64::from(self.full_pixel_ps)
    }

    /// Whether patching `rects` costs no more than a whole frame of the target (a tie goes to
    /// the patches: the terminal is sent fewer bytes).
    pub(crate) fn patching_wins(&self, rects: &[PixelRect], width: u32, height: u32) -> bool {
        self.patch_cost_ps(rects) <= self.full_cost_ps(width, height)
    }

    /// What merging `a` and `b` into their bounding box saves, in picoseconds (negative: it
    /// costs). One rectangle fewer saves `rect_ns`; the pixels they have in common are no
    /// longer sent twice (a saving); the pixels of the box that belong to neither are sent
    /// without need (a cost). Exact, in integers, so the decision is reproducible.
    fn merge_gain_ps(&self, a: &PixelRect, b: &PixelRect) -> i64 {
        let separate = a.area() + b.area();
        let merged = a.union(b).area();
        self.rect_ps() + (separate as i64 - merged as i64) * i64::from(self.patch_pixel_ps)
    }
}

/// What a frame's damage resolved to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DamagePlan {
    /// Nothing changed.
    Nothing,
    /// These rectangles cover all damage and cost less than a whole frame.
    Rects(Vec<PixelRect>),
    /// Too much changed: emit the whole frame.
    Full,
}

/// Merge `rects` (already inside the target) while merging two of them saves cost under
/// `policy`, always taking the pair that saves most (agglomerative: a merge can make the next
/// one cheaper or dearer, so the pairs are re-ranked after each). The result covers every input
/// pixel, since merging only grows a rectangle, and keeps the input order of what survives.
///
/// Each rectangle remembers its best partner; a merge refreshes only the rectangles whose
/// partner it touched, so a frame of k rectangles costs O(k^2) once and O(k) per merge.
pub(crate) fn merge_rects(rects: &mut Vec<PixelRect>, policy: DamagePolicy) {
    rects.retain(|rect| !rect.is_empty());
    let count = rects.len();
    if count < 2 {
        return;
    }
    let mut alive = vec![true; count];
    let best_partner = |rects: &[PixelRect], alive: &[bool], i: usize| -> Option<(i64, usize)> {
        (0..rects.len())
            .filter(|&j| j != i && alive[j])
            .map(|j| (policy.merge_gain_ps(&rects[i], &rects[j]), j))
            .max_by_key(|&(gain, _)| gain)
    };
    let mut best: Vec<Option<(i64, usize)>> = (0..count).map(|i| best_partner(rects, &alive, i)).collect();
    loop {
        let top = (0..count)
            .filter(|&i| alive[i])
            .filter_map(|i| best[i].map(|(gain, j)| (gain, i, j)))
            .max_by_key(|&(gain, _, _)| gain);
        let Some((gain, i, j)) = top else { break };
        if gain <= 0 {
            break;
        }
        rects[i] = rects[i].union(&rects[j]);
        alive[j] = false;
        best[j] = None;
        best[i] = best_partner(rects, &alive, i);
        for k in (0..count).filter(|&k| alive[k] && k != i) {
            match best[k] {
                Some((_, partner)) if partner == i || partner == j => best[k] = best_partner(rects, &alive, k),
                held => {
                    let gain = policy.merge_gain_ps(&rects[k], &rects[i]);
                    if held.is_none_or(|(held_gain, _)| gain > held_gain) {
                        best[k] = Some((gain, i));
                    }
                }
            }
        }
    }
    let mut keep = alive.into_iter();
    rects.retain(|_| keep.next().unwrap_or(false));
}

/// Resolve `damage` for a `width` x `height` target under `policy`: nothing, the merged
/// rectangles when presenting them costs less than a whole frame, or the whole frame.
pub(crate) fn plan_damage(damage: &[PixelRect], width: u32, height: u32, policy: DamagePolicy) -> DamagePlan {
    let mut rects: Vec<PixelRect> = damage.iter().filter_map(|rect| rect.clamped(width, height)).collect();
    if rects.is_empty() {
        return DamagePlan::Nothing;
    }
    merge_rects(&mut rects, policy);
    if !policy.patching_wins(&rects, width, height) {
        return DamagePlan::Full;
    }
    DamagePlan::Rects(rects)
}

/// What changed in a target since the terminal last showed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Pending {
    /// Anything may differ: the next emission is a full frame.
    Full,
    /// Only these (merged) rectangles differ; empty means the terminal is up to date.
    Rects(Vec<PixelRect>),
}

/// Per-target record the partial-emission mode keeps.
///
/// `retained` says the target's pixels are exactly the composite of the last
/// `recompose`: a precondition for recompositing only damaged parts of it. Anything else that
/// could write the target (`begin_layer` by a caller, a dispatch, ...) calls `invalidate`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DamageLedger {
    retained: bool,
    pending: Pending,
}

impl Default for DamageLedger {
    fn default() -> Self {
        Self { retained: false, pending: Pending::Full }
    }
}

impl DamageLedger {
    /// Something other than `recompose` may have written the target.
    pub(crate) fn invalidate(&mut self) {
        self.retained = false;
        self.pending = Pending::Full;
    }

    pub(crate) fn is_retained(&self) -> bool {
        self.retained
    }

    /// The whole target was recomposed from scratch.
    pub(crate) fn recomposed_fully(&mut self) {
        self.retained = true;
        self.pending = Pending::Full;
    }

    /// Only `rects` were recomposed over the retained pixels.
    pub(crate) fn recomposed_damage(&mut self, rects: &[PixelRect], width: u32, height: u32, policy: DamagePolicy) {
        debug_assert!(self.retained, "a damaged recompose needs a retained target");
        if let Pending::Rects(pending) = &mut self.pending {
            pending.extend_from_slice(rects);
            merge_rects(pending, policy);
            if !policy.patching_wins(pending, width, height) {
                self.pending = Pending::Full;
            }
        }
    }

    pub(crate) fn pending(&self) -> &Pending {
        &self.pending
    }

    /// The terminal now shows the target.
    pub(crate) fn emitted(&mut self) {
        if self.retained {
            self.pending = Pending::Rects(Vec::new());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A rectangle costs as much as 1000 pixels of patch, and a patch pixel costs as much as a
    /// pixel of a whole frame: round numbers, so every boundary below is easy to read.
    const POLICY: DamagePolicy = DamagePolicy { rect_ns: 1_000, patch_pixel_ps: 1_000, full_pixel_ps: 1_000 };

    fn covers(rects: &[PixelRect], original: &[PixelRect]) -> bool {
        original.iter().all(|piece| {
            (piece.y..piece.bottom()).all(|y| {
                (piece.x..piece.right()).all(|x| rects.iter().any(|r| x >= r.x && x < r.right() && y >= r.y && y < r.bottom()))
            })
        })
    }

    fn merged(input: &[PixelRect], policy: DamagePolicy) -> Vec<PixelRect> {
        let mut rects = input.to_vec();
        merge_rects(&mut rects, policy);
        rects
    }

    #[test]
    fn test_clamped_drops_outside_and_trims_edges() {
        assert_eq!(PixelRect::new(90, 90, 50, 50).clamped(100, 100), Some(PixelRect::new(90, 90, 10, 10)));
        assert_eq!(PixelRect::new(100, 0, 5, 5).clamped(100, 100), None);
        assert_eq!(PixelRect::new(0, 0, 0, 5).clamped(100, 100), None);
        assert_eq!(PixelRect::new(u32::MAX - 1, 0, 9, 5).clamped(100, 100), None);
    }

    #[test]
    fn test_nothing_when_no_damage_survives_clamping() {
        assert_eq!(plan_damage(&[], 100, 100, POLICY), DamagePlan::Nothing);
        assert_eq!(plan_damage(&[PixelRect::new(500, 500, 4, 4)], 100, 100, POLICY), DamagePlan::Nothing);
    }

    /// Merging two rectangles costs the pixels of the box that belong to neither and saves one
    /// rectangle: at a gap of exactly one rectangle's worth (1000 pixels) it is a tie and they
    /// stay apart, one pixel less and they merge.
    #[test]
    fn test_merge_happens_exactly_when_the_gap_costs_less_than_a_rectangle() {
        // Two 10x10 rectangles side by side with a gap 10 pixels wide: waste = 10 x 10 = 100.
        let (a, b) = (PixelRect::new(0, 0, 10, 10), PixelRect::new(20, 0, 10, 10));
        assert_eq!(merged(&[a, b], POLICY), vec![PixelRect::new(0, 0, 30, 10)]);
        // A gap of 100 between 100x10 rectangles wastes 100 x 10 = 1000 pixels: a tie, so apart.
        let (a, b) = (PixelRect::new(0, 0, 100, 10), PixelRect::new(200, 0, 100, 10));
        assert_eq!(merged(&[a, b], POLICY), vec![a, b]);
        // A gap of 99 wastes 990 pixels: merge.
        let b = PixelRect::new(199, 0, 100, 10);
        assert_eq!(merged(&[a, b], POLICY), vec![PixelRect::new(0, 0, 299, 10)]);
    }

    #[test]
    fn test_touching_and_overlapping_rects_always_merge_when_they_waste_nothing() {
        let touching = [PixelRect::new(0, 0, 50, 50), PixelRect::new(50, 0, 50, 50)];
        assert_eq!(merged(&touching, POLICY), vec![PixelRect::new(0, 0, 100, 50)]);
        // Overlapping rectangles that are a union without waste (a row of three, each over the next).
        let chain = [PixelRect::new(0, 0, 60, 40), PixelRect::new(50, 0, 60, 40), PixelRect::new(100, 0, 60, 40)];
        assert_eq!(merged(&chain, POLICY), vec![PixelRect::new(0, 0, 160, 40)]);
    }

    /// An L of two thin overlapping bars wastes a whole box: the planner keeps the bars apart
    /// (the shared pixels are sent twice, which costs 1 pixel here) instead of merging them.
    #[test]
    fn test_overlapping_bars_that_would_waste_a_box_stay_apart() {
        let (horizontal, vertical) = (PixelRect::new(0, 50, 1000, 4), PixelRect::new(500, 0, 4, 1000));
        let rects = merged(&[horizontal, vertical], POLICY);
        assert_eq!(rects.len(), 2);
        assert!(covers(&rects, &[horizontal, vertical]));
    }

    #[test]
    fn test_a_merge_can_make_the_next_one_worth_it() {
        // a and c are 100 apart (too much waste for a pair), b sits between them and merges with
        // each: after a+b, the box reaches c with no more gap.
        let (a, b, c) = (PixelRect::new(0, 0, 100, 10), PixelRect::new(100, 0, 20, 10), PixelRect::new(120, 0, 100, 10));
        assert_eq!(merged(&[a, c, b], POLICY), vec![PixelRect::new(0, 0, 220, 10)]);
    }

    /// Whatever the input: every pixel stays covered, the result is never longer, and no pair of
    /// survivors is still worth merging (the loop ran to its fixed point).
    #[test]
    fn test_merge_covers_the_input_and_leaves_no_profitable_pair() {
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = |bound: u32| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 11) as u32 % bound
        };
        for _ in 0..200 {
            let count = 1 + next(24) as usize;
            let input: Vec<PixelRect> = (0..count).map(|_| PixelRect::new(next(180), next(120), 1 + next(40), 1 + next(30))).collect();
            let rects = merged(&input, POLICY);
            assert!(rects.len() <= input.len());
            assert!(covers(&rects, &input), "{input:?} -> {rects:?}");
            for (i, a) in rects.iter().enumerate() {
                for b in &rects[i + 1..] {
                    assert!(POLICY.merge_gain_ps(a, b) <= 0, "{a:?} and {b:?} are still worth merging");
                }
            }
        }
    }

    #[test]
    fn test_empty_rects_are_dropped_and_one_rect_is_untouched() {
        assert_eq!(merged(&[PixelRect::new(5, 5, 0, 9), PixelRect::new(1, 1, 3, 3)], POLICY), vec![PixelRect::new(1, 1, 3, 3)]);
        assert_eq!(merged(&[], POLICY), vec![]);
    }

    /// The decision is "cost of the patches against cost of the frame", with the rectangle
    /// charged: on a 100x100 target (10000 pixel-costs) one rectangle of 8999 pixels plus its
    /// 1000 is a tie (patches), one pixel more is a whole frame.
    #[test]
    fn test_patching_wins_exactly_when_it_costs_no_more_than_the_whole_frame() {
        let (w, h) = (100, 100);
        assert!(matches!(plan_damage(&[PixelRect::new(0, 0, 100, 90)], w, h, POLICY), DamagePlan::Rects(_)));
        assert_eq!(plan_damage(&[PixelRect::new(0, 0, 100, 91)], w, h, POLICY), DamagePlan::Full);
        // 9000 pixels + 1000 for the rectangle is the tie.
        assert!(matches!(plan_damage(&[PixelRect::new(0, 0, 100, 90)], w, h, POLICY), DamagePlan::Rects(_)));
        // Two rectangles cost two rectangles: 4000 + 4000 + 2 x 1000 is a tie again, one pixel more is not.
        let apart = [PixelRect::new(0, 0, 40, 100), PixelRect::new(60, 0, 40, 100)];
        assert!(matches!(plan_damage(&apart, w, h, POLICY), DamagePlan::Rects(_)));
        let over = [PixelRect::new(0, 0, 40, 100), PixelRect::new(59, 0, 41, 100)];
        assert_eq!(plan_damage(&over, w, h, POLICY), DamagePlan::Full);
    }

    /// Each rectangle is charged, so a few pixels in two far corners cost more than a frame when a
    /// rectangle is dear (9000 pixels' worth on a 10000-pixel target), though one rectangle does not.
    #[test]
    fn test_the_fixed_cost_of_rectangles_can_outweigh_a_frame() {
        let dear = DamagePolicy { rect_ns: 9_000, ..POLICY };
        let corners = [PixelRect::new(0, 0, 1, 1), PixelRect::new(99, 99, 1, 1)];
        assert_eq!(merged(&corners, dear).len(), 2, "the box between them is 9998 pixels: dearer than a rectangle");
        assert_eq!(plan_damage(&corners, 100, 100, dear), DamagePlan::Full);
        assert!(matches!(plan_damage(&corners[..1], 100, 100, dear), DamagePlan::Rects(_)));
        // The same corners cost almost nothing when rectangles are cheap.
        assert!(matches!(plan_damage(&corners, 100, 100, POLICY), DamagePlan::Rects(rects) if rects.len() == 2));
    }

    /// A policy that charges nothing per rectangle and twice per pixel is the old "half of the
    /// target" rule: on 1920x1080 exactly 1920x540 patches, one row more is a whole frame.
    #[test]
    fn test_the_old_half_rule_is_one_policy() {
        let half = DamagePolicy { rect_ns: 0, patch_pixel_ps: 2_000, full_pixel_ps: 1_000 };
        assert!(matches!(plan_damage(&[PixelRect::new(0, 0, 1920, 540)], 1920, 1080, half), DamagePlan::Rects(_)));
        assert_eq!(plan_damage(&[PixelRect::new(0, 0, 1920, 541)], 1920, 1080, half), DamagePlan::Full);
    }

    #[test]
    fn test_ledger_accumulates_until_emitted_and_degrades_to_full() {
        let mut ledger = DamageLedger::default();
        assert_eq!(*ledger.pending(), Pending::Full);
        ledger.recomposed_fully();
        assert!(ledger.is_retained());
        ledger.emitted();
        assert_eq!(*ledger.pending(), Pending::Rects(vec![]));
        let (w, h) = (1920, 1080);
        let default = DamagePolicy::default();
        ledger.recomposed_damage(&[PixelRect::new(0, 0, 10, 10)], w, h, default);
        ledger.recomposed_damage(&[PixelRect::new(1500, 900, 10, 10)], w, h, default);
        assert_eq!(*ledger.pending(), Pending::Rects(vec![PixelRect::new(0, 0, 10, 10), PixelRect::new(1500, 900, 10, 10)]));
        ledger.recomposed_damage(&[PixelRect::whole(w, h)], w, h, default);
        assert_eq!(*ledger.pending(), Pending::Full);
        ledger.recomposed_damage(&[PixelRect::new(0, 0, 4, 4)], w, h, default);
        assert_eq!(*ledger.pending(), Pending::Full, "Full is sticky until the frame is emitted");
        ledger.invalidate();
        assert!(!ledger.is_retained());
        ledger.emitted();
        assert_eq!(*ledger.pending(), Pending::Full, "an invalid target never reports itself up to date");
    }

    /// What accumulates between emissions follows the same rule as one frame's damage: damage
    /// that is cheap frame by frame becomes a whole frame once the sum is not.
    #[test]
    fn test_ledger_applies_the_frame_rule_to_the_sum() {
        let half = DamagePolicy { rect_ns: 0, patch_pixel_ps: 2_000, full_pixel_ps: 1_000 };
        let mut ledger = DamageLedger::default();
        ledger.recomposed_fully();
        ledger.emitted();
        ledger.recomposed_damage(&[PixelRect::new(0, 0, 1920, 540)], 1920, 1080, half);
        assert!(matches!(ledger.pending(), Pending::Rects(_)));
        ledger.recomposed_damage(&[PixelRect::new(0, 540, 1, 1)], 1920, 1080, half);
        assert_eq!(*ledger.pending(), Pending::Full);
    }
}
