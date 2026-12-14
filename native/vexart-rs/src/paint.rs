//! Tree walk: absolute layout -> draw segments. A `Segment` is either a draw unit (a
//! `CommandBuffer` of shapes plus the text that goes on top of them, under one hardware scissor)
//! or an operation between draw units (open/close an offscreen surface, a backdrop filter).
//! All scratch is owned by `PaintScratch` and reused, so a steady frame does not allocate.
//!
//! Z-order: the walk emits in tree order (children sorted by `z` when any has one). Shapes and
//! text are drawn by different pipelines (all shapes of a segment, then all its text), so a
//! shape that comes after text in tree order and overlaps it must start a new segment; the
//! common case (text over backgrounds, no later shape over earlier text) stays one segment.
//! Overlap is tested on a coarse grid of the target, which can only add segments, never reorder.
//!
//! Clipping: an `overflow` box opens a segment with the hardware scissor of its (clipped)
//! rectangle and another one when it closes. Children outside the visible window are culled;
//! in long lists the window is found by binary search, so a frame costs O(visible).
//!
//! Surfaces: what a scissor cannot express is drawn on an offscreen surface that is composited
//! back as a quad: a rounded clip (`overflow` with a radius whose content can reach the
//! corners), a transform, a self-filter. A surface is a pooled target the size of the box, so
//! it costs memory only while the frame is drawn.
//!
//! Opacity is inherited multiplicatively and applied to every colour (shapes, shadows, text).

use crate::damage::{Damage, Fp, Footprints};
use crate::style::*;
use crate::tree::{Kind, Node, TextMeasure, Tree, FLAG_FOCUS, FLAG_HOVER, FLAG_ZORDER};
use vexart_core::{
    BackdropBox, BackdropFilter, Color, CommandBuffer, Context, CornerRadii, Gradient, LineRecord, Radii, Rect, Shadow,
    ShapeRect, Size, TextRun,
};

/// A text node to draw in a segment.
pub struct TextItem {
    /// Tree node index of the text node.
    pub node: u32,
    /// Position in the coordinates of the surface the item is drawn on.
    pub x: f32,
    /// Top edge in pixels.
    pub y: f32,
    /// Width in pixels.
    pub w: f32,
    /// Height in pixels.
    pub h: f32,
    /// Inherited opacity.
    pub alpha: f32,
}

/// What a segment does.
#[derive(Clone, Copy, Default)]
pub enum Op {
    /// Draw the segment's commands, then its text.
    #[default]
    Draw,
    /// Start drawing onto a fresh transparent surface of `w` x `h` pixels.
    Push {
        /// Surface width in pixels.
        w: u32,
        /// Surface height in pixels.
        h: u32,
    },
    /// Finish the surface and composite it into the previous one as the quad `corners`
    /// (top-left, top-right, bottom-right, bottom-left, in that surface's pixels), optionally
    /// rounded by `radius` and filtered first.
    Pop {
        /// Destination quad corners.
        corners: [[f32; 2]; 4],
        /// Corner radii in pixels (top-left, top-right, bottom-right, bottom-left).
        radii: [f32; 4],
        /// Filter applied to the surface before compositing.
        filter: Option<BackdropFilter>,
        /// Opacity of the composite, 0..=1.
        opacity: f32,
    },
    /// Replace the pixels behind a box (in the current surface) by their filtered version: box
    /// `index` of backdrop group `group` (see [`PaintScratch::backdrop_group`]).
    ///
    /// The boxes of a group share one snapshot of the surface, taken when the first of them
    /// (`index == 0`) is reached; the snapshot is the surface as it was then. A box joins a group
    /// only when nothing painted after that point touches its region (which the plan builder
    /// checks), so every box sees exactly what it would see taken alone.
    Backdrop {
        /// The group the box belongs to.
        group: u32,
        /// Position of the box in its group, in paint order.
        index: u32,
    },
    /// Draw a texture into the rectangle (current surface pixels); `fit` is the engine's
    /// crop/inset pair, `radius` rounds it.
    Image {
        /// Destination `[x, y, w, h]` in pixels.
        rect: [f32; 4],
        /// The texture to draw.
        image: vexart_core::ImageId,
        /// Crop/inset pair of the fit mode.
        fit: [f32; 2],
        /// Corner radius in pixels.
        radius: f32,
        /// Opacity, 0..=1.
        opacity: f32,
    },
}

/// One unit of the draw plan.
#[derive(Default)]
pub struct Segment {
    /// What the segment does.
    pub op: Op,
    /// Draw commands of the segment.
    pub commands: CommandBuffer,
    /// Text items drawn after the commands.
    pub texts: Vec<TextItem>,
    /// Hardware scissor `[x, y, w, h]` in the surface's pixels; `None` is the whole surface.
    pub scissor: Option<[u32; 4]>,
}

impl Segment {
    fn is_empty(&self) -> bool {
        matches!(self.op, Op::Draw) && self.commands.is_empty() && self.texts.is_empty()
    }
}

const GRID: usize = 32;

/// The text rectangles of the open segment, bucketed on a coarse 32x32 grid over the target.
/// A shape is tested only against the text in the cells it covers (exact rectangle overlap), so
/// a shape that touches no text costs a handful of empty-cell checks.
struct Occupancy {
    cells: Vec<Vec<u32>>,
    touched: Vec<u32>,
    rects: Vec<[f32; 4]>,
    cw: f32,
    ch: f32,
}

impl Default for Occupancy {
    fn default() -> Self {
        Self { cells: (0..GRID * GRID).map(|_| Vec::new()).collect(), touched: Vec::new(), rects: Vec::new(), cw: 1.0, ch: 1.0 }
    }
}

impl Occupancy {
    fn reset(&mut self) {
        for &c in &self.touched {
            self.cells[c as usize].clear();
        }
        self.touched.clear();
        self.rects.clear();
    }

    /// Cell ranges `(c0..=c1, r0..=r1)` covered by `[x0,y0,x1,y1]`.
    fn span(&self, r: [f32; 4]) -> (usize, usize, usize, usize) {
        let last = (GRID - 1) as f32;
        let c0 = (r[0] / self.cw).floor().clamp(0.0, last) as usize;
        let c1 = ((r[2] / self.cw).ceil() - 1.0).clamp(c0 as f32, last) as usize;
        let r0 = (r[1] / self.ch).floor().clamp(0.0, last) as usize;
        let r1 = ((r[3] / self.ch).ceil() - 1.0).clamp(r0 as f32, last) as usize;
        (c0, c1, r0, r1)
    }

    fn mark(&mut self, rect: [f32; 4]) {
        let (c0, c1, r0, r1) = self.span(rect);
        let id = self.rects.len() as u32;
        self.rects.push(rect);
        for r in r0..=r1 {
            for c in c0..=c1 {
                let cell = r * GRID + c;
                if self.cells[cell].is_empty() {
                    self.touched.push(cell as u32);
                }
                self.cells[cell].push(id);
            }
        }
    }

    fn hits(&self, rect: [f32; 4]) -> bool {
        if self.rects.is_empty() {
            return false;
        }
        let (c0, c1, r0, r1) = self.span(rect);
        for r in r0..=r1 {
            for c in c0..=c1 {
                for &i in &self.cells[r * GRID + c] {
                    let t = self.rects[i as usize];
                    if t[0] < rect[2] && rect[0] < t[2] && t[1] < rect[3] && rect[1] < t[3] {
                        return true;
                    }
                }
            }
        }
        false
    }
}

