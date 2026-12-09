//! The canvas drawing API: a command buffer ([`CanvasContext`]) and the software rasterizer that
//! replays it into a [`Pixmap`], the counterpart of the TypeScript `CanvasContext` and
//! `rasterizeCanvasCommands`.
//!
//! Like the TypeScript engine, canvas commands are rasterized on the CPU into straight-alpha RGBA
//! and uploaded as one texture, so a canvas costs one draw call whatever it contains. The
//! rasterizer is a port of the TypeScript one, arithmetic included (JavaScript `Math.round`
//! rounds halves up, the `text` command draws block glyphs), so the same command list produces
//! the same pixels on both sides.
//!
//! ```
//! use vexart_rs::canvas::{CanvasContext, ShapeStyle, StrokeStyle};
//! use vexart_rs::style::rgba;
//!
//! let mut ctx = CanvasContext::new();
//! ctx.rect(2.0, 2.0, 20.0, 10.0, ShapeStyle::fill(rgba(0x2563ebff)).radius(3.0));
//! ctx.line(0.0, 0.0, 31.0, 15.0, StrokeStyle::new(rgba(0xffffffff)).width(2.0));
//! let pixmap = ctx.rasterize(32, 16).expect("a canvas of this size");
//! assert_eq!(pixmap.rgba.len(), 32 * 16 * 4);
//! ```

use crate::media::Pixmap;
use vexart_core::Color;

/// Canvases larger than this on either side are not rasterized (the TypeScript limit).
pub const MAX_SIDE: u32 = 4096;

/// How the canvas content is placed (set by the owner of the canvas; the rasterizer replays
/// commands in canvas pixels and does not apply it).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    /// Horizontal pan.
    pub x: f64,
    /// Vertical pan.
    pub y: f64,
    /// Zoom factor.
    pub zoom: f64,
}

impl Default for Viewport {
    fn default() -> Self {
        Self { x: 0.0, y: 0.0, zoom: 1.0 }
    }
}

/// A line, bezier or other stroked-only primitive's pen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StrokeStyle {
    /// Pen colour.
    pub color: Color,
    /// Pen width in pixels (default 1).
    pub width: f64,
}

impl StrokeStyle {
    /// A one pixel pen of `color`.
    pub fn new(color: Color) -> Self {
        Self { color, width: 1.0 }
    }

    /// The pen width.
    pub fn width(mut self, width: f64) -> Self {
        self.width = width;
        self
    }
}

/// A glow added around a shape.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShapeGlow {
    /// Glow colour.
    pub color: Color,
    /// How far the glow reaches past the shape.
    pub radius: f64,
    /// 0 to 100 (default 80).
    pub intensity: f64,
}

impl ShapeGlow {
    /// A glow of `radius` pixels at the default intensity.
    pub fn new(color: Color, radius: f64) -> Self {
        Self { color, radius, intensity: 80.0 }
    }
}

/// Fill, stroke and extras of a shape.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShapeStyle {
    /// Fill colour; `None` leaves the inside unpainted.
    pub fill: Option<Color>,
    /// Outline colour.
    pub stroke: Option<Color>,
    /// Outline width in pixels (default 1).
    pub stroke_width: f64,
    /// A glow behind the shape.
    pub glow: Option<ShapeGlow>,
    /// Corner radius of a rectangle.
    pub radius: f64,
    /// Rotation of a polygon, degrees.
    pub rotation: f64,
}

impl Default for ShapeStyle {
    fn default() -> Self {
        Self { fill: None, stroke: None, stroke_width: 1.0, glow: None, radius: 0.0, rotation: 0.0 }
    }
}

impl ShapeStyle {
    /// A filled shape.
    pub fn fill(color: Color) -> Self {
        Self { fill: Some(color), ..Self::default() }
    }

    /// An outlined shape.
    pub fn stroke(color: Color, width: f64) -> Self {
        Self { stroke: Some(color), stroke_width: width, ..Self::default() }
    }

    /// Also outline the shape.
    pub fn with_stroke(mut self, color: Color, width: f64) -> Self {
        self.stroke = Some(color);
        self.stroke_width = width;
        self
    }

