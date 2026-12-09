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

/// Pixels of waste (bounding box minus the two rectangles) below which merging two
/// rectangles is cheaper than a second patch command: a patch costs a header, an extra
/// zlib/SHM segment and a terminal-side upload, worth roughly this many pixels of payload.
pub(crate) const MERGE_WASTE_PIXELS: u64 = 8192;

/// How damage is turned into patches. Part of `PartialEmit` (see `kitty::partial`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DamagePolicy {
    /// Most patch commands one frame may use. Rectangles beyond this are merged.
    pub max_rects: u8,
    /// Total damaged area, as a percentage of the target, above which the whole frame is
    /// emitted instead: past this point the readback, compression and terminal-side upload
    /// of the patches approach a full frame's cost and a single full transmit is simpler.
    pub max_area_percent: u8,
    /// Pixels of waste (the box around the rectangles minus the rectangles) above which each
    /// rectangle is read back on its own instead of reading the box. A readback has a fixed
    /// cost (about 0.55 ms: submit, map, wait) and a per-pixel one (about 0.8 ns); the box wins
    /// while the gap is cheaper than another readback. Measured on a 1920x1080 target with
    /// `examples/partial_sweep.rs`: two rectangles read as one box up to a waste of about 1.4M
    /// pixels, one by one beyond ~1.5M.
    pub split_readback_pixels: u32,
}

impl Default for DamagePolicy {
    fn default() -> Self {
        Self { max_rects: 3, max_area_percent: 50, split_readback_pixels: 1_500_000 }
    }
}

/// How the pixels of a frame's patches are read from the GPU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReadbackPlan {
    /// One readback of the bounding box of all rectangles.
    Union(PixelRect),
    /// One readback per rectangle.
    PerRect,
}

/// Choose between reading the box around `rects` and reading each of them (`rects` is non-empty).
pub(crate) fn plan_readback(rects: &[PixelRect], policy: DamagePolicy) -> ReadbackPlan {
    let bounds = rects.iter().skip(1).fold(rects[0], |all, rect| all.union(rect));
    let waste = bounds.area().saturating_sub(rects.iter().map(PixelRect::area).sum());
    if rects.len() > 1 && waste > u64::from(policy.split_readback_pixels) {
        ReadbackPlan::PerRect
    } else {
        ReadbackPlan::Union(bounds)
    }
}

/// What a frame's damage resolved to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DamagePlan {
    /// Nothing changed.
    Nothing,
    /// These disjoint rectangles, at most `max_rects` of them, cover all damage.
    Rects(Vec<PixelRect>),
    /// Too much changed: emit the whole frame.
    Full,
}

/// Merge `rects` (already inside the target) until they are disjoint, wasteful gaps are
/// closed and at most `max_rects` remain. The result always covers every input pixel:
/// merging only ever grows a rectangle.
pub(crate) fn merge_rects(rects: &mut Vec<PixelRect>, max_rects: usize) {
    rects.retain(|rect| !rect.is_empty());
    let max_rects = max_rects.max(1);
    // Phase 1: overlapping rectangles and cheap merges, to a fixed point (a merge can make
    // the grown rectangle overlap a third one).
    loop {
        let mut merged = false;
        'search: for i in 0..rects.len() {
            for j in (i + 1)..rects.len() {
                let (a, b) = (rects[i], rects[j]);
                let union = a.union(&b);
                let waste = union.area().saturating_sub(a.area() + b.area());
                if a.overlaps(&b) || waste <= MERGE_WASTE_PIXELS {
                    rects[i] = union;
                    rects.swap_remove(j);
                    merged = true;
                    break 'search;
                }
            }
        }
        if !merged {
            break;
        }
    }
    // Phase 2: over the cap, merge the pair whose bounding box wastes the least.
    while rects.len() > max_rects {
        let mut best = (0usize, 1usize, u64::MAX);
        for i in 0..rects.len() {
            for j in (i + 1)..rects.len() {
                let waste = rects[i].union(&rects[j]).area().saturating_sub(rects[i].area() + rects[j].area());
                if waste < best.2 {
                    best = (i, j, waste);
                }
            }
        }
        let (i, j, _) = best;
        rects[i] = rects[i].union(&rects[j]);
        rects.swap_remove(j);
        // A bigger rectangle may now overlap another one: re-run phase 1's overlap rule.
        let mut k = 0;
        while k < rects.len() {
            let mut grew = false;
            for other in 0..rects.len() {
                if other != k && rects[k].overlaps(&rects[other]) {
                    rects[k] = rects[k].union(&rects[other]);
                    rects.swap_remove(other);
                    grew = true;
                    break;
                }
            }
            if !grew {
                k += 1;
            }
        }
    }
}

