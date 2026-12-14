//! Damage of a frame: which pixels of the target differ from the previous frame.
//!
//! The paint walk records a *footprint* for everything it draws: the pixel bounds the draw can
//! touch (shadow, glow, ring and text overhang included) and a hash of everything that decides
//! what it draws (the exact instance bytes pushed, the scissor, the text and its style). The
//! target is cut into square tiles; each tile keeps an order-dependent hash of the footprints
//! that overlap it. A tile whose hash differs from the previous frame's is damaged, and every
//! other tile is, by construction, drawn from the same commands in the same order as before.
//!
//! Why this is conservative-correct without reasoning about *why* something changed:
//!
//! * Moved, resized, restyled, appeared, vanished: the old footprint is gone from its tiles and
//!   the new one is in its tiles, so both the old and the new bounds are damaged.
//! * Stacking order, overlays, portals, scroll: a different order or offset is a different hash
//!   sequence on every tile it touches.
//! * Effects that read what is below (a backdrop filter): the hash of the draw includes a digest
//!   of the tiles it samples, so damage under the filter damages the filtered area as well.
//! * Surfaces (transform, filter, group opacity, rounded clip): everything drawn on the surface
//!   is folded into one footprint, the quad it is composited as; a change inside damages the quad.
//!
//! The one thing a footprint can get wrong is its *bounds*; the paint walk pads them where a
//! draw reaches beyond its box. Bounds come from what is drawn, not from the box it is drawn
//! for: text is bounded by the lines the engine lays out (`paint::text_content`), which a box
//! shorter or narrower than its text does not contain. The differential tests (including a
//! randomised one) compare the partially recomposed target with a full repaint to catch an
//! under-estimate.

use std::hash::Hasher;
use vexart_core::PixelRect;

/// Side of a tile in pixels.
const TILE: u32 = 32;

/// Grow every footprint by this many pixels: anti-aliased edges and rounding in the shaders
/// can touch the pixel next to the geometric bounds.
const PAD: f32 = 1.0;

/// Fx-style 64-bit hasher with a finalizer: not cryptographic, collision odds are what a 64 bit
/// value gives (a missed damage tile needs a collision on that very tile).
#[derive(Clone, Copy)]
pub(crate) struct Fp(u64);

impl Fp {
    pub(crate) fn new(kind: u64) -> Self {
        let mut h = Fp(0x9E37_79B9_7F4A_7C15);
        h.write_u64(kind);
        h
    }

    pub(crate) fn f(&mut self, v: f32) -> &mut Self {
        self.write_u64(u64::from(v.to_bits()));
        self
    }

    pub(crate) fn fs(&mut self, v: &[f32]) -> &mut Self {
        for &x in v {
            self.f(x);
        }
        self
    }

    pub(crate) fn u(&mut self, v: u64) -> &mut Self {
        self.write_u64(v);
        self
    }

    pub(crate) fn color(&mut self, c: vexart_core::Color) -> &mut Self {
        self.write_u64(u64::from(u32::from_le_bytes([c.r, c.g, c.b, c.a])));
        self
    }

    pub(crate) fn scissor(&mut self, s: Option<[u32; 4]>) -> &mut Self {
        match s {
            None => self.write_u64(u64::MAX),
            Some(s) => {
                for v in s {
                    self.write_u64(u64::from(v));
                }
            }
        }
        self
    }

    pub(crate) fn done(&self) -> u64 {
        // splitmix64 finalizer
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

impl Hasher for Fp {
    fn finish(&self) -> u64 {
        self.done()
    }

    fn write(&mut self, bytes: &[u8]) {
        let mut chunks = bytes.chunks_exact(8);
        for c in &mut chunks {
            self.write_u64(u64::from_le_bytes([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]]));
        }
        let rest = chunks.remainder();
        if !rest.is_empty() {
            let mut last = [0u8; 8];
            last[..rest.len()].copy_from_slice(rest);
            self.write_u64(u64::from_le_bytes(last) ^ ((rest.len() as u64) << 56));
        }
    }

    fn write_u64(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(0x517C_C1B7_2722_0A95);
    }
}

/// Order-dependent combination of a running hash and one footprint hash.
fn mix(run: u64, v: u64) -> u64 {
    let mut h = Fp(run);
    h.write_u64(v);
    h.done()
}

/// What the frame did to the target, as seen by the footprints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Damage {
    /// Not known (first frame after creation, resize, a global change): redo everything.
    Full,
    /// Every pixel is as it was.
    Nothing,
    /// Only these rectangles may differ.
    Rects,
}