    /// Add a glow.
    pub fn with_glow(mut self, glow: ShapeGlow) -> Self {
        self.glow = Some(glow);
        self
    }

    /// The corner radius of a rectangle.
    pub fn radius(mut self, radius: f64) -> Self {
        self.radius = radius;
        self
    }

    /// The rotation of a polygon in degrees.
    pub fn rotation(mut self, degrees: f64) -> Self {
        self.rotation = degrees;
        self
    }
}

/// One colour stop of a nebula.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NebulaStop {
    /// Stop colour.
    pub color: Color,
    /// Position 0 to 1 (also scales the blob radius).
    pub position: f64,
}

/// Tuning of [`CanvasContext::nebula`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NebulaOptions {
    /// Random seed.
    pub seed: u32,
    /// Noise scale (kept for the display list; the CPU rasterizer scatters one blob per stop).
    pub scale: f64,
    /// Noise octaves (as above).
    pub octaves: f64,
    /// Noise gain (as above).
    pub gain: f64,
    /// Noise lacunarity (as above).
    pub lacunarity: f64,
    /// Domain warp (as above).
    pub warp: f64,
    /// Detail (as above).
    pub detail: f64,
    /// Opacity of the blobs, 0 to 100.
    pub dust: f64,
}

impl Default for NebulaOptions {
    fn default() -> Self {
        Self { seed: 1, scale: 160.0, octaves: 5.0, gain: 55.0, lacunarity: 210.0, warp: 52.0, detail: 72.0, dust: 46.0 }
    }
}

/// Tuning of [`CanvasContext::starfield`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StarfieldOptions {
    /// Random seed.
    pub seed: u32,
    /// Number of stars.
    pub count: u32,
    /// Number of clusters (kept for the display list).
    pub cluster_count: u32,
    /// Stars per cluster (kept for the display list).
    pub cluster_stars: u32,
    /// Colour of a third of the stars.
    pub warm: Color,
    /// Colour of a third of the stars.
    pub neutral: Color,
    /// Colour of the rest.
    pub cool: Color,
}

impl Default for StarfieldOptions {
    fn default() -> Self {
        Self {
            seed: 1,
            count: 240,
            cluster_count: 5,
            cluster_stars: 45,
            warm: Color::from_rgba_u32(0xf3d7a1d0),
            neutral: Color::from_rgba_u32(0xffffffd0),
            cool: Color::from_rgba_u32(0xbfd8ffe0),
        }
    }
}