/// The drawing surface being painted: its origin in absolute pixels and its size.
#[derive(Clone, Copy)]
struct Surface {
    org: [f32; 2],
    w: f32,
    h: f32,
}

/// Reusable state that turns the tree into a list of draw segments.
#[derive(Default)]
pub struct PaintScratch {
    segs: Vec<Segment>,
    used: usize,
    occ: Occupancy,
    /// Allocation recycled between frames for `Vec<TextRun<'frame>>`.
    runs: Vec<TextRun<'static>>,
    lines: Vec<LineRecord>,
    /// Size of the whole target.
    tw: f32,
    th: f32,
    /// The surface in use (the target itself, or an offscreen surface).
    surf: Option<Surface>,
    /// Visible window `[x0, y0, x1, y1]` in absolute pixels (surface bounds intersected with the
    /// open clips).
    clip: [f32; 4],
    /// Inherited opacity.
    alpha: f32,
    /// Children of z-ordered parents, sorted, used as a stack by the recursion.
    zbuf: Vec<u32>,
    /// The surfaces enclosing the one being painted (innermost last).
    stack: Vec<Surface>,
    /// Surfaces opened this frame (a statistic for tests and benchmarks).
    pub surfaces: u32,
    /// Record what each draw touches so the frame's damage can be told (see `damage`). Off by
    /// default: a frame that is always presented whole pays nothing for it.
    tracking: bool,
    foot: Footprints,
    /// The backdrop boxes of the frame, grouped by the snapshot they share (`groups[..groups_used]`
    /// are this build's; the inner vectors are recycled between builds).
    groups: Vec<Vec<BackdropBox>>,
    groups_used: usize,
    /// The group the next backdrop box may join, on the surface being painted.
    open: Option<OpenGroup>,
    /// The enclosing surfaces' open groups (innermost last), parallel to `stack`.
    open_stack: Vec<Option<OpenGroup>>,
    /// Tests only: override the sharing rule to compare it with the alternatives.
    #[cfg(test)]
    pub(crate) sharing: Sharing,
}

/// How `join_backdrop` decides (tests can force the extremes).
#[cfg(test)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) enum Sharing {
    /// The rule: share when nothing painted since the snapshot touches the box.
    #[default]
    Exact,
    /// Every box takes its own snapshot: what the engine did before sets existed.
    Never,
    /// Every box shares the first one's snapshot, whatever was painted since: wrong, and the
    /// reason the tests compare pixels (they must see this differ).
    Always,
}

/// The backdrop group a surface is currently adding boxes to, and what has been painted on the
/// surface since its snapshot.
///
/// The invariant that makes sharing a snapshot exact: a box joins the group only if its region
/// intersects none of `painted`. `painted` therefore has to cover everything drawn to the surface
/// after the group's first box, which is every shape (`order`), text run, image and surface
/// composited back, and the boxes' own regions (a box draws over its own region).
#[derive(Default)]
struct OpenGroup {
    /// Index into `PaintScratch::groups`.
    id: u32,
    /// Regions painted since the snapshot, `[x0, y0, x1, y1]` in the surface's whole pixels.
    painted: Vec<[u32; 4]>,
}

impl OpenGroup {
    fn touches(&self, r: [u32; 4]) -> bool {
        self.painted.iter().any(|p| p[0] < r[2] && r[0] < p[2] && p[1] < r[3] && r[1] < p[3])
    }
}

/// `[x0, y0, x1, y1]` (floats, surface pixels) widened to the whole pixels it touches, cut to
/// the non-negative quadrant (the surface's own bounds are applied by painting, which never
/// draws outside them).
fn whole_pixels(r: [f32; 4]) -> [u32; 4] {
    let lo = |v: f32| v.floor().max(0.0) as u32;
    let hi = |v: f32| v.ceil().max(0.0) as u32;
    [lo(r[0]), lo(r[1]), hi(r[2]), hi(r[3])]
}

/// How far a box shadow's quad extends beyond the box (plus offset) on every side, in pixels.
///
/// The shader blurs with `sigma = blur / 2` and samples it over `3 sigma = 1.5 * blur`; the extra
/// pixel holds the anti-aliased edge of a zero blur. `shadow.wgsl` computes the same value from
/// `blur` to recover the box inside the quad, so the two must change together.
fn shadow_pad(blur: f32) -> f32 {
    (blur.max(0.0) * 1.5).ceil() + 1.0
}

fn clamp_radii(r: [f32; 4], w: f32, h: f32) -> [f32; 4] {
    let max = (w.min(h) / 2.0).max(0.0);
    r.map(|v| v.clamp(0.0, max))
}

fn intersect(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])]
}

fn scale_alpha(c: Color, alpha: f32) -> Color {
    if alpha >= 1.0 {
        return c;
    }
    Color { a: (c.a as f32 * alpha).round() as u8, ..c }
}

/// Largest area (in target areas) an offscreen surface may take.
const MAX_SURFACE_AREAS: f32 = 4.0;

/// Footprint kinds (seed of the hash, so equal bytes of different kinds differ).
const FP_TEXT: u64 = 1_000;
const FP_IMAGE: u64 = 1_001;
const FP_BACKDROP: u64 = 1_002;
const FP_POP: u64 = 1_003;

/// The width and height the lines of a text node lay out to when drawn in a box `w` wide: the
/// extent its glyphs occupy before overhang. Not the box: a node whose height is fixed or
/// stretched below its wrapped content, or a word wider than the box, draws past it.
///
/// The measurement is the one the layout used (`measure_text`), so a text that fits as laid out
/// costs a cache read and only text that wraps or overflows is measured again.
fn text_content(tree: &Tree, node: &Node, w: f32, measure: &mut TextMeasure) -> (f32, f32) {
    let ts = &node.tstyle;
    let ellipsized = node.ext().and_then(|e| e.ellipsized.as_deref());
    let c = &node.tcache;
    // The unwrapped lines are what is drawn when nothing wraps: never, or because they fit.
    if ellipsized.is_none() && !c.nat_w.is_nan() && (ts.no_wrap() || c.nat_w <= w) {
        return (c.nat_w, c.nat_h);
    }
    measure(node, &tree.families, ellipsized.unwrap_or(&node.text), (!ts.no_wrap()).then_some(w))
}

impl PaintScratch {
    /// Turn damage tracking on or off. While on, every [`build`](Self::build) records the
    /// footprint of what it draws and `damage` compares it with the previous
    /// build's.
    pub fn set_tracking(&mut self, on: bool) {
        if self.tracking != on {
            self.foot.invalidate();
        }
        self.tracking = on;
    }

    /// Forget the previous frame: the next [`damage`](Self::damage) is [`Damage::Full`].
    pub(crate) fn invalidate_damage(&mut self) {
        self.foot.invalidate();
    }

    /// What changed in the target since the previous tracked build (call once per build).
    pub(crate) fn damage(&mut self) -> Damage {
        if !self.tracking {
            return Damage::Full;
        }
        self.foot.finish()
    }