/// A surface being recorded: its draws are folded into one footprint when it closes.
struct Group {
    hash: u64,
}

/// Footprint recorder and differ. One per app; reused between frames.
#[derive(Default)]
pub(crate) struct Footprints {
    width: u32,
    height: u32,
    cols: u32,
    rows: u32,
    cur: Vec<u64>,
    prev: Vec<u64>,
    known: bool,
    groups: Vec<Group>,
    rects: Vec<PixelRect>,
    /// Row runs `(first_col, end_col, row)` of changed tiles, scratch.
    runs: Vec<(u32, u32, u32)>,
    row_prev: Vec<usize>,
    row_cur: Vec<usize>,
}

impl Footprints {
    /// Forget the previous frame: the next `finish` answers `Full`.
    pub(crate) fn invalidate(&mut self) {
        self.known = false;
    }

    /// Start recording a frame for a `width` x `height` target.
    pub(crate) fn begin(&mut self, width: u32, height: u32) {
        if (width, height) != (self.width, self.height) {
            self.width = width;
            self.height = height;
            self.cols = width.div_ceil(TILE);
            self.rows = height.div_ceil(TILE);
            let n = (self.cols * self.rows) as usize;
            self.cur.clear();
            self.cur.resize(n, 0);
            self.prev.clear();
            self.prev.resize(n, 0);
            self.known = false;
        }
        self.cur.fill(0);
        self.groups.clear();
    }

    /// Tiles `(c0, c1, r0, r1)` (inclusive) a footprint reaches, `None` when it reaches none.
    /// Bounds that are not finite cover the whole target: an unknown extent is the largest one.
    fn span(&self, b: [f32; 4]) -> Option<(u32, u32, u32, u32)> {
        if self.cols == 0 || self.rows == 0 {
            return None;
        }
        let finite = b.iter().all(|v| v.is_finite());
        let (w, h) = (self.width as f32, self.height as f32);
        let b = if finite { [b[0] - PAD, b[1] - PAD, b[2] + PAD, b[3] + PAD] } else { [0.0, 0.0, w, h] };
        let (x0, y0, x1, y1) = (b[0].max(0.0), b[1].max(0.0), b[2].min(w), b[3].min(h));
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        let t = TILE as f32;
        let c0 = (x0 / t).floor() as u32;
        let r0 = (y0 / t).floor() as u32;
        let c1 = (((x1 / t).ceil() as u32).max(c0 + 1) - 1).min(self.cols - 1);
        let r1 = (((y1 / t).ceil() as u32).max(r0 + 1) - 1).min(self.rows - 1);
        Some((c0.min(self.cols - 1), c1, r0.min(self.rows - 1), r1))
    }

    /// Record a draw with pixel `bounds` (`[x0, y0, x1, y1]` absolute) and content hash `hash`.
    pub(crate) fn entry(&mut self, bounds: [f32; 4], hash: u64) {
        // Inside a surface the draw is folded into the surface's one footprint.
        if let Some(g) = self.groups.last_mut() {
            g.hash = mix(g.hash, hash);
            return;
        }
        let Some((c0, c1, r0, r1)) = self.span(bounds) else { return };
        for r in r0..=r1 {
            for c in c0..=c1 {
                let t = (r * self.cols + c) as usize;
                self.cur[t] = mix(self.cur[t], hash);
            }
        }
    }

    /// Record a draw whose output depends on the pixels already drawn under `read` (a backdrop
    /// filter copies and filters that whole region). It lands on `bounds`, which may be less than
    /// `read` (the scissor of a clipping box cuts what is drawn, not what is read). Its hash
    /// includes a digest of the tiles of `read` as they are now, so a change anywhere in the
    /// region it reads changes what it draws, and damages `bounds`.
    pub(crate) fn entry_reading_below(&mut self, bounds: [f32; 4], read: [f32; 4], hash: u64) {
        if !self.groups.is_empty() {
            // Inside a surface the running group hash already covers everything drawn before.
            return self.entry(bounds, hash);
        }
        let Some((c0, c1, r0, r1)) = self.span(read) else { return };
        let mut digest = 0u64;
        for r in r0..=r1 {
            for c in c0..=c1 {
                digest = mix(digest, self.cur[(r * self.cols + c) as usize]);
            }
        }
        let hash = mix(hash, digest);
        self.entry(bounds, hash);
    }

    /// Open a surface: draws up to the matching `close` are folded into one footprint.
    pub(crate) fn open(&mut self) {
        self.groups.push(Group { hash: 0 });
    }