/// One recorded drawing command. Coordinates are canvas pixels; colours are straight alpha.
#[derive(Debug, Clone, PartialEq)]
pub enum DrawCmd {
    /// A line segment.
    Line {
        /// Start x.
        x0: f64,
        /// Start y.
        y0: f64,
        /// End x.
        x1: f64,
        /// End y.
        y1: f64,
        /// Pen colour.
        color: Color,
        /// Pen width.
        width: f64,
    },
    /// A quadratic bezier.
    Bezier {
        /// Start x.
        x0: f64,
        /// Start y.
        y0: f64,
        /// Control point x.
        cx: f64,
        /// Control point y.
        cy: f64,
        /// End x.
        x1: f64,
        /// End y.
        y1: f64,
        /// Pen colour.
        color: Color,
        /// Pen width.
        width: f64,
    },
    /// A circle or ellipse.
    Circle {
        /// Centre x.
        cx: f64,
        /// Centre y.
        cy: f64,
        /// Horizontal radius.
        rx: f64,
        /// Vertical radius.
        ry: f64,
        /// Fill colour.
        fill: Option<Color>,
        /// Outline colour.
        stroke: Option<Color>,
        /// Outline width.
        stroke_width: f64,
    },
    /// A rectangle.
    Rect {
        /// Left edge.
        x: f64,
        /// Top edge.
        y: f64,
        /// Width.
        w: f64,
        /// Height.
        h: f64,
        /// Fill colour.
        fill: Option<Color>,
        /// Outline colour.
        stroke: Option<Color>,
        /// Outline width.
        stroke_width: f64,
        /// Corner radius.
        radius: f64,
    },
    /// A regular polygon.
    Polygon {
        /// Centre x.
        cx: f64,
        /// Centre y.
        cy: f64,
        /// Circumscribed radius.
        radius: f64,
        /// Number of sides (at least 3).
        sides: u32,
        /// Rotation in degrees.
        rotation: f64,
        /// Fill colour.
        fill: Option<Color>,
        /// Outline colour.
        stroke: Option<Color>,
        /// Outline width.
        stroke_width: f64,
    },
    /// Block-glyph text (the TypeScript rasterizer draws placeholder blocks, not a font).
    Text {
        /// Left edge.
        x: f64,
        /// Top edge.
        y: f64,
        /// The text; each non-space character is a 6 pixel cell.
        text: String,
        /// Text colour.
        color: Color,
    },
    /// A radial glow.
    Glow {
        /// Centre x.
        cx: f64,
        /// Centre y.
        cy: f64,
        /// Horizontal reach.
        rx: f64,
        /// Vertical reach.
        ry: f64,
        /// Glow colour.
        color: Color,
        /// 0 to 100.
        intensity: f64,
    },
    /// A straight-alpha RGBA image scaled to the rectangle.
    Image {
        /// Left edge.
        x: f64,
        /// Top edge.
        y: f64,
        /// Drawn width.
        w: f64,
        /// Drawn height.
        h: f64,
        /// RGBA8 pixels, `img_w * img_h * 4` bytes.
        data: Vec<u8>,
        /// Source width in pixels.
        img_w: u32,
        /// Source height in pixels.
        img_h: u32,
        /// Opacity multiplier, 0 to 1.
        opacity: f64,
    },
    /// A circle fading from `from` at the centre to `to` at the edge.
    RadialGradient {
        /// Centre x.
        cx: f64,
        /// Centre y.
        cy: f64,
        /// Radius.
        radius: f64,
        /// Colour at the centre.
        from: Color,
        /// Colour at the edge.
        to: Color,
    },
    /// A linear gradient over a rectangle.
    LinearGradient {
        /// Left edge.
        x: f64,
        /// Top edge.
        y: f64,
        /// Width.
        w: f64,
        /// Height.
        h: f64,
        /// Colour at the start.
        from: Color,
        /// Colour at the end.
        to: Color,
        /// Direction in degrees (0 left to right, 90 top to bottom).
        angle: f64,
    },
    /// A procedural nebula.
    Nebula {
        /// Left edge.
        x: f64,
        /// Top edge.
        y: f64,
        /// Width.
        w: f64,
        /// Height.
        h: f64,
        /// One blob per stop.
        stops: Vec<NebulaStop>,
        /// Tuning.
        options: NebulaOptions,
    },
    /// A procedural starfield.
    Starfield {
        /// Left edge.
        x: f64,
        /// Top edge.
        y: f64,
        /// Width.
        w: f64,
        /// Height.
        h: f64,
        /// Tuning.
        options: StarfieldOptions,
    },
}

/// The drawing context: records commands; [`rasterize`](Self::rasterize) turns them into pixels.
#[derive(Debug, Clone, Default)]
pub struct CanvasContext {
    commands: Vec<DrawCmd>,
    /// The current viewport (informational; see [`Viewport`]).
    pub viewport: Viewport,
}

impl CanvasContext {
    /// An empty context with the identity viewport.
    pub fn new() -> Self {
        Self::default()
    }

    /// An empty context with `viewport`.
    pub fn with_viewport(viewport: Viewport) -> Self {
        Self { commands: Vec::new(), viewport }
    }

    /// Forget the recorded commands and set the viewport.
    pub fn reset(&mut self, viewport: Viewport) {
        self.commands.clear();
        self.viewport = viewport;
    }

    /// The recorded commands.
    pub fn commands(&self) -> &[DrawCmd] {
        &self.commands
    }

    /// Replay the commands into a fresh `w` x `h` pixmap; `None` above [`MAX_SIDE`].
    pub fn rasterize(&self, w: u32, h: u32) -> Option<Pixmap> {
        rasterize(&self.commands, w, h)
    }

    /// A line segment.
    pub fn line(&mut self, x0: f64, y0: f64, x1: f64, y1: f64, style: StrokeStyle) {
        self.commands.push(DrawCmd::Line { x0, y0, x1, y1, color: style.color, width: style.width });
    }

