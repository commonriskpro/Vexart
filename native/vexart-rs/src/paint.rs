//! Tree walk: absolute layout -> `CommandBuffer` (shapes, shadows, gradients) and a list of
//! text items. All scratch is owned by `PaintScratch` and reused, so a steady frame does not
//! allocate.

use crate::style::*;
use crate::tree::{Kind, Tree};
use vexart_core::{Color, CommandBuffer, CornerRadii, Gradient, Radii, Rect, Shadow, ShapeRect, Size, TextRun};

pub struct TextItem {
    pub node: u32,
    pub x: f32,
    pub y: f32,
    pub w: f32,
}

#[derive(Default)]
pub struct PaintScratch {
    pub commands: CommandBuffer,
    pub texts: Vec<TextItem>,
    stack: Vec<(u32, f32, f32)>,
    /// Allocation recycled between frames for `Vec<TextRun<'frame>>`.
    runs: Vec<TextRun<'static>>,
}

pub const FAMILY: &str = "sans-serif";

fn clamp_radii(r: [f32; 4], w: f32, h: f32) -> [f32; 4] {
    let max = (w.min(h) / 2.0).max(0.0);
    r.map(|v| v.clamp(0.0, max))
}

impl PaintScratch {
    /// Rebuild `commands` and `texts` from the laid-out tree for a `tw` x `th` target.
    pub fn build(&mut self, tree: &Tree, tw: f32, th: f32) {
        self.commands.clear();
        self.texts.clear();
        self.stack.clear();
        let Some(root) = tree.root() else { return };
        // Children are pushed in reverse so the walk pops them in document order (painter's order).
        self.stack.push((root_idx(tree, root), 0.0, 0.0));
        while let Some((idx, ox, oy)) = self.stack.pop() {
            let node = &tree.nodes[idx as usize];
            let l = tree.taffy.layout(node.taffy).expect("layout");
            let (x, y, w, h) = (ox + l.location.x, oy + l.location.y, l.size.width, l.size.height);
            match node.kind {
                Kind::Text => self.texts.push(TextItem { node: idx, x, y, w }),
                Kind::Box => {
                    self.push_box(&node.style, x, y, w, h, tw, th);
                    self.stack.extend(node.children.iter().rev().map(|&c| (c, x, y)));
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn push_box(&mut self, s: &Style, x: f32, y: f32, w: f32, h: f32, tw: f32, th: f32) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let (xd, yd, wd, hd, twd, thd) = (x as f64, y as f64, w as f64, h as f64, tw as f64, th as f64);
        let radii = clamp_radii(s.radius, w, h);
        if let Some(sh) = s.shadow {
            let blur = sh.blur.max(0.0);
            let pad = blur.ceil() as f64 * 2.0;
            let left = xd + (sh.dx as f64).min(0.0) - pad;
            let top = yd + (sh.dy as f64).min(0.0) - pad;
            let right = xd + wd + (sh.dx as f64).max(0.0) + pad;
            let bottom = yd + hd + (sh.dy as f64).max(0.0) + pad;
            self.commands.push_shadow(&Shadow {
                rect: Rect::from_pixels(left, top, right - left, bottom - top, twd, thd),
                color: sh.color,
                radii: CornerRadii { tl: radii[0], tr: radii[1], br: radii[2], bl: radii[3] },
                size: Size { w, h },
                offset: [sh.dx, sh.dy],
                blur,
            });
        }
        let rect = Rect::from_pixels(xd, yd, wd, hd, twd, thd);
        let uniform = radii.iter().all(|&r| r == radii[0]);
        if let Some(g) = s.gradient {
            // Kind 12 has one radius: per-corner radii fall back to the top-left one.
            let rad = radii[0];
            let a = g.angle.to_radians();
            self.commands.push_gradient(&Gradient::Linear {
                rect,
                size: Size { w, h },
                radius: rad,
                from: g.from,
                to: g.to,
                direction: [a.cos(), a.sin()],
            });
        }
        let has_border = s.border.width > 0.0 && s.border.color.is_visible();
        let fill = if s.gradient.is_some() { Color::TRANSPARENT } else { s.bg };
        if fill.is_visible() || has_border {
            let radii = if uniform {
                Radii::Uniform(radii[0])
            } else {
                Radii::PerCorner(CornerRadii { tl: radii[0], tr: radii[1], br: radii[2], bl: radii[3] })
            };
            self.commands
                .push_shape_rect(&ShapeRect {
                    rect,
                    size: Size { w, h },
                    radii,
                    fill,
                    stroke: s.border.color,
                    stroke_width: if has_border { s.border.width } else { 0.0 },
                    emulated_clip: false,
                })
                .expect("no emulated clip requested");
        }
    }

    /// Text runs for the items of this frame, borrowing the tree's strings. The `Vec`'s
    /// allocation is recycled between frames (see `finish_runs`).
    pub fn runs<'a>(&mut self, tree: &'a Tree) -> Vec<TextRun<'a>> {
        // Re-type an empty vec: the in-place collect specialisation reuses the allocation.
        let mut runs: Vec<TextRun<'a>> = std::mem::take(&mut self.runs)
            .into_iter()
            .map(|_| unreachable!("recycled vec is empty"))
            .collect();
        runs.extend(self.texts.iter().map(|t| {
            let n = &tree.nodes[t.node as usize];
            TextRun {
                x: t.x,
                y: t.y,
                font_size: n.tstyle.size,
                line_height: (n.tstyle.size * 1.2).ceil(),
                max_width: t.w + 1.0,
                color: n.tstyle.color,
                weight: n.tstyle.weight,
                italic: false,
                families: FAMILY,
                text: &n.text,
            }
        }));
        runs
    }

    /// Hand the runs vec's allocation back for the next frame.
    pub fn finish_runs(&mut self, mut runs: Vec<TextRun<'_>>) {
        runs.clear();
        self.runs = runs.into_iter().map(|_| unreachable!("cleared")).collect();
    }
}

fn root_idx(tree: &Tree, root: crate::tree::NodeId) -> u32 {
    // `NodeId` keeps its index private; the root's slot is the one the tree reports.
    tree.slot(root)
}
