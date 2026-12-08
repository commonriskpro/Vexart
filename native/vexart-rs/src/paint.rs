//! Tree walk: absolute layout -> draw segments. A `Segment` is a `CommandBuffer` of shapes plus
//! the text items that go on top of them, under one hardware scissor. All scratch is owned by
//! `PaintScratch` and reused, so a steady frame does not allocate.
//!
//! Z-order: the walk emits in tree order. Shapes and text are drawn by different pipelines
//! (all shapes of a segment, then all its text), so a shape that comes after text in tree order
//! and overlaps it must start a new segment; the common case (text over backgrounds, no later
//! shape over earlier text) stays one segment. Overlap is tested on a coarse 64x64 grid of the
//! target, which can only add segments, never reorder.
//!
//! Clipping: an `overflow` box opens a segment with the hardware scissor of its (clipped)
//! rectangle and another one when it closes. Children outside the visible window are culled;
//! in long lists the window is found by binary search, so a frame costs O(visible).

use crate::style::*;
use crate::tree::{Kind, Node, Tree};
use vexart_core::{
    Color, CommandBuffer, Context, CornerRadii, Gradient, LayoutOptions, LineRecord, Radii, Rect, Shadow, ShapeRect,
    Size, TextRun, WhiteSpaceMode, WordBreakMode,
};

pub struct TextItem {
    pub node: u32,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// One draw unit: the shapes of a stretch of the tree in order, then its text, under one scissor.
#[derive(Default)]
pub struct Segment {
    pub commands: CommandBuffer,
    pub texts: Vec<TextItem>,
    /// Hardware scissor `[x, y, w, h]` in target pixels; `None` is the whole target.
    pub scissor: Option<[u32; 4]>,
}

impl Segment {
    fn is_empty(&self) -> bool {
        self.commands.is_empty() && self.texts.is_empty()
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

#[derive(Default)]
pub struct PaintScratch {
    segs: Vec<Segment>,
    used: usize,
    occ: Occupancy,
    /// Allocation recycled between frames for `Vec<TextRun<'frame>>`.
    runs: Vec<TextRun<'static>>,
    lines: Vec<LineRecord>,
    tw: f32,
    th: f32,
    /// Visible window `[x0, y0, x1, y1]` (target bounds intersected with the open clips).
    clip: [f32; 4],
}

fn clamp_radii(r: [f32; 4], w: f32, h: f32) -> [f32; 4] {
    let max = (w.min(h) / 2.0).max(0.0);
    r.map(|v| v.clamp(0.0, max))
}

fn intersect(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])]
}

impl PaintScratch {
    /// The segments of the last build, in draw order.
    pub fn segments(&self) -> &[Segment] {
        &self.segs[..self.used]
    }

    /// Total shape batches over all segments.
    pub fn batch_count(&self) -> usize {
        self.segments().iter().map(|s| s.commands.batch_count()).sum()
    }

    fn cur(&mut self) -> &mut Segment {
        &mut self.segs[self.used - 1]
    }

    /// Close the open segment and start a new one with `scissor` (reusing the open one when
    /// it is still empty).
    fn open_segment(&mut self, scissor: Option<[u32; 4]>) {
        if self.used > 0 && self.segs[self.used - 1].is_empty() {
            self.segs[self.used - 1].scissor = scissor;
            return;
        }
        if self.used == self.segs.len() {
            self.segs.push(Segment::default());
        }
        let seg = &mut self.segs[self.used];
        seg.commands.clear();
        seg.texts.clear();
        seg.scissor = scissor;
        self.used += 1;
        self.occ.reset();
    }