    /// A quadratic bezier from (`x0`, `y0`) through control point (`cx`, `cy`) to (`x1`, `y1`).
    #[allow(clippy::too_many_arguments)]
    pub fn bezier(&mut self, x0: f64, y0: f64, cx: f64, cy: f64, x1: f64, y1: f64, style: StrokeStyle) {
        self.commands.push(DrawCmd::Bezier { x0, y0, cx, cy, x1, y1, color: style.color, width: style.width });
    }

    /// A circle.
    pub fn circle(&mut self, cx: f64, cy: f64, radius: f64, style: ShapeStyle) {
        self.commands.push(DrawCmd::Circle { cx, cy, rx: radius, ry: radius, fill: style.fill, stroke: style.stroke, stroke_width: style.stroke_width });
        if let Some(g) = style.glow {
            self.glow(cx, cy, radius + g.radius, radius + g.radius, g.color, g.intensity);
        }
    }

    /// An ellipse (a glow in `style` is ignored, like the TypeScript context).
    pub fn ellipse(&mut self, cx: f64, cy: f64, rx: f64, ry: f64, style: ShapeStyle) {
        self.commands.push(DrawCmd::Circle { cx, cy, rx, ry, fill: style.fill, stroke: style.stroke, stroke_width: style.stroke_width });
    }

    /// A regular polygon (3 triangle, 4 square, 5 pentagon, ...) inscribed in `radius`.
    pub fn polygon(&mut self, cx: f64, cy: f64, radius: f64, sides: u32, style: ShapeStyle) {
        self.commands.push(DrawCmd::Polygon { cx, cy, radius, sides, rotation: style.rotation, fill: style.fill, stroke: style.stroke, stroke_width: style.stroke_width });
        if let Some(g) = style.glow {
            self.glow(cx, cy, radius + g.radius, radius + g.radius, g.color, g.intensity);
        }
    }

    /// A rectangle, optionally rounded (a glow is approximated by an ellipse around the centre).
    pub fn rect(&mut self, x: f64, y: f64, w: f64, h: f64, style: ShapeStyle) {
        self.commands.push(DrawCmd::Rect { x, y, w, h, fill: style.fill, stroke: style.stroke, stroke_width: style.stroke_width, radius: style.radius });
        if let Some(g) = style.glow {
            self.glow(x + w / 2.0, y + h / 2.0, w / 2.0 + g.radius, h / 2.0 + g.radius, g.color, g.intensity);
        }
    }

    /// Block-glyph text at a position.
    pub fn text(&mut self, x: f64, y: f64, text: &str, color: Color) {
        self.commands.push(DrawCmd::Text { x, y, text: text.to_owned(), color });
    }

    /// A glow (useful for highlights); `intensity` is 0 to 100.
    pub fn glow(&mut self, cx: f64, cy: f64, rx: f64, ry: f64, color: Color, intensity: f64) {
        self.commands.push(DrawCmd::Glow { cx, cy, rx, ry, color, intensity });
    }

    /// A decoded straight-alpha RGBA image (`img_w` x `img_h`), scaled to the rectangle.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_image(&mut self, x: f64, y: f64, w: f64, h: f64, data: Vec<u8>, img_w: u32, img_h: u32, opacity: f64) {
        self.commands.push(DrawCmd::Image { x, y, w, h, data, img_w, img_h, opacity });
    }

    /// A radial gradient: `from` at the centre, `to` at the edge.
    pub fn radial_gradient(&mut self, cx: f64, cy: f64, radius: f64, from: Color, to: Color) {
        self.commands.push(DrawCmd::RadialGradient { cx, cy, radius, from, to });
    }

    /// A linear gradient over a rectangle; `angle` in degrees (0 left to right, 90 top to bottom).
    #[allow(clippy::too_many_arguments)]
    pub fn linear_gradient(&mut self, x: f64, y: f64, w: f64, h: f64, from: Color, to: Color, angle: f64) {
        self.commands.push(DrawCmd::LinearGradient { x, y, w, h, from, to, angle });
    }

    /// A procedural nebula. Bake it once into an offscreen buffer for static scenes.
    pub fn nebula(&mut self, x: f64, y: f64, w: f64, h: f64, stops: &[NebulaStop], options: NebulaOptions) {
        self.commands.push(DrawCmd::Nebula { x, y, w, h, stops: stops.to_vec(), options });
    }

    /// A procedural starfield. Bake it once into an offscreen buffer for static scenes.
    pub fn starfield(&mut self, x: f64, y: f64, w: f64, h: f64, options: StarfieldOptions) {
        self.commands.push(DrawCmd::Starfield { x, y, w, h, options });
    }
}