    /// The damaged rectangles when [`damage`](Self::damage) answered `Rects`.
    pub(crate) fn damage_rects(&self) -> &[vexart_core::PixelRect] {
        self.foot.rects()
    }

    /// `bounds` (absolute) cut to the hardware scissor `sc` of the current surface.
    fn clip_to_scissor(&self, bounds: [f32; 4], sc: Option<[u32; 4]>) -> [f32; 4] {
        let Some([x, y, w, h]) = sc else { return bounds };
        let o = self.surface().org;
        intersect(bounds, [x as f32 + o[0], y as f32 + o[1], (x + w) as f32 + o[0], (y + h) as f32 + o[1]])
    }

    /// Record the footprint of the instance just pushed on the open segment, drawn over
    /// `bounds` (absolute pixels).
    fn note_last(&mut self, bounds: [f32; 4]) {
        if !self.tracking {
            return;
        }
        let seg = &self.segs[self.used - 1];
        let Some((kind, bytes)) = seg.commands.last_instance() else { return };
        let sc = seg.scissor;
        let mut h = Fp::new(u64::from(kind));
        std::hash::Hasher::write(&mut h, bytes);
        h.fs(&bounds).scissor(sc);
        let b = self.clip_to_scissor(bounds, sc);
        self.foot.entry(b, h.done());
    }

    /// The segments of the last build, in draw order.
    pub fn segments(&self) -> &[Segment] {
        &self.segs[..self.used]
    }

    /// The boxes of backdrop group `group` of the last build, in paint order (see
    /// [`Op::Backdrop`]).
    pub fn backdrop_group(&self, group: u32) -> &[BackdropBox] {
        self.groups[..self.groups_used].get(group as usize).map_or(&[], Vec::as_slice)
    }

    /// Backdrop groups of the last build: the snapshots its backdrop boxes need.
    pub fn backdrop_groups(&self) -> usize {
        self.groups_used
    }

    /// Total shape batches over all segments.
    pub fn batch_count(&self) -> usize {
        self.segments().iter().map(|s| s.commands.batch_count()).sum()
    }

    fn cur(&mut self) -> &mut Segment {
        &mut self.segs[self.used - 1]
    }

    fn surface(&self) -> Surface {
        self.surf.unwrap_or(Surface { org: [0.0; 2], w: self.tw, h: self.th })
    }

    /// Take the next segment slot (cleared) and make it current.
    fn next_slot(&mut self) -> &mut Segment {
        if self.used == self.segs.len() {
            self.segs.push(Segment::default());
        }
        let seg = &mut self.segs[self.used];
        seg.commands.clear();
        seg.texts.clear();
        seg.op = Op::Draw;
        self.used += 1;
        self.occ.reset();
        seg
    }

    /// Close the open segment and start a new draw segment with `scissor` (reusing the open one
    /// when it is still empty).
    fn open_segment(&mut self, scissor: Option<[u32; 4]>) {
        if self.used > 0 && self.segs[self.used - 1].is_empty() {
            self.segs[self.used - 1].scissor = scissor;
            return;
        }
        self.next_slot().scissor = scissor;
    }

    /// Append an operation segment, then reopen a draw segment under `scissor`.
    fn push_op(&mut self, op: Op, op_scissor: Option<[u32; 4]>, scissor: Option<[u32; 4]>) {
        if self.tracking {
            self.note_surface_op(&op, op_scissor);
        }
        if self.used > 0 && self.segs[self.used - 1].is_empty() {
            let seg = &mut self.segs[self.used - 1];
            seg.op = op;
            seg.scissor = op_scissor;
        } else {
            let seg = self.next_slot();
            seg.op = op;
            seg.scissor = op_scissor;
        }
        self.next_slot().scissor = scissor;
    }

    /// Surfaces fold what is drawn on them into one footprint, the quad they are composited as.
    fn note_surface_op(&mut self, op: &Op, scissor: Option<[u32; 4]>) {
        match *op {
            Op::Push { .. } => self.foot.open(),
            Op::Pop { corners, radii, filter, opacity } => {
                // The surface is already closed: `surface()` is the one the quad lands on.
                let o = self.surface().org;
                let abs = corners.map(|p| [p[0] + o[0], p[1] + o[1]]);
                let mut h = Fp::new(FP_POP);
                for p in abs {
                    h.fs(&p);
                }
                h.fs(&radii).f(opacity).scissor(scissor);
                match filter {
                    None => h.u(0),
                    Some(f) => h.u(1).fs(&[f.blur, f.brightness, f.contrast, f.saturate, f.grayscale, f.invert, f.sepia, f.hue_rotate_deg]),
                };
                let (mut x0, mut y0, mut x1, mut y1) = (f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
                for p in abs {
                    x0 = x0.min(p[0]);
                    y0 = y0.min(p[1]);
                    x1 = x1.max(p[0]);
                    y1 = y1.max(p[1]);
                }
                let b = self.clip_to_scissor([x0, y0, x1, y1], scissor);
                self.foot.close(b, h.done());
            }
            Op::Draw | Op::Backdrop { .. } | Op::Image { .. } => {}
        }
    }

    /// The hardware scissor for a visible window in the current surface (`None` when it is the
    /// whole surface).
    fn scissor_of(&self, c: [f32; 4]) -> Option<[u32; 4]> {
        let s = self.surface();
        let c = [c[0] - s.org[0], c[1] - s.org[1], c[2] - s.org[0], c[3] - s.org[1]];
        if c[0] <= 0.0 && c[1] <= 0.0 && c[2] >= s.w && c[3] >= s.h {
            return None;
        }
        let x0 = c[0].floor().max(0.0) as u32;
        let y0 = c[1].floor().max(0.0) as u32;
        let x1 = c[2].ceil().max(0.0) as u32;
        let y1 = c[3].ceil().max(0.0) as u32;
        Some([x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0)])
    }

    fn set_surface(&mut self, surf: Option<Surface>) {
        self.surf = surf;
        let s = self.surface();
        self.occ.cw = (s.w / GRID as f32).max(1.0);
        self.occ.ch = (s.h / GRID as f32).max(1.0);
    }

    /// Rebuild the segments from the laid-out tree for a `tw` x `th` target. `measure` is the
    /// text measurement of the layout (see [`TextMeasure`]): the extent text is drawn over is
    /// what it lays out to, which a box smaller than its content does not contain.
    pub fn build(&mut self, tree: &Tree, tw: f32, th: f32, measure: &mut TextMeasure) {
        self.used = 0;
        self.tw = tw;
        self.th = th;
        self.surfaces = 0;
        self.stack.clear();
        self.groups_used = 0;
        self.open = None;
        self.open_stack.clear();
        self.alpha = 1.0;
        self.clip = [0.0, 0.0, tw, th];
        self.set_surface(None);
        self.occ.reset();
        self.open_segment(None);
        if self.tracking {
            self.foot.begin(tw as u32, th as u32);
        }
        let Some(root) = tree.root() else { return };
        self.paint_node(tree, tree.slot(root), 0.0, 0.0, measure);
    }