    /// Close the innermost surface and record it as one draw with `bounds` (where it lands) and
    /// `hash` (how it is composited).
    pub(crate) fn close(&mut self, bounds: [f32; 4], hash: u64) {
        let Some(group) = self.groups.pop() else { return };
        self.entry(bounds, mix(hash, group.hash));
    }

    /// Compare the frame with the previous one. `Rects` leaves the damaged rectangles in
    /// [`Footprints::rects`].
    pub(crate) fn finish(&mut self) -> Damage {
        debug_assert!(self.groups.is_empty(), "every surface opened must be closed");
        self.groups.clear();
        self.rects.clear();
        let known = self.known;
        self.known = true;
        let result = if !known {
            Damage::Full
        } else {
            self.diff()
        };
        std::mem::swap(&mut self.cur, &mut self.prev);
        result
    }

    fn diff(&mut self) -> Damage {
        self.runs.clear();
        for r in 0..self.rows {
            let row = (r * self.cols) as usize;
            let mut c = 0;
            while c < self.cols {
                if self.cur[row + c as usize] == self.prev[row + c as usize] {
                    c += 1;
                    continue;
                }
                let start = c;
                while c < self.cols && self.cur[row + c as usize] != self.prev[row + c as usize] {
                    c += 1;
                }
                self.runs.push((start, c, r));
            }
        }
        if self.runs.is_empty() {
            return Damage::Nothing;
        }
        // Runs of identical span on consecutive rows become one rectangle.
        self.row_prev.clear();
        self.row_cur.clear();
        let mut last_row = u32::MAX;
        for i in 0..self.runs.len() {
            let (c0, c1, r) = self.runs[i];
            if r != last_row {
                if last_row != u32::MAX && r == last_row + 1 {
                    std::mem::swap(&mut self.row_prev, &mut self.row_cur);
                } else {
                    self.row_prev.clear();
                }
                self.row_cur.clear();
                last_row = r;
            }
            let x = c0 * TILE;
            let w = (c1 * TILE).min(self.width) - x;
            let y = r * TILE;
            let bottom = (y + TILE).min(self.height);
            let extend = self.row_prev.iter().copied().find(|&k| self.rects[k].x == x && self.rects[k].w == w && self.rects[k].bottom() == y);
            match extend {
                Some(k) => {
                    self.rects[k].h = bottom - self.rects[k].y;
                    self.row_cur.push(k);
                }
                None => {
                    self.rects.push(PixelRect::new(x, y, w, bottom - y));
                    self.row_cur.push(self.rects.len() - 1);
                }
            }
        }
        Damage::Rects
    }