// ---- the rasterizer ----

/// Replay `commands` into a fresh `w` x `h` pixmap; `None` above [`MAX_SIDE`].
pub fn rasterize(commands: &[DrawCmd], w: u32, h: u32) -> Option<Pixmap> {
    let (w, h) = (w.max(1), h.max(1));
    if w > MAX_SIDE || h > MAX_SIDE {
        return None;
    }
    let mut pm = Pixmap::new(w, h);
    for c in commands {
        replay(c, &mut pm);
    }
    Some(pm)
}

#[derive(Clone, Copy)]
struct Px {
    r: f64,
    g: f64,
    b: f64,
    a: f64,
}

#[derive(Clone, Copy)]
struct Pt {
    x: f64,
    y: f64,
}

/// JavaScript `Math.round`: halves round up.
fn jsr(v: f64) -> f64 {
    (v + 0.5).floor()
}

fn clamp(v: f64, lo: f64, hi: f64) -> f64 {
    v.max(lo).min(hi)
}

fn px(c: Color, opacity: f64) -> Px {
    Px { r: c.r as f64, g: c.g as f64, b: c.b as f64, a: clamp(jsr(c.a as f64 * opacity), 0.0, 255.0) }
}

fn mix(from: Color, to: Color, t: f64) -> Px {
    let (a, b, k) = (px(from, 1.0), px(to, 1.0), clamp(t, 0.0, 1.0));
    Px { r: jsr(a.r + (b.r - a.r) * k), g: jsr(a.g + (b.g - a.g) * k), b: jsr(a.b + (b.b - a.b) * k), a: jsr(a.a + (b.a - a.a) * k) }
}

fn blend(pm: &mut Pixmap, x: f64, y: f64, c: Px) {
    let (ix, iy) = (jsr(x), jsr(y));
    if ix < 0.0 || iy < 0.0 || ix >= pm.w as f64 || iy >= pm.h as f64 || c.a <= 0.0 {
        return;
    }
    let i = (iy as usize * pm.w as usize + ix as usize) * 4;
    let d = &mut pm.rgba[i..i + 4];
    let (sa, da) = (c.a / 255.0, d[3] as f64 / 255.0);
    let oa = sa + da * (1.0 - sa);
    if oa <= 0.0 {
        return;
    }
    d[0] = jsr((c.r * sa + d[0] as f64 * da * (1.0 - sa)) / oa) as u8;
    d[1] = jsr((c.g * sa + d[1] as f64 * da * (1.0 - sa)) / oa) as u8;
    d[2] = jsr((c.b * sa + d[2] as f64 * da * (1.0 - sa)) / oa) as u8;
    d[3] = jsr(oa * 255.0) as u8;
}

#[allow(clippy::too_many_arguments)]
fn fill_rect(pm: &mut Pixmap, x: f64, y: f64, w: f64, h: f64, c: Px, radius: f64) {
    let (left, top) = (x.floor().max(0.0), y.floor().max(0.0));
    let (right, bottom) = ((x + w).ceil().min(pm.w as f64), (y + h).ceil().min(pm.h as f64));
    let r = clamp(radius, 0.0, w.min(h) / 2.0);
    let mut py = top;
    while py < bottom {
        let mut pxl = left;
        while pxl < right {
            let mut inside = true;
            if r > 0.0 {
                let cx = if pxl < x + r { x + r } else if pxl > x + w - r { x + w - r } else { pxl };
                let cy = if py < y + r { y + r } else if py > y + h - r { y + h - r } else { py };
                let (dx, dy) = (pxl - cx, py - cy);
                inside = dx * dx + dy * dy <= r * r;
            }
            if inside {
                blend(pm, pxl, py, c);
            }
            pxl += 1.0;
        }
        py += 1.0;
    }
}