    /// Paint the children of `idx` (content origin `(cx, cy)`) that may be visible in the window.
    fn paint_children(&mut self, tree: &Tree, idx: u32, node: &Node, cx: f32, cy: f32, measure: &mut TextMeasure) {
        if node.flags & FLAG_ZORDER != 0 {
            let start = self.zbuf.len();
            self.zbuf.extend_from_slice(&node.children);
            self.zbuf[start..].sort_by_key(|&c| tree.nodes[c as usize].style.z);
            let end = self.zbuf.len();
            for i in start..end {
                let c = self.zbuf[i];
                self.paint_node(tree, c, cx, cy, measure);
            }
            self.zbuf.truncate(start);
            return;
        }
        let win = self.clip;
        let (lo, hi) = if node.style.dir == Dir::Column { (win[1] - cy, win[3] - cy) } else { (win[0] - cx, win[2] - cx) };
        for &c in &node.children[tree.child_range(idx, lo, hi)] {
            self.paint_node(tree, c, cx, cy, measure);
        }
    }

    fn paint_node(&mut self, tree: &Tree, idx: u32, ox: f32, oy: f32, measure: &mut TextMeasure) {
        let node = &tree.nodes[idx as usize];
        if node.style.hidden {
            return;
        }
        let l = tree.lay(idx);
        let (x, y, w, h) = (ox + l[0], oy + l[1], l[2], l[3]);
        let clip = self.clip;
        let saved_alpha = self.alpha;
        self.alpha *= node.style.opacity;
        if self.alpha <= 0.0 {
            self.alpha = saved_alpha;
            return;
        }
        match node.kind {
            Kind::Text => {
                if x < clip[2] && y < clip[3] && x + w > clip[0] && y + h > clip[1] {
                    let s = self.surface();
                    let (lx, ly) = (x - s.org[0], y - s.org[1]);
                    let alpha = self.alpha;
                    if !tree.sel_hl.is_empty() {
                        if let Some(rects) = tree.sel_hl.get(&idx) {
                            for r in rects {
                                self.shape(x + r[0], y + r[1], r[2], r[3], 0.0, scale_alpha(Color { r: 99, g: 102, b: 241, a: 110 }, alpha));
                            }
                        }
                    }
                    self.cur().texts.push(TextItem { node: idx, x: lx, y: ly, w, h, alpha });
                    // What the text is drawn over: its laid-out lines, which a box shorter or
                    // narrower than its content does not contain.
                    let (cw, ch) = text_content(tree, node, w, measure);
                    let (iw, ih) = (w.max(cw), h.max(ch));
                    self.occ.mark([lx, ly, lx + iw, ly + ih]);
                    if self.open.is_some() {
                        // Glyphs reach past the lines too (descenders, italic overhang, bearings).
                        let pad = (node.tstyle.size * 0.5).ceil() + 1.0;
                        self.note_painted([lx - pad, ly - pad, lx + iw + pad, ly + ih + pad]);
                    }
                    if self.tracking {
                        self.note_text(tree, node, [x, y, w, h], [iw, ih], alpha);
                    }
                }
            }
            Kind::Box | Kind::Image => self.paint_box(tree, idx, node, x, y, w, h, measure),
        }
        self.alpha = saved_alpha;
    }

    /// Footprint of a text node drawn in `rect` (`[x, y, w, h]`, absolute) whose lines take
    /// `ink` (`[w, h]`, at least the box).
    fn note_text(&mut self, tree: &Tree, node: &Node, rect: [f32; 4], ink: [f32; 2], alpha: f32) {
        let ts = &node.tstyle;
        let content: &str = match node.ext().and_then(|e| e.ellipsized.as_deref()) {
            Some(s) => s,
            None => &node.text,
        };
        let [x, y, w, h] = rect;
        let mut hash = Fp::new(FP_TEXT);
        hash.fs(&[x, y, w, h, alpha, ts.size, ts.line_px()]).color(node.eff_text_color());
        hash.u(u64::from(ts.weight)).u(u64::from(ts.italic)).u(ts.align as u64).u(u64::from(ts.no_wrap())).u(ts.white_space as u64).u(ts.word_break as u64);
        std::hash::Hasher::write(&mut hash, tree.families[ts.family as usize].as_bytes());
        std::hash::Hasher::write(&mut hash, content.as_bytes());
        let sc = self.cur().scissor;
        hash.scissor(sc);
        // Glyphs reach past the laid-out lines (descenders, italic overhang, side bearings).
        let pad = (ts.size * 0.5).ceil() + 1.0;
        let bounds = [x - pad, y - pad, x + ink[0] + pad, y + ink[1] + pad];
        let b = self.clip_to_scissor(bounds, sc);
        self.foot.entry(b, hash.done());
    }