/// Resolve `damage` for a `width` x `height` target under `policy`.
pub(crate) fn plan_damage(damage: &[PixelRect], width: u32, height: u32, policy: DamagePolicy) -> DamagePlan {
    let mut rects: Vec<PixelRect> = damage.iter().filter_map(|rect| rect.clamped(width, height)).collect();
    if rects.is_empty() {
        return DamagePlan::Nothing;
    }
    merge_rects(&mut rects, usize::from(policy.max_rects));
    let area: u64 = rects.iter().map(PixelRect::area).sum();
    let total = u64::from(width) * u64::from(height);
    if area * 100 > total * u64::from(policy.max_area_percent) {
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
            merge_rects(pending, usize::from(policy.max_rects));
            let area: u64 = pending.iter().map(PixelRect::area).sum();
            let total = u64::from(width) * u64::from(height);
            if area * 100 > total * u64::from(policy.max_area_percent) {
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

    const POLICY: DamagePolicy = DamagePolicy { max_rects: 3, max_area_percent: 50, split_readback_pixels: 1_500_000 };

    #[test]
    fn test_readback_reads_the_box_around_close_rects_and_each_of_distant_ones() {
        let near = [PixelRect::new(0, 0, 100, 50), PixelRect::new(120, 0, 100, 50)];
        assert_eq!(plan_readback(&near, POLICY), ReadbackPlan::Union(PixelRect::new(0, 0, 220, 50)));
        let far = [PixelRect::new(0, 0, 100, 50), PixelRect::new(1800, 1000, 100, 50)];
        assert_eq!(plan_readback(&far, POLICY), ReadbackPlan::PerRect);
        let single = [PixelRect::new(5, 5, 1000, 700)];
        assert_eq!(plan_readback(&single, POLICY), ReadbackPlan::Union(single[0]));
    }

    fn covers(rects: &[PixelRect], original: &[PixelRect]) -> bool {
        original.iter().all(|piece| {
            (piece.y..piece.bottom()).all(|y| {
                (piece.x..piece.right()).all(|x| rects.iter().any(|r| x >= r.x && x < r.right() && y >= r.y && y < r.bottom()))
            })
        })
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

    #[test]
    fn test_overlapping_rects_merge_and_far_ones_stay_apart() {
        let input = [PixelRect::new(0, 0, 100, 100), PixelRect::new(50, 50, 100, 100), PixelRect::new(1500, 900, 100, 100)];
        let DamagePlan::Rects(rects) = plan_damage(&input, 1920, 1080, POLICY) else { panic!("expected rects") };
        assert_eq!(rects.len(), 2);
        assert!(covers(&rects, &input));
    }

    #[test]
    fn test_near_rects_merge_when_the_gap_is_cheaper_than_a_patch() {
        // 4x4 apart by 2px: waste is tiny, one patch.
        let input = [PixelRect::new(10, 10, 4, 4), PixelRect::new(16, 10, 4, 4)];
        let DamagePlan::Rects(rects) = plan_damage(&input, 1920, 1080, POLICY) else { panic!("expected rects") };
        assert_eq!(rects, vec![PixelRect::new(10, 10, 10, 4)]);
    }

    #[test]
    fn test_more_rects_than_the_cap_merge_the_cheapest_pair_first() {
        let input = [
            PixelRect::new(0, 0, 200, 200),
            PixelRect::new(1000, 0, 200, 200),
            PixelRect::new(0, 600, 200, 200),
            PixelRect::new(1000, 600, 200, 200),
            PixelRect::new(1700, 900, 100, 100),
        ];
        let DamagePlan::Rects(rects) = plan_damage(&input, 1920, 1080, DamagePolicy { max_rects: 3, max_area_percent: 90, ..DamagePolicy::default() })
        else {
            panic!("expected rects")
        };
        assert!(rects.len() <= 3);
        assert!(covers(&rects, &input));
        // The result is disjoint.
        for (i, a) in rects.iter().enumerate() {
            for b in &rects[i + 1..] {
                assert!(!a.overlaps(b), "{a:?} overlaps {b:?}");
            }
        }
    }

    #[test]
    fn test_large_damage_falls_back_to_a_full_frame() {
        assert_eq!(plan_damage(&[PixelRect::new(0, 0, 1920, 600)], 1920, 1080, POLICY), DamagePlan::Full);
        assert!(matches!(plan_damage(&[PixelRect::new(0, 0, 1920, 500)], 1920, 1080, POLICY), DamagePlan::Rects(_)));
    }

    /// The 50 % rule, at its edge. On 1920x1080 half the target is 1920 x 540 pixels: that much
    /// damage is patched, one pixel row more is a whole frame; and the same edge holds for the
    /// accumulated damage a ledger keeps between emissions. Both frontends reach this rule
    /// through the engine (`plan_damage` in `recompose` and in the emitter).
    #[test]
    fn test_the_area_threshold_is_exactly_half_of_the_target() {
        assert!(matches!(plan_damage(&[PixelRect::new(0, 0, 1920, 540)], 1920, 1080, POLICY), DamagePlan::Rects(_)));
        assert_eq!(plan_damage(&[PixelRect::new(0, 0, 1920, 541)], 1920, 1080, POLICY), DamagePlan::Full);
        // Two rectangles whose sum is half, and half plus one pixel.
        let half = [PixelRect::new(0, 0, 960, 540), PixelRect::new(960, 540, 960, 540)];
        assert!(matches!(plan_damage(&half, 1920, 1080, POLICY), DamagePlan::Rects(_)));
        let over = [PixelRect::new(0, 0, 960, 540), PixelRect::new(959, 540, 961, 540)];
        assert_eq!(plan_damage(&over, 1920, 1080, POLICY), DamagePlan::Full);
        // A target whose half is not a whole number of pixels: 101 x 101 has 10201, half is 5100.5.
        assert!(matches!(plan_damage(&[PixelRect::new(0, 0, 101, 50)], 101, 101, POLICY), DamagePlan::Rects(_)));
        assert_eq!(plan_damage(&[PixelRect::new(0, 0, 101, 51)], 101, 101, POLICY), DamagePlan::Full);
        // The ledger applies the same edge to what accumulates before an emission.
        let mut ledger = DamageLedger::default();
        ledger.recomposed_fully();
        ledger.emitted();
        ledger.recomposed_damage(&[PixelRect::new(0, 0, 1920, 540)], 1920, 1080, POLICY);
        assert!(matches!(ledger.pending(), Pending::Rects(_)));
        ledger.recomposed_damage(&[PixelRect::new(0, 540, 1, 1)], 1920, 1080, POLICY);
        assert_eq!(*ledger.pending(), Pending::Full);
    }

    #[test]
    fn test_ledger_accumulates_until_emitted_and_degrades_to_full() {
        let mut ledger = DamageLedger::default();
        assert_eq!(*ledger.pending(), Pending::Full);
        ledger.recomposed_fully();
        assert!(ledger.is_retained());
        ledger.emitted();
        assert_eq!(*ledger.pending(), Pending::Rects(vec![]));
        ledger.recomposed_damage(&[PixelRect::new(0, 0, 10, 10)], 1920, 1080, POLICY);
        ledger.recomposed_damage(&[PixelRect::new(1500, 900, 10, 10)], 1920, 1080, POLICY);
        assert_eq!(*ledger.pending(), Pending::Rects(vec![PixelRect::new(0, 0, 10, 10), PixelRect::new(1500, 900, 10, 10)]));
        ledger.recomposed_damage(&[PixelRect::new(0, 0, 1920, 1000)], 1920, 1080, POLICY);
        assert_eq!(*ledger.pending(), Pending::Full);
        ledger.recomposed_damage(&[PixelRect::new(0, 0, 4, 4)], 1920, 1080, POLICY);
        assert_eq!(*ledger.pending(), Pending::Full, "Full is sticky until the frame is emitted");
        ledger.invalidate();
        assert!(!ledger.is_retained());
        ledger.emitted();
        assert_eq!(*ledger.pending(), Pending::Full, "an invalid target never reports itself up to date");
    }
}