    /// The damaged rectangles of the last `finish` that answered `Rects`.
    pub(crate) fn rects(&self) -> &[PixelRect] {
        &self.rects
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(f: &mut Footprints, draws: &[([f32; 4], u64)]) -> Damage {
        f.begin(256, 128);
        for &(b, h) in draws {
            f.entry(b, h);
        }
        f.finish()
    }

    #[test]
    fn test_first_frame_is_full_and_an_identical_frame_is_nothing() {
        let mut f = Footprints::default();
        let draws = [([10.0, 10.0, 60.0, 40.0], 1), ([100.0, 10.0, 140.0, 40.0], 2)];
        assert_eq!(frame(&mut f, &draws), Damage::Full);
        assert_eq!(frame(&mut f, &draws), Damage::Nothing);
    }

    #[test]
    fn test_a_changed_draw_damages_only_its_tiles() {
        let mut f = Footprints::default();
        frame(&mut f, &[([10.0, 10.0, 60.0, 40.0], 1), ([200.0, 80.0, 240.0, 120.0], 2)]);
        let d = frame(&mut f, &[([10.0, 10.0, 60.0, 40.0], 1), ([200.0, 80.0, 240.0, 120.0], 3)]);
        assert_eq!(d, Damage::Rects);
        let r = f.rects();
        assert_eq!(r.len(), 1);
        // Covers the whole changed draw, and stays away from the unchanged one.
        assert!(r[0].x <= 200 && r[0].right() >= 240 && r[0].y <= 80 && r[0].bottom() >= 120);
        assert!(r[0].x >= 128 && r[0].y >= 64);
    }

    #[test]
    fn test_a_moved_draw_damages_old_and_new_bounds() {
        let mut f = Footprints::default();
        frame(&mut f, &[([10.0, 10.0, 40.0, 40.0], 7)]);
        assert_eq!(frame(&mut f, &[([150.0, 70.0, 180.0, 100.0], 7)]), Damage::Rects);
        let covers = |x: u32, y: u32| f.rects().iter().any(|r| x >= r.x && x < r.right() && y >= r.y && y < r.bottom());
        assert!(covers(10, 10) && covers(39, 39), "the old position");
        assert!(covers(150, 70) && covers(179, 99), "the new position");
    }

    #[test]
    fn test_removed_draw_damages_its_old_bounds() {
        let mut f = Footprints::default();
        frame(&mut f, &[([10.0, 10.0, 40.0, 40.0], 7), ([100.0, 10.0, 120.0, 30.0], 8)]);
        assert_eq!(frame(&mut f, &[([100.0, 10.0, 120.0, 30.0], 8)]), Damage::Rects);
        assert!(f.rects().iter().any(|r| r.x <= 10 && r.right() >= 40 && r.y <= 10 && r.bottom() >= 40));
    }

    #[test]
    fn test_order_of_overlapping_draws_matters() {
        let mut f = Footprints::default();
        frame(&mut f, &[([10.0, 10.0, 50.0, 50.0], 1), ([30.0, 30.0, 70.0, 70.0], 2)]);
        assert_eq!(frame(&mut f, &[([30.0, 30.0, 70.0, 70.0], 2), ([10.0, 10.0, 50.0, 50.0], 1)]), Damage::Rects);
    }

    #[test]
    fn test_backdrop_reads_what_is_below_it() {
        let mut f = Footprints::default();
        let run = |f: &mut Footprints, below: u64| {
            f.begin(256, 128);
            f.entry([0.0, 0.0, 256.0, 128.0], below);
            f.entry_reading_below([100.0, 40.0, 180.0, 100.0], [100.0, 40.0, 180.0, 100.0], 99);
            f.finish()
        };
        run(&mut f, 1);
        assert_eq!(run(&mut f, 1), Damage::Nothing);
        // Only the background changed, but it is also behind the filter: the filter's area is
        // part of the damage (here everything, since the background covers the target).
        assert_eq!(run(&mut f, 2), Damage::Rects);
    }

    #[test]
    fn test_backdrop_reads_beyond_the_part_it_draws() {
        let mut f = Footprints::default();
        let run = |f: &mut Footprints, beside: u64| {
            f.begin(256, 128);
            f.entry([0.0, 0.0, 256.0, 128.0], 1);
            // A bar next to the visible part of the filter, under the part its clip hides.
            f.entry([160.0, 0.0, 200.0, 128.0], beside);
            // The filter reads x 20..200 and draws only x 20..60.
            f.entry_reading_below([20.0, 40.0, 60.0, 100.0], [20.0, 40.0, 200.0, 100.0], 99);
            f.finish()
        };
        run(&mut f, 5);
        assert_eq!(run(&mut f, 5), Damage::Nothing);
        assert_eq!(run(&mut f, 6), Damage::Rects);
        let covers = |x: u32, y: u32| f.rects().iter().any(|r| x >= r.x && x < r.right() && y >= r.y && y < r.bottom());
        assert!(covers(30, 60), "the visible part of the filter is damaged by a change it reads");
    }

    #[test]
    fn test_surface_folds_its_draws_into_one_footprint() {
        let mut f = Footprints::default();
        let run = |f: &mut Footprints, inner: u64| {
            f.begin(256, 128);
            f.open();
            f.entry([20.0, 20.0, 40.0, 40.0], inner);
            f.close([10.0, 10.0, 90.0, 90.0], 5);
            f.finish()
        };
        run(&mut f, 1);
        assert_eq!(run(&mut f, 1), Damage::Nothing);
        assert_eq!(run(&mut f, 2), Damage::Rects);
        assert!(f.rects().iter().any(|r| r.x <= 10 && r.right() >= 90 && r.y <= 10 && r.bottom() >= 90), "the whole quad");
    }

    #[test]
    fn test_unknown_bounds_cover_the_target_and_resize_forgets_the_past() {
        let mut f = Footprints::default();
        frame(&mut f, &[([f32::NAN, 0.0, 10.0, 10.0], 1)]);
        assert_eq!(frame(&mut f, &[([f32::NAN, 0.0, 10.0, 10.0], 2)]), Damage::Rects);
        assert!(f.rects().iter().map(|r| r.area()).sum::<u64>() >= 256 * 128);
        f.begin(300, 128);
        assert_eq!(f.finish(), Damage::Full);
    }

    #[test]
    fn test_tiles_merge_into_rectangles() {
        let mut f = Footprints::default();
        frame(&mut f, &[]);
        assert_eq!(frame(&mut f, &[([0.0, 0.0, 128.0, 64.0], 1)]), Damage::Rects);
        assert_eq!(f.rects().len(), 1, "one block of tiles is one rectangle: {:?}", f.rects());
    }
}