    /// The pixel bounds of a node's own visual (shadows and glow included) in absolute pixels.
    fn visual_bounds(node: &Node, x: f32, y: f32, w: f32, h: f32) -> [f32; 4] {
        let mut b = [x, y, x + w, y + h];
        for sh in node.fx().shadows.iter().flatten() {
            let pad = shadow_pad(sh.blur);
            b[0] = b[0].min(x + sh.dx.min(0.0) - pad);
            b[1] = b[1].min(y + sh.dy.min(0.0) - pad);
            b[2] = b[2].max(x + w + sh.dx.max(0.0) + pad);
            b[3] = b[3].max(y + h + sh.dy.max(0.0) + pad);
        }
        if let Some(g) = node.eff_glow() {
            let r = g.radius.max(0.0);
            b = [b[0].min(x - r), b[1].min(y - r), b[2].max(x + w + r), b[3].max(y + h + r)];
        }
        if let Some(ring) = node.ring() {
            let r = ring.offset + ring.width;
            b = [b[0].min(x - r), b[1].min(y - r), b[2].max(x + w + r), b[3].max(y + h + r)];
        }
        b
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_box(&mut self, tree: &Tree, idx: u32, node: &Node, x: f32, y: f32, w: f32, h: f32, measure: &mut TextMeasure) {
        let style = &node.style;
        let visual = Self::visual_bounds(node, x, y, w, h);
        let transformed = node.fx().transform.is_some_and(|t| !t.is_identity());
        let filtered = node.fx().filter.is_some();
        let outer_clip = self.clip;
        if !transformed && !filtered && (visual[0] >= outer_clip[2] || visual[1] >= outer_clip[3] || visual[2] <= outer_clip[0] || visual[3] <= outer_clip[1]) {
            // Culling is exact only without a transform (a transformed box can land elsewhere).
            return;
        }
        // A box with children and an opacity below one fades as a group (like CSS): its subtree is
        // painted at full strength on a surface that is composited back at that opacity.
        let grouped = style.opacity < 1.0 && !node.children.is_empty();
        // Self-effect surface: a transform, filter or group opacity acts on the node and its subtree.
        let mut effect = if transformed || filtered || grouped { self.begin_effect_surface(node, [x, y, w, h], visual) } else { None };
        if let Some(e) = effect.as_mut() {
            let s = self.surface();
            self.clip = [s.org[0], s.org[1], s.org[0] + s.w, s.org[1] + s.h];
            if grouped {
                e.opacity = self.alpha;
                self.alpha = 1.0;
            }
        }

        if let Some(b) = node.fx().backdrop {
            self.backdrop(x, y, w, h, clamp_radii(style.radius, w, h), b);
        }
        self.push_box(node, x, y, w, h);
        if node.kind == Kind::Image {
            self.image(node, x, y, w, h);
        }
        self.paint_content(tree, idx, node, x, y, w, h, measure);
        if !tree.aux.is_empty() {
            if let Some(d) = tree.aux.get(&tree.id_of(idx)).and_then(|a| a.divider) {
                self.dividers(tree, idx, node, [x, y, w, h], d);
            }
        }
        if let Some(ring) = node.ring() {
            let g = ring.offset + ring.width;
            let radii = clamp_radii(style.radius, w, h).map(|r| if r > 0.0 { r + g } else { 0.0 });
            self.stroke(x - g, y - g, w + 2.0 * g, h + 2.0 * g, radii, ring.color, ring.width);
        }
        if let Some(e) = effect {
            self.end_effect_surface(e, outer_clip);
        }
    }

    /// The divider lines between the children of a box (`El::border_between`).
    fn dividers(&mut self, tree: &Tree, idx: u32, node: &Node, rect: [f32; 4], d: Border) {
        let [x, y, w, h] = rect;
        let column = node.style.dir == Dir::Column;
        let s = tree.scroll_eff(idx);
        let gap = node.style.gap;
        let color = scale_alpha(d.color, self.alpha);
        if !color.is_visible() {
            return;
        }
        let mut first = true;
        for &c in &node.children {
            let child = &tree.nodes[c as usize];
            if child.style.hidden || child.style.abs.is_some() {
                continue;
            }
            if std::mem::take(&mut first) {
                continue;
            }
            let l = tree.lay(c);
            // The line's start along the main axis: centred in the gap, else over the child's edge.
            let lead = |pos: f32| if gap >= d.width { pos - (gap + d.width) / 2.0 } else { pos };
            let line = if column {
                [x, lead(y + l[1] - s[1]), w, d.width]
            } else {
                [lead(x + l[0] - s[0]), y, d.width, h]
            };
            // Only what is inside the box shows (a scrolled child can be far outside it).
            let (x0, y0, x1, y1) = (line[0].max(x), line[1].max(y), (line[0] + line[2]).min(x + w), (line[1] + line[3]).min(y + h));
            if x1 > x0 && y1 > y0 {
                self.shape(x0, y0, x1 - x0, y1 - y0, 0.0, color);
            }
        }
    }

    /// The children of a box, clipped to it when it clips, on a rounded-clip surface when the
    /// scissor cannot express the clip.
    #[allow(clippy::too_many_arguments)]
    fn paint_content(&mut self, tree: &Tree, idx: u32, node: &Node, x: f32, y: f32, w: f32, h: f32, measure: &mut TextMeasure) {
        if node.children.is_empty() {
            return;
        }
        if !node.clips() {
            let s = tree.scroll_eff(idx);
            self.paint_children(tree, idx, node, x - s[0], y - s[1], measure);
            return;
        }
        let window = self.clip;
        let c = intersect(window, [x, y, x + w, y + h]);
        if c[0] >= c[2] || c[1] >= c[3] {
            return;
        }
        let radii = clamp_radii(node.style.radius, w, h);
        let rounded = radii.iter().any(|&r| r > 0.0) && self.needs_rounded_surface(tree, idx, node, radii, w, h);
        let surface = if rounded { self.begin_clip_surface(x, y, w, h, radii, window) } else { None };
        self.clip = if surface.is_some() { self.clip } else { c };
        let sc = self.scissor_of(self.clip);
        self.open_segment(sc);
        let s = tree.scroll_eff(idx);
        self.paint_children(tree, idx, node, x - s[0], y - s[1], measure);
        self.scrollbars(tree, idx, node, x, y, w, h, s);
        match surface {
            Some(r) => self.end_clip_surface(r, window),
            None => {
                self.clip = window;
                let sc = self.scissor_of(window);
                self.open_segment(sc);
            }
        }
    }

    /// Whether the content of a rounded clipping box can reach its rounded-off corners (and so
    /// needs a mask), as opposed to a plain scissor.
    fn needs_rounded_surface(&self, tree: &Tree, idx: u32, node: &Node, radii: [f32; 4], w: f32, h: f32) -> bool {
        if node.scrolls() != [false, false] {
            return true;
        }
        // The content inside the box inset by r(1 - 1/sqrt 2) at each corner cannot touch the
        // cut-off area of the corner. Conservative: one inset per side from its two corners.
        let inner = tree.content_extent(idx);
        let k = 1.0 - std::f32::consts::FRAC_1_SQRT_2;
        let [tl, tr, br, bl] = radii.map(|r| r * k);
        !(inner[0] >= tl.max(bl) && inner[2] <= w - tr.max(br) && inner[1] >= tl.max(tr) && inner[3] <= h - bl.max(br))
    }

    fn enter_surface(&mut self, org: [f32; 2], w: f32, h: f32) {
        let parent = self.surface();
        self.stack.push(parent);
        // What is drawn on the new surface does not touch the parent's pixels: the parent's group
        // waits, and the new surface starts without one.
        self.open_stack.push(self.open.take());
        self.set_surface(Some(Surface { org, w, h }));
        self.surfaces += 1;
    }

    fn leave_surface(&mut self) -> Surface {
        let parent = self.stack.pop().unwrap_or(Surface { org: [0.0; 2], w: self.tw, h: self.th });
        self.set_surface(Some(parent));
        self.open = self.open_stack.pop().flatten();
        parent
    }

    /// Open a surface for a transform / filter: the node's visual bounds, widened to what the
    /// subtree reaches when it is not clipped. `None` when it would be unreasonably large.
    fn begin_effect_surface(&mut self, node: &Node, rect: [f32; 4], visual: [f32; 4]) -> Option<EffectSurface> {
        let mut b = visual;
        if !node.clips() {
            let r = node.reach;
            b = [b[0].min(rect[0] + r[0]), b[1].min(rect[1] + r[1]), b[2].max(rect[0] + r[2]), b[3].max(rect[1] + r[3])];
        }
        let (x0, y0, x1, y1) = (b[0].floor(), b[1].floor(), b[2].ceil(), b[3].ceil());
        let (sw, sh) = (x1 - x0, y1 - y0);
        if sw < 1.0 || sh < 1.0 || sw * sh > self.tw * self.th * MAX_SURFACE_AREAS {
            return None;
        }
        let parent = self.surface();
        let parent_scissor = self.scissor_of(self.clip);
        // Where the surface's corners land, in the parent surface's pixels.
        let mut corners = [[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
        if let Some(t) = node.fx().transform.filter(|t| !t.is_identity()) {
            let c = [rect[0] + rect[2] * t.origin[0], rect[1] + rect[3] * t.origin[1]];
            let (sin, cos) = t.rotate.to_radians().sin_cos();
            for p in &mut corners {
                let (kx, ky) = (t.skew[0].to_radians().tan(), t.skew[1].to_radians().tan());
                let (ox, oy) = (p[0] - c[0], p[1] - c[1]);
                let (dx, dy) = ((ox + kx * oy) * t.scale[0], (ky * ox + oy) * t.scale[1]);
                p[0] = c[0] + dx * cos - dy * sin + t.translate[0];
                p[1] = c[1] + dx * sin + dy * cos + t.translate[1];
            }
        }
        for p in &mut corners {
            p[0] -= parent.org[0];
            p[1] -= parent.org[1];
        }
        self.push_op(Op::Push { w: sw as u32, h: sh as u32 }, parent_scissor, None);
        self.enter_surface([x0, y0], sw, sh);
        Some(EffectSurface { corners, filter: node.fx().filter, opacity: 1.0 })
    }

    fn end_effect_surface(&mut self, e: EffectSurface, outer_clip: [f32; 4]) {
        self.leave_surface();
        self.clip = outer_clip;
        let sc = self.scissor_of(outer_clip);
        self.note_painted_corners(&e.corners);
        self.push_op(Op::Pop { corners: e.corners, radii: [0.0; 4], filter: e.filter, opacity: e.opacity }, sc, sc);
    }

    /// Open a surface for the content of a rounded clipping box (its own paint is already in the
    /// parent). Returns the radii the surface is composited back with. A box that is only
    /// partly inside the window (or huge) falls back to the plain scissor.
    fn begin_clip_surface(&mut self, x: f32, y: f32, w: f32, h: f32, radii: [f32; 4], window: [f32; 4]) -> Option<[f32; 4]> {
        if x < window[0] || y < window[1] || x + w > window[2] || y + h > window[3] {
            return None;
        }
        let (x0, y0, x1, y1) = (x.floor(), y.floor(), (x + w).ceil(), (y + h).ceil());
        let (sw, sh) = (x1 - x0, y1 - y0);
        if sw < 1.0 || sh < 1.0 || sw * sh > self.tw * self.th * MAX_SURFACE_AREAS {
            return None;
        }
        let parent_scissor = self.scissor_of(window);
        self.push_op(Op::Push { w: sw as u32, h: sh as u32 }, parent_scissor, None);
        self.enter_surface([x0, y0], sw, sh);
        self.clip = [x0, y0, x1, y1];
        Some(radii)
    }

    fn end_clip_surface(&mut self, radii: [f32; 4], window: [f32; 4]) {
        let s = self.surface();
        let child = [[s.org[0], s.org[1]], [s.org[0] + s.w, s.org[1]], [s.org[0] + s.w, s.org[1] + s.h], [s.org[0], s.org[1] + s.h]];
        let parent = self.leave_surface();
        self.clip = window;
        let corners = child.map(|p| [p[0] - parent.org[0], p[1] - parent.org[1]]);
        let sc = self.scissor_of(window);
        self.note_painted_corners(&corners);
        self.push_op(Op::Pop { corners, radii, filter: None, opacity: 1.0 }, sc, sc);
    }

    /// The picture of an image or canvas node, fitted into its box.
    fn image(&mut self, node: &Node, x: f32, y: f32, w: f32, h: f32) {
        let Some(img) = node.ext().and_then(|e| e.image.as_ref()) else { return };
        let Some(tex) = img.id else { return };
        let s = self.surface();
        let visible = intersect(self.clip, [x, y, x + w, y + h]);
        if visible[0] >= visible[2] || visible[1] >= visible[3] {
            return;
        }
        let fit = crate::media::fit_quad(img.fit, [img.size[0] as f32, img.size[1] as f32], w, h);
        let radii = clamp_radii(node.style.radius, w, h);
        let radius = radii.iter().copied().fold(0.0, f32::max);
        let sc = self.scissor_of(self.clip);
        let rect = [x - s.org[0], y - s.org[1], w, h];
        self.note_painted([rect[0], rect[1], rect[0] + w, rect[1] + h]);
        if self.tracking {
            // The revision tells a texture re-uploaded under a recycled id from the same one.
            let mut hs = Fp::new(FP_IMAGE);
            std::hash::Hash::hash(&tex, &mut hs);
            hs.u(u64::from(img.rev)).fs(&[x, y, w, h, fit[0], fit[1], radius, self.alpha]).scissor(sc);
            let b = self.clip_to_scissor([x, y, x + w, y + h], sc);
            self.foot.entry(b, hs.done());
        }
        self.push_op(Op::Image { rect, image: tex, fit, radius, opacity: self.alpha }, sc, sc);
    }

    /// A backdrop filter over the box: everything painted so far behind it is filtered.
    fn backdrop(&mut self, x: f32, y: f32, w: f32, h: f32, radii: [f32; 4], filter: BackdropFilter) {
        let s = self.surface();
        let visible = intersect(self.clip, [x, y, x + w, y + h]);
        if visible[0] >= visible[2] || visible[1] >= visible[3] {
            return;
        }
        let (x0, y0) = ((x - s.org[0]).floor().max(0.0), (y - s.org[1]).floor().max(0.0));
        let (x1, y1) = (((x + w) - s.org[0]).ceil().min(s.w), ((y + h) - s.org[1]).ceil().min(s.h));
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let sc = self.scissor_of(self.clip);
        if self.tracking {
            let mut hs = Fp::new(FP_BACKDROP);
            hs.fs(&[x0, y0, x1, y1]).fs(&radii).fs(&[filter.blur, filter.brightness, filter.contrast, filter.saturate, filter.grayscale, filter.invert, filter.sepia, filter.hue_rotate_deg]).scissor(sc);
            // The draw copies and filters the whole box and only the part inside the scissor lands.
            let read = [x0 + s.org[0], y0 + s.org[1], x1 + s.org[0], y1 + s.org[1]];
            let b = self.clip_to_scissor(read, sc);
            self.foot.entry_reading_below(b, read, hs.done());
        }
        let boxed = BackdropBox {
            rect: vexart_core::PixelRect::new(x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32),
            radii: CornerRadii { tl: radii[0], tr: radii[1], br: radii[2], bl: radii[3] },
            filter,
        };
        let (group, index) = self.join_backdrop(boxed);
        self.push_op(Op::Backdrop { group, index }, sc, sc);
    }

    /// Put `boxed` in the open backdrop group when it may share its snapshot, else in a new group.
    ///
    /// It may when its region intersects nothing painted since the group's first box (see
    /// `OpenGroup`): then the snapshot, taken before all of that, holds exactly the pixels the box
    /// would copy now. Either way the box itself then counts as painted (it draws over its own
    /// region), so a later box overlapping it starts a new group, whose snapshot includes it.
    fn join_backdrop(&mut self, boxed: BackdropBox) -> (u32, u32) {
        let r = boxed.rect;
        let region = [r.x, r.y, r.right(), r.bottom()];
        #[cfg(test)]
        let sharing = self.sharing;
        let may_share = |open: &OpenGroup| {
            #[cfg(test)]
            match sharing {
                Sharing::Never => return false,
                Sharing::Always => return true,
                Sharing::Exact => {}
            }
            !open.touches(region)
        };
        if let Some(open) = self.open.as_mut().filter(|open| may_share(open)) {
            open.painted.push(region);
            let members = &mut self.groups[open.id as usize];
            members.push(boxed);
            return (open.id, (members.len() - 1) as u32);
        }
        let id = self.groups_used;
        if id == self.groups.len() {
            self.groups.push(Vec::new());
        }
        self.groups_used += 1;
        self.groups[id].clear();
        self.groups[id].push(boxed);
        // The previous group's list is recycled.
        let mut painted = self.open.take().map(|o| o.painted).unwrap_or_default();
        painted.clear();
        painted.push(region);
        self.open = Some(OpenGroup { id: id as u32, painted });
        (id as u32, 0)
    }

    /// Record that `r` (`[x0, y0, x1, y1]`, the current surface's pixels) is painted: a backdrop
    /// box over it can no longer share the open group's snapshot.
    fn note_painted(&mut self, r: [f32; 4]) {
        if let Some(open) = self.open.as_mut() {
            open.painted.push(whole_pixels(r));
        }
    }

    /// A surface was composited onto the current one as the quad `corners` (this surface's pixels).
    fn note_painted_corners(&mut self, corners: &[[f32; 2]; 4]) {
        let (mut x0, mut y0, mut x1, mut y1) = (f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
        for p in corners {
            x0 = x0.min(p[0]);
            y0 = y0.min(p[1]);
            x1 = x1.max(p[0]);
            y1 = y1.max(p[1]);
        }
        self.note_painted([x0, y0, x1, y1]);
    }

    /// Scrollbar thumbs of a scroll container (drawn inside its clip, above the content).
    #[allow(clippy::too_many_arguments)]
    fn scrollbars(&mut self, tree: &Tree, idx: u32, node: &Node, x: f32, y: f32, w: f32, h: f32, s: [f32; 2]) {
        let color = scale_alpha(node.style.scrollbar, self.alpha);
        if !color.is_visible() {
            return;
        }
        let max = tree.scroll_max(idx);
        if max[1] > 0.0 {
            let (ty, thumb) = scrollbar_thumb(h, max[1], s[1]);
            self.shape(x + w - SCROLLBAR_THICK - SCROLLBAR_INSET, y + ty, SCROLLBAR_THICK, thumb, SCROLLBAR_THICK / 2.0, color);
        }
        if max[0] > 0.0 {
            let (tx, thumb) = scrollbar_thumb(w, max[0], s[0]);
            self.shape(x + tx, y + h - SCROLLBAR_THICK - SCROLLBAR_INSET, thumb, SCROLLBAR_THICK, SCROLLBAR_THICK / 2.0, color);
        }
    }

    /// Start a new segment when a shape over `[x0,y0,x1,y1]` (absolute) would otherwise land
    /// under text.
    ///
    /// Every shape goes through here before it is pushed, which is also where the region it
    /// paints is added to what the open backdrop group has to keep clear of (`OpenGroup`).
    fn order(&mut self, x0: f32, y0: f32, x1: f32, y1: f32) {
        let s = self.surface();
        self.note_painted([x0 - s.org[0], y0 - s.org[1], x1 - s.org[0], y1 - s.org[1]]);
        if self.occ.hits([x0 - s.org[0], y0 - s.org[1], x1 - s.org[0], y1 - s.org[1]]) {
            let scissor = self.cur().scissor;
            self.open_segment(scissor);
        }
    }

    /// Clip-space rectangle of an absolute pixel rectangle on the current surface.
    fn rect(&self, x: f32, y: f32, w: f32, h: f32) -> Rect {
        let s = self.surface();
        Rect::from_pixels((x - s.org[0]) as f64, (y - s.org[1]) as f64, w as f64, h as f64, s.w as f64, s.h as f64)
    }

    /// A plain filled rounded rectangle.
    fn shape(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, fill: Color) {
        self.order(x, y, x + w, y + h);
        let rect = self.rect(x, y, w, h);
        self.cur()
            .commands
            .push_shape_rect(&ShapeRect {
                rect,
                size: Size { w, h },
                radii: Radii::Uniform(radius.min(w.min(h) / 2.0)),
                fill,
                stroke: Color::TRANSPARENT,
                stroke_width: 0.0,
                emulated_clip: false,
            })
            .expect("no emulated clip requested");
        self.note_last([x, y, x + w, y + h]);
    }

    /// A stroked (outline only) rounded rectangle; the stroke is inside the rectangle.
    #[allow(clippy::too_many_arguments)]
    fn stroke(&mut self, x: f32, y: f32, w: f32, h: f32, radii: [f32; 4], color: Color, width: f32) {
        let color = scale_alpha(color, self.alpha);
        if !color.is_visible() || w <= 0.0 || h <= 0.0 || width <= 0.0 {
            return;
        }
        self.order(x, y, x + w, y + h);
        let rect = self.rect(x, y, w, h);
        let radii = clamp_radii(radii, w, h);
        let radii = if radii.iter().all(|&r| r == radii[0]) {
            Radii::Uniform(radii[0])
        } else {
            Radii::PerCorner(CornerRadii { tl: radii[0], tr: radii[1], br: radii[2], bl: radii[3] })
        };
        self.cur()
            .commands
            .push_shape_rect(&ShapeRect {
                rect,
                size: Size { w, h },
                radii,
                fill: Color::TRANSPARENT,
                stroke: color,
                stroke_width: width,
                emulated_clip: false,
            })
            .expect("no emulated clip requested");
        self.note_last([x, y, x + w, y + h]);
    }

    fn push_box(&mut self, node: &Node, x: f32, y: f32, w: f32, h: f32) {
        let s = &node.style;
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let alpha = self.alpha;
        let fx = node.fx();
        let bg = scale_alpha(node.eff_bg(), alpha);
        let border_color = scale_alpha(node.eff_border(), alpha);
        let bw = s.border_widths();
        let uniform_border = s.border_sides.is_none();
        let has_border = bw.iter().any(|&b| b > 0.0) && border_color.is_visible();
        if !(bg.is_visible() || has_border || fx.gradient.is_some() || fx.shadows.iter().any(Option::is_some) || node.eff_glow().is_some()) {
            return;
        }
        let radii = clamp_radii(s.radius, w, h);
        let mut foot = [x, y, x + w, y + h];
        for sh in fx.shadows.iter().flatten() {
            let color = scale_alpha(sh.color, alpha);
            if !color.is_visible() {
                continue;
            }
            let blur = sh.blur.max(0.0);
            let pad = shadow_pad(blur);
            let left = x + sh.dx.min(0.0) - pad;
            let top = y + sh.dy.min(0.0) - pad;
            let right = x + w + sh.dx.max(0.0) + pad;
            let bottom = y + h + sh.dy.max(0.0) + pad;
            foot = [foot[0].min(left), foot[1].min(top), foot[2].max(right), foot[3].max(bottom)];
            self.order(left, top, right, bottom);
            let rect = self.rect(left, top, right - left, bottom - top);
            self.cur().commands.push_shadow(&Shadow {
                rect,
                color,
                radii: CornerRadii { tl: radii[0], tr: radii[1], br: radii[2], bl: radii[3] },
                size: Size { w, h },
                offset: [sh.dx, sh.dy],
                blur,
            });
            self.note_last([left, top, right, bottom]);
        }
        if let Some(g) = node.eff_glow() {
            let color = scale_alpha(g.color, alpha);
            let r = g.radius.max(0.0);
            if color.is_visible() && r > 0.0 {
                self.order(x - r, y - r, x + w + r, y + h + r);
                let rect = self.rect(x - r, y - r, w + 2.0 * r, h + 2.0 * r);
                self.cur().commands.push_glow(&vexart_core::Glow { rect, color, intensity: g.intensity });
                self.note_last([x - r, y - r, x + w + r, y + h + r]);
            }
        }
        self.order(foot[0], foot[1], foot[2], foot[3]);
        let rect = self.rect(x, y, w, h);
        let uniform = radii.iter().all(|&r| r == radii[0]);
        if let Some(g) = fx.gradient {
            let (from, to) = (scale_alpha(g.from, alpha), scale_alpha(g.to, alpha));
            let size = Size { w, h };
            // The gradient pipelines have one corner radius. Non-uniform radii draw the (square)
            // gradient on a surface that is composited back through a per-corner mask.
            let window = self.clip;
            let masked = if uniform { None } else { self.begin_clip_surface(x, y, w, h, radii, window) };
            let (rect, rad) = match masked {
                Some(_) => {
                    let c = self.clip;
                    self.open_segment(self.scissor_of(c));
                    (self.rect(x, y, w, h), 0.0)
                }
                None => (rect, radii.iter().fold(0.0f32, |m, &r| m.max(r))),
            };
            let gradient = match g.kind {
                GradientKind::Linear(angle) => {
                    let a = angle.to_radians();
                    Gradient::Linear { rect, size, radius: rad, from, to, direction: [a.cos(), a.sin()] }
                }
                GradientKind::Radial => Gradient::Radial { rect, size, radius: rad, from, to },
                GradientKind::Conic(start) => Gradient::Conic { rect, size, radius: rad, from, to, start_angle: start.to_radians() },
            };
            self.cur().commands.push_gradient(&gradient);
            self.note_last([x, y, x + w, y + h]);
            if let Some(r) = masked {
                self.end_clip_surface(r, window);
            }
        }
        let fill = if fx.gradient.is_some() { Color::TRANSPARENT } else { bg };
        let stroke_all = has_border && uniform_border;
        if fill.is_visible() || stroke_all {
            let radii = if uniform {
                Radii::Uniform(radii[0])
            } else {
                Radii::PerCorner(CornerRadii { tl: radii[0], tr: radii[1], br: radii[2], bl: radii[3] })
            };
            self.cur()
                .commands
                .push_shape_rect(&ShapeRect {
                    rect,
                    size: Size { w, h },
                    radii,
                    fill,
                    stroke: border_color,
                    stroke_width: if stroke_all { bw[0] } else { 0.0 },
                    emulated_clip: false,
                })
                .expect("no emulated clip requested");
            self.note_last([x, y, x + w, y + h]);
        }
        if has_border && !uniform_border {
            // Per-side borders are plain bars along the sides, inside the box.
            let (t, r, b, l) = (bw[0], bw[1], bw[2], bw[3]);
            if t > 0.0 {
                self.shape(x, y, w, t, 0.0, border_color);
            }
            if b > 0.0 {
                self.shape(x, y + h - b, w, b, 0.0, border_color);
            }
            if l > 0.0 {
                self.shape(x, y + t, l, (h - t - b).max(0.0), 0.0, border_color);
            }
            if r > 0.0 {
                self.shape(x + w - r, y + t, r, (h - t - b).max(0.0), 0.0, border_color);
            }
        }
    }

    /// Text runs for the items of segment `seg`, borrowing the tree's strings. The `Vec`'s
    /// allocation is recycled between segments and frames (see `finish_runs`). Aligned text
    /// becomes one run per line (positions come from the engine's own line layout).
    pub fn runs<'a>(&mut self, seg: usize, tree: &'a Tree, core: &mut Context) -> Vec<TextRun<'a>> {
        // Re-type an empty vec: the in-place collect specialisation reuses the allocation.
        let mut runs: Vec<TextRun<'a>> = std::mem::take(&mut self.runs)
            .into_iter()
            .map(|_| unreachable!("recycled vec is empty"))
            .collect();
        let Self { segs, lines, .. } = self;
        for t in &segs[seg].texts {
            let n = &tree.nodes[t.node as usize];
            let ts = &n.tstyle;
            let families: &'a str = &tree.families[ts.family as usize];
            let lh = ts.line_px();
            let color = scale_alpha(n.eff_text_color(), t.alpha);
            let content: &'a str = match n.ext().and_then(|e| e.ellipsized.as_deref()) {
                Some(s) => s,
                None => &n.text,
            };
            let base = TextRun {
                x: t.x,
                y: t.y,
                font_size: ts.size,
                line_height: lh,
                // Exactly the width the text was measured at, so lines break where they were counted.
                max_width: if ts.no_wrap() { 1.0e6 } else { t.w },
                color,
                weight: ts.weight,
                italic: ts.italic,
                families,
                text: content,
            };
            // The engine's run draws with its default breaking; a style that breaks lines some other
            // way (pre-wrap, break-all, keep-all) is drawn line by line from the same layout that
            // measured it, as aligned text is.
            let plain = ts.white_space != WhiteSpace::PreWrap && ts.word_break == WordBreak::Normal;
            if (ts.align == TextAlign::Left && plain) || content.is_empty() {
                runs.push(base);
                continue;
            }
            // One run per laid-out line, shifted by the free space on that line.
            let count = ((t.h / lh).round() as usize).max(1);
            if lines.len() < count {
                lines.resize(count, LineRecord { start_byte: 0, end_byte: 0, width: 0.0, glyph_count: 0 });
            }
            let mut names = [""; 8];
            let mut fam = 0;
            for f in families.split('\0').take(8) {
                names[fam] = f;
                fam += 1;
            }
            let options = ts.layout_options(true);
            let limit = if ts.no_wrap() { 1.0e6 } else { t.w };
            let Ok(m) = core.layout_measure(content, &names[..fam], ts.size, lh, limit, ts.weight, options, Some(&mut lines[..count])) else {
                runs.push(base);
                continue;
            };
            let factor = match ts.align {
                TextAlign::Left => 0.0,
                TextAlign::Center => 0.5,
                TextAlign::Right => 1.0,
            };
            for (i, rec) in lines.iter().take((m.line_count as usize).min(count)).enumerate() {
                let (a, b) = (rec.start_byte as usize, rec.end_byte as usize);
                let Some(slice) = content.get(a..b).map(|s| s.trim_end_matches(['\n', '\r'])) else { continue };
                if slice.is_empty() {
                    continue;
                }
                runs.push(TextRun {
                    x: t.x + ((t.w - rec.width) * factor).max(0.0),
                    y: t.y + i as f32 * lh,
                    max_width: 1.0e6,
                    text: slice,
                    ..base
                });
            }
        }
        runs
    }

    /// Hand the runs vec's allocation back for the next segment.
    pub fn finish_runs(&mut self, mut runs: Vec<TextRun<'_>>) {
        runs.clear();
        self.runs = runs.into_iter().map(|_| unreachable!("cleared")).collect();
    }
}

struct EffectSurface {
    corners: [[f32; 2]; 4],
    filter: Option<BackdropFilter>,
    /// Group opacity the surface is composited back with.
    opacity: f32,
}

pub(crate) const SCROLLBAR_THICK: f32 = 3.0;
pub(crate) const SCROLLBAR_INSET: f32 = 2.0;

/// Offset and length of a scrollbar thumb along a track of `view` pixels for content that
/// overflows by `max` and is scrolled by `scroll`.
pub(crate) fn scrollbar_thumb(view: f32, max: f32, scroll: f32) -> (f32, f32) {
    let thumb = (view * view / (view + max)).max(16.0).min(view);
    ((scroll / max) * (view - thumb), thumb)
}

#[allow(dead_code)]
const _: (u8, u8) = (FLAG_FOCUS, FLAG_HOVER);