    /// The hardware scissor for a visible window (`None` when it is the whole target).
    fn scissor_of(&self, c: [f32; 4]) -> Option<[u32; 4]> {
        if c[0] <= 0.0 && c[1] <= 0.0 && c[2] >= self.tw && c[3] >= self.th {
            return None;
        }
        let x0 = c[0].floor().max(0.0) as u32;
        let y0 = c[1].floor().max(0.0) as u32;
        let x1 = c[2].ceil().max(0.0) as u32;
        let y1 = c[3].ceil().max(0.0) as u32;
        Some([x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0)])
    }

    /// Rebuild the segments from the laid-out tree for a `tw` x `th` target.
    pub fn build(&mut self, tree: &Tree, tw: f32, th: f32) {
        self.used = 0;
        self.tw = tw;
        self.th = th;
        self.clip = [0.0, 0.0, tw, th];
        self.occ.cw = (tw / GRID as f32).max(1.0);
        self.occ.ch = (th / GRID as f32).max(1.0);
        self.occ.reset();
        self.open_segment(None);
        let Some(root) = tree.root() else { return };
        self.paint_node(tree, tree.slot(root), 0.0, 0.0);
    }

    fn paint_node(&mut self, tree: &Tree, idx: u32, ox: f32, oy: f32) {
        let node = &tree.nodes[idx as usize];
        if node.style.hidden {
            return;
        }
        let l = tree.lay(idx);
        let (x, y, w, h) = (ox + l[0], oy + l[1], l[2], l[3]);
        let clip = self.clip;
        match node.kind {
            Kind::Text => {
                if x >= clip[2] || y >= clip[3] || x + w <= clip[0] || y + h <= clip[1] {
                    return;
                }
                self.cur().texts.push(TextItem { node: idx, x, y, w, h });
                self.occ.mark([x, y, x + w, y + h]);
            }
            Kind::Box => {
                // Shadows extend past the box: cull on the extended rectangle.
                let pad = node.style.shadow.map_or(0.0, |s| s.blur.max(0.0).ceil() * 2.0 + s.dx.abs().max(s.dy.abs()));
                if x - pad >= clip[2] || y - pad >= clip[3] || x + w + pad <= clip[0] || y + h + pad <= clip[1] {
                    return;
                }
                self.push_box(node, x, y, w, h);
                if node.children.is_empty() {
                    return;
                }
                let clips = node.clips();
                if clips {
                    let c = intersect(clip, [x, y, x + w, y + h]);
                    if c[0] >= c[2] || c[1] >= c[3] {
                        return;
                    }
                    self.clip = c;
                    let sc = self.scissor_of(c);
                    self.open_segment(sc);
                }
                let s = tree.scroll_eff(idx);
                let (cx, cy) = (x - s[0], y - s[1]);
                let win = self.clip;
                let (lo, hi) = if node.style.dir == Dir::Column { (win[1] - cy, win[3] - cy) } else { (win[0] - cx, win[2] - cx) };
                for &c in &node.children[tree.child_range(idx, lo, hi)] {
                    self.paint_node(tree, c, cx, cy);
                }
                if clips {
                    self.scrollbars(tree, idx, node, x, y, w, h, s);
                    self.clip = clip;
                    let sc = self.scissor_of(clip);
                    self.open_segment(sc);
                }
            }
        }
    }

    /// Scrollbar thumbs of a scroll container (drawn inside its clip, above the content).
    #[allow(clippy::too_many_arguments)]
    fn scrollbars(&mut self, tree: &Tree, idx: u32, node: &Node, x: f32, y: f32, w: f32, h: f32, s: [f32; 2]) {
        let color = node.style.scrollbar;
        if !color.is_visible() {
            return;
        }
        let max = tree.scroll_max(idx);
        const THICK: f32 = 3.0;
        const INSET: f32 = 2.0;
        if max[1] > 0.0 {
            let thumb = (h * h / (h + max[1])).max(16.0).min(h);
            let ty = y + (s[1] / max[1]) * (h - thumb);
            self.shape(x + w - THICK - INSET, ty, THICK, thumb, THICK / 2.0, color);
        }
        if max[0] > 0.0 {
            let thumb = (w * w / (w + max[0])).max(16.0).min(w);
            let tx = x + (s[0] / max[0]) * (w - thumb);
            self.shape(tx, y + h - THICK - INSET, thumb, THICK, THICK / 2.0, color);
        }
    }

    /// Start a new segment when a shape over `[x0,y0,x1,y1]` would otherwise land under text.
    fn order(&mut self, x0: f32, y0: f32, x1: f32, y1: f32) {
        if self.occ.hits([x0, y0, x1, y1]) {
            let scissor = self.cur().scissor;
            self.open_segment(scissor);
        }
    }

    /// A plain filled rounded rectangle.
    fn shape(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, fill: Color) {
        self.order(x, y, x + w, y + h);
        let (twd, thd) = (self.tw as f64, self.th as f64);
        let rect = Rect::from_pixels(x as f64, y as f64, w as f64, h as f64, twd, thd);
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
    }

    fn push_box(&mut self, node: &Node, x: f32, y: f32, w: f32, h: f32) {
        let s = &node.style;
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let bg = node.eff_bg();
        let border_color = node.eff_border();
        let has_border = s.border.width > 0.0 && border_color.is_visible();
        if !(bg.is_visible() || has_border || s.gradient.is_some() || s.shadow.is_some()) {
            return;
        }
        let (xd, yd, wd, hd, twd, thd) = (x as f64, y as f64, w as f64, h as f64, self.tw as f64, self.th as f64);
        let radii = clamp_radii(s.radius, w, h);
        let mut foot = [x, y, x + w, y + h];
        if let Some(sh) = s.shadow {
            let blur = sh.blur.max(0.0);
            let pad = blur.ceil() as f64 * 2.0;
            let left = xd + (sh.dx as f64).min(0.0) - pad;
            let top = yd + (sh.dy as f64).min(0.0) - pad;
            let right = xd + wd + (sh.dx as f64).max(0.0) + pad;
            let bottom = yd + hd + (sh.dy as f64).max(0.0) + pad;
            foot = [left as f32, top as f32, right as f32, bottom as f32];
            self.order(foot[0], foot[1], foot[2], foot[3]);
            self.cur().commands.push_shadow(&Shadow {
                rect: Rect::from_pixels(left, top, right - left, bottom - top, twd, thd),
                color: sh.color,
                radii: CornerRadii { tl: radii[0], tr: radii[1], br: radii[2], bl: radii[3] },
                size: Size { w, h },
                offset: [sh.dx, sh.dy],
                blur,
            });
        } else {
            self.order(foot[0], foot[1], foot[2], foot[3]);
        }
        let rect = Rect::from_pixels(xd, yd, wd, hd, twd, thd);
        let uniform = radii.iter().all(|&r| r == radii[0]);
        if let Some(g) = s.gradient {
            // Kind 12 has one radius: per-corner radii fall back to the top-left one.
            let rad = radii[0];
            let a = g.angle.to_radians();
            self.cur().commands.push_gradient(&Gradient::Linear {
                rect,
                size: Size { w, h },
                radius: rad,
                from: g.from,
                to: g.to,
                direction: [a.cos(), a.sin()],
            });
        }
        let fill = if s.gradient.is_some() { Color::TRANSPARENT } else { bg };
        if fill.is_visible() || has_border {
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
                    stroke_width: if has_border { s.border.width } else { 0.0 },
                    emulated_clip: false,
                })
                .expect("no emulated clip requested");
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
            let color = n.eff_text_color();
            let base = TextRun {
                x: t.x,
                y: t.y,
                font_size: ts.size,
                line_height: lh,
                // Exactly the width the text was measured at, so lines break where they were counted.
                max_width: if ts.nowrap { 1.0e6 } else { t.w },
                color,
                weight: ts.weight,
                italic: ts.italic,
                families,
                text: &n.text,
            };
            if ts.align == TextAlign::Left || n.text.is_empty() {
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
            let options = LayoutOptions {
                italic: ts.italic,
                white_space: if ts.nowrap { WhiteSpaceMode::NoWrap } else { WhiteSpaceMode::Normal },
                word_break: WordBreakMode::Normal,
            };
            let limit = if ts.nowrap { 1.0e6 } else { t.w };
            let Ok(m) = core.layout_measure(&n.text, &names[..fam], ts.size, lh, limit, ts.weight, options, Some(&mut lines[..count])) else {
                runs.push(base);
                continue;
            };
            let factor = if ts.align == TextAlign::Center { 0.5 } else { 1.0 };
            for (i, rec) in lines.iter().take((m.line_count as usize).min(count)).enumerate() {
                let (a, b) = (rec.start_byte as usize, rec.end_byte as usize);
                let Some(slice) = n.text.get(a..b).map(|s| s.trim_end_matches(['\n', '\r'])) else { continue };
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