#[allow(clippy::too_many_arguments)]
fn stroke_rect(pm: &mut Pixmap, x: f64, y: f64, w: f64, h: f64, c: Px, stroke: f64, radius: f64) {
    let s = jsr(stroke).max(1.0);
    fill_rect(pm, x, y, w, s, c, radius);
    fill_rect(pm, x, y + h - s, w, s, c, radius);
    fill_rect(pm, x, y, s, h, c, radius);
    fill_rect(pm, x + w - s, y, s, h, c, radius);
}

fn draw_line(pm: &mut Pixmap, a: Pt, b: Pt, c: Px, width: f64) {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len = dx.hypot(dy);
    let steps = (len * 2.0).ceil().max(1.0) as i64;
    let radius = (width / 2.0).max(0.5);
    for i in 0..=steps {
        let t = i as f64 / steps as f64;
        let (x, y) = (a.x + dx * t, a.y + dy * t);
        fill_rect(pm, x - radius, y - radius, radius * 2.0, radius * 2.0, c, radius);
    }
}

fn draw_bezier(pm: &mut Pixmap, s: Pt, c: Pt, e: Pt, color: Px, width: f64) {
    let mut prev = s;
    for i in 1..=48 {
        let t = i as f64 / 48.0;
        let inv = 1.0 - t;
        let p = Pt { x: inv * inv * s.x + 2.0 * inv * t * c.x + t * t * e.x, y: inv * inv * s.y + 2.0 * inv * t * c.y + t * t * e.y };
        draw_line(pm, prev, p, color, width);
        prev = p;
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_ellipse(pm: &mut Pixmap, cx: f64, cy: f64, rx: f64, ry: f64, fill: Option<Px>, stroke: Option<Px>, sw: f64) {
    let (left, top) = ((cx - rx - sw).floor().max(0.0), (cy - ry - sw).floor().max(0.0));
    let (right, bottom) = ((cx + rx + sw).ceil().min(pm.w as f64), (cy + ry + sw).ceil().min(pm.h as f64));
    let band = (sw / rx.max(ry)).max(0.01);
    let mut y = top;
    while y < bottom {
        let mut x = left;
        while x < right {
            let nx = (x + 0.5 - cx) / rx.max(0.001);
            let ny = (y + 0.5 - cy) / ry.max(0.001);
            let d = nx * nx + ny * ny;
            if let Some(f) = fill {
                if d <= 1.0 {
                    blend(pm, x, y, f);
                }
            }
            if let Some(s) = stroke {
                if (d.sqrt() - 1.0).abs() <= band {
                    blend(pm, x, y, s);
                }
            }
            x += 1.0;
        }
        y += 1.0;
    }
}

fn polygon_points(cx: f64, cy: f64, radius: f64, sides: u32, rotation: f64) -> Vec<Pt> {
    let count = sides.max(3);
    let base = rotation.to_radians();
    (0..count)
        .map(|i| {
            let angle = base + (i as f64 / count as f64) * std::f64::consts::TAU;
            Pt { x: cx + angle.cos() * radius, y: cy + angle.sin() * radius }
        })
        .collect()
}

fn in_polygon(p: Pt, poly: &[Pt]) -> bool {
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let (pi, pj) = (poly[i], poly[j]);
        let span = pj.y - pi.y;
        let hit = (pi.y > p.y) != (pj.y > p.y) && p.x < (pj.x - pi.x) * (p.y - pi.y) / (if span == 0.0 { 1.0 } else { span }) + pi.x;
        if hit {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn draw_polygon(pm: &mut Pixmap, pts: &[Pt], fill: Option<Px>, stroke: Option<Px>, sw: f64) {
    let xs = pts.iter().map(|p| p.x);
    let ys = pts.iter().map(|p| p.y);
    let (minx, maxx) = (xs.clone().fold(f64::INFINITY, f64::min), xs.fold(f64::NEG_INFINITY, f64::max));
    let (miny, maxy) = (ys.clone().fold(f64::INFINITY, f64::min), ys.fold(f64::NEG_INFINITY, f64::max));
    let (left, top) = ((minx - sw).floor().max(0.0), (miny - sw).floor().max(0.0));
    let (right, bottom) = ((maxx + sw).ceil().min(pm.w as f64), (maxy + sw).ceil().min(pm.h as f64));
    if let Some(f) = fill {
        let mut y = top;
        while y < bottom {
            let mut x = left;
            while x < right {
                if in_polygon(Pt { x: x + 0.5, y: y + 0.5 }, pts) {
                    blend(pm, x, y, f);
                }
                x += 1.0;
            }
            y += 1.0;
        }
    }
    if let Some(s) = stroke {
        for i in 0..pts.len() {
            draw_line(pm, pts[i], pts[(i + 1) % pts.len()], s, sw);
        }
    }
}

fn draw_glow(pm: &mut Pixmap, cx: f64, cy: f64, rx: f64, ry: f64, color: Color, intensity: f64) {
    let base = px(color, clamp(intensity / 100.0, 0.0, 1.0));
    let (left, top) = ((cx - rx).floor().max(0.0), (cy - ry).floor().max(0.0));
    let (right, bottom) = ((cx + rx).ceil().min(pm.w as f64), (cy + ry).ceil().min(pm.h as f64));
    let mut y = top;
    while y < bottom {
        let mut x = left;
        while x < right {
            let dx = (x + 0.5 - cx) / rx.max(0.001);
            let dy = (y + 0.5 - cy) / ry.max(0.001);
            let d = (dx * dx + dy * dy).sqrt();
            if d <= 1.0 {
                blend(pm, x, y, Px { a: jsr(base.a * (1.0 - d) * (1.0 - d)), ..base });
            }
            x += 1.0;
        }
        y += 1.0;
    }
}

fn draw_text(pm: &mut Pixmap, x: f64, y: f64, text: &str, c: Color) {
    let base = px(c, 1.0);
    for (i, ch) in text.chars().enumerate() {
        if ch == ' ' {
            continue;
        }
        let gx = x + i as f64 * 6.0;
        fill_rect(pm, gx, y, 4.0, 9.0, Px { a: jsr(base.a * 0.82), ..base }, 1.0);
        fill_rect(pm, gx + 1.0, y + 1.0, 2.0, 7.0, base, 1.0);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_image(pm: &mut Pixmap, x: f64, y: f64, w: f64, h: f64, src: &[u8], iw: u32, ih: u32, opacity: f64) {
    if iw == 0 || ih == 0 {
        return;
    }
    let (left, top) = (x.floor().max(0.0), y.floor().max(0.0));
    let (right, bottom) = ((x + w).ceil().min(pm.w as f64), (y + h).ceil().min(pm.h as f64));
    let mut py = top;
    while py < bottom {
        let mut pxl = left;
        while pxl < right {
            let sx = clamp((((pxl - x) / w.max(1.0)) * iw as f64).floor(), 0.0, iw as f64 - 1.0) as usize;
            let sy = clamp((((py - y) / h.max(1.0)) * ih as f64).floor(), 0.0, ih as f64 - 1.0) as usize;
            let i = (sy * iw as usize + sx) * 4;
            let at = |k: usize| src.get(i + k).copied().unwrap_or(0) as f64;
            blend(pm, pxl, py, Px { r: at(0), g: at(1), b: at(2), a: jsr(at(3) * opacity) });
            pxl += 1.0;
        }
        py += 1.0;
    }
}

/// The TypeScript canvas random source (a mulberry-style generator).
struct Rand(u32);

impl Rand {
    fn next(&mut self) -> f64 {
        let s = self.0;
        let s = (s ^ (s >> 15)).wrapping_mul(1 | s);
        let s = s ^ s.wrapping_add((s ^ (s >> 7)).wrapping_mul(61 | s));
        self.0 = s;
        (s ^ (s >> 14)) as f64 / 4_294_967_296.0
    }
}

fn replay(cmd: &DrawCmd, pm: &mut Pixmap) {
    match cmd {
        DrawCmd::Rect { x, y, w, h, fill, stroke, stroke_width, radius } => {
            if let Some(f) = fill {
                fill_rect(pm, *x, *y, *w, *h, px(*f, 1.0), *radius);
            }
            if let Some(s) = stroke {
                stroke_rect(pm, *x, *y, *w, *h, px(*s, 1.0), *stroke_width, *radius);
            }
        }
        DrawCmd::Line { x0, y0, x1, y1, color, width } => draw_line(pm, Pt { x: *x0, y: *y0 }, Pt { x: *x1, y: *y1 }, px(*color, 1.0), *width),
        DrawCmd::Bezier { x0, y0, cx, cy, x1, y1, color, width } => {
            draw_bezier(pm, Pt { x: *x0, y: *y0 }, Pt { x: *cx, y: *cy }, Pt { x: *x1, y: *y1 }, px(*color, 1.0), *width)
        }
        DrawCmd::Circle { cx, cy, rx, ry, fill, stroke, stroke_width } => {
            draw_ellipse(pm, *cx, *cy, *rx, *ry, fill.map(|c| px(c, 1.0)), stroke.map(|c| px(c, 1.0)), *stroke_width)
        }
        DrawCmd::Polygon { cx, cy, radius, sides, rotation, fill, stroke, stroke_width } => {
            draw_polygon(pm, &polygon_points(*cx, *cy, *radius, *sides, *rotation), fill.map(|c| px(c, 1.0)), stroke.map(|c| px(c, 1.0)), *stroke_width)
        }
        DrawCmd::Text { x, y, text, color } => draw_text(pm, *x, *y, text, *color),
        DrawCmd::Glow { cx, cy, rx, ry, color, intensity } => draw_glow(pm, *cx, *cy, *rx, *ry, *color, *intensity),
        DrawCmd::Image { x, y, w, h, data, img_w, img_h, opacity } => draw_image(pm, *x, *y, *w, *h, data, *img_w, *img_h, *opacity),
        DrawCmd::RadialGradient { cx, cy, radius, from, to } => {
            let (left, top) = ((cx - radius).floor().max(0.0), (cy - radius).floor().max(0.0));
            let (right, bottom) = ((cx + radius).ceil().min(pm.w as f64), (cy + radius).ceil().min(pm.h as f64));
            let mut y = top;
            while y < bottom {
                let mut x = left;
                while x < right {
                    let d = (x + 0.5 - cx).hypot(y + 0.5 - cy) / radius.max(1.0);
                    if d <= 1.0 {
                        blend(pm, x, y, mix(*from, *to, d));
                    }
                    x += 1.0;
                }
                y += 1.0;
            }
        }
        DrawCmd::LinearGradient { x, y, w, h, from, to, angle } => {
            let a = angle.to_radians();
            let (dx, dy) = (a.cos(), a.sin());
            let (left, top) = (x.floor().max(0.0), y.floor().max(0.0));
            let (right, bottom) = ((x + w).ceil().min(pm.w as f64), (y + h).ceil().min(pm.h as f64));
            let len = {
                let l = (w * dx).abs() + (h * dy).abs();
                if l == 0.0 { 1.0 } else { l }
            };
            let mut py = top;
            while py < bottom {
                let mut pxl = left;
                while pxl < right {
                    let t = ((pxl - x) * dx + (py - y) * dy) / len + 0.5;
                    blend(pm, pxl, py, mix(*from, *to, t));
                    pxl += 1.0;
                }
                py += 1.0;
            }
        }
        DrawCmd::Starfield { x, y, w, h, options } => {
            let mut rand = Rand(options.seed);
            for _ in 0..options.count {
                let sx = x + rand.next() * w;
                let sy = y + rand.next() * h;
                let pick = rand.next();
                let color = if pick < 0.33 { options.warm } else if pick < 0.66 { options.neutral } else { options.cool };
                let rx = 2.0 + rand.next() * 3.0;
                let ry = 2.0 + rand.next() * 3.0;
                let intensity = 55.0 + rand.next() * 30.0;
                draw_glow(pm, sx, sy, rx, ry, color, intensity);
            }
        }
        DrawCmd::Nebula { x, y, w, h, stops, options } => {
            let mut rand = Rand(options.seed);
            for stop in stops {
                let cx = x + rand.next() * w;
                let cy = y + rand.next() * h;
                let radius = w.max(*h) * clamp(stop.position, 0.05, 1.0);
                let ry = radius * (0.55 + rand.next() * 0.5);
                draw_glow(pm, cx, cy, radius, ry, stop.color, options.dust);
            }
        }
    }
}
