// native/vexart-core/src/paint/ts_oracle.rs
// Test-only transliteration of the retired TypeScript packer (its `gpu-pack.ts` and
// `GeometryStream`, last in commit 0b1c4cc): byte offsets, f64 arithmetic rounded to
// f32 on write, the same has_fill/has_stroke rules, the same run coalescing. It shares no
// code with `shapes.rs`, so a test that compares the two checks the typed path against the
// format the TypeScript engine really emits.

use crate::wire::{GRAPH_MAGIC, GRAPH_VERSION};

fn f32_at(buf: &mut [u8], offset: usize, value: f64) {
    buf[offset..offset + 4].copy_from_slice(&(value as f32).to_le_bytes());
}

fn u32_at(buf: &mut [u8], offset: usize, value: u32) {
    buf[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

/// `writeColorF32`: four channels of `0xRRGGBBAA`, each `/ 255` in f64.
fn color_at(buf: &mut [u8], offset: usize, color: u32) {
    f32_at(buf, offset, ((color >> 24) & 0xff) as f64 / 255.0);
    f32_at(buf, offset + 4, ((color >> 16) & 0xff) as f64 / 255.0);
    f32_at(buf, offset + 8, ((color >> 8) & 0xff) as f64 / 255.0);
    f32_at(buf, offset + 12, (color & 0xff) as f64 / 255.0);
}

/// `GeometryStream`: appends instances, opening a new command whenever the kind changes
/// (and always for scissors).
#[derive(Default)]
pub(crate) struct Stream {
    commands: Vec<(u16, Vec<u8>)>,
}

impl Stream {
    fn reserve(&mut self, kind: u16, stride: usize) -> &mut [u8] {
        let coalesce = kind != 21 && self.commands.last().is_some_and(|(last, _)| *last == kind);
        if !coalesce {
            self.commands.push((kind, Vec::new()));
        }
        let payload = &mut self.commands.last_mut().expect("just pushed").1;
        let start = payload.len();
        payload.resize(start + stride, 0);
        &mut payload[start..]
    }

    #[allow(clippy::too_many_arguments)]
    fn shape_rect(&mut self, kind: u16, x: f64, y: f64, w: f64, h: f64, box_w: f64, box_h: f64, radius: f64, fill: u32, stroke: u32, stroke_width: f64) {
        let v = self.reserve(kind, 80);
        let has_fill = if fill & 0xff > 0 { 1.0 } else { 0.0 };
        let has_stroke = if stroke_width > 0.0 && stroke & 0xff > 0 { 1.0 } else { 0.0 };
        for (i, value) in [x, y, w, h].into_iter().enumerate() {
            f32_at(v, i * 4, value);
        }
        color_at(v, 16, fill);
        color_at(v, 32, stroke);
        for (i, value) in [radius, stroke_width, has_fill, has_stroke, box_w, box_h, 0.0, 0.0].into_iter().enumerate() {
            f32_at(v, 48 + i * 4, value);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn append_shape_rect(&mut self, x: f64, y: f64, w: f64, h: f64, box_w: f64, box_h: f64, radius: f64, fill: u32, stroke: u32, stroke_width: f64) {
        self.shape_rect(1, x, y, w, h, box_w, box_h, radius, fill, stroke, stroke_width);
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn append_shape_rect_emulated(&mut self, x: f64, y: f64, w: f64, h: f64, box_w: f64, box_h: f64, radius: f64, fill: u32, stroke: u32, stroke_width: f64) {
        self.shape_rect(22, x, y, w, h, box_w, box_h, radius, fill, stroke, stroke_width);
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn append_shape_rect_corners(&mut self, x: f64, y: f64, w: f64, h: f64, box_w: f64, box_h: f64, radii: [f64; 4], fill: u32, stroke: u32, stroke_width: f64) {
        let v = self.reserve(2, 96);
        let has_fill = if fill & 0xff > 0 { 1.0 } else { 0.0 };
        let has_stroke = if stroke_width > 0.0 && stroke & 0xff > 0 { 1.0 } else { 0.0 };
        for (i, value) in [x, y, w, h].into_iter().enumerate() {
            f32_at(v, i * 4, value);
        }
        color_at(v, 16, fill);
        color_at(v, 32, stroke);
        let tail = [radii[0], radii[1], radii[2], radii[3], stroke_width, has_fill, has_stroke, box_w, box_h, 0.0, 0.0, 0.0];
        for (i, value) in tail.into_iter().enumerate() {
            f32_at(v, 48 + i * 4, value);
        }
    }

    pub(crate) fn append_glow(&mut self, x: f64, y: f64, w: f64, h: f64, color: u32, intensity: f64) {
        let v = self.reserve(6, 48);
        for (i, value) in [x, y, w, h].into_iter().enumerate() {
            f32_at(v, i * 4, value);
        }
        color_at(v, 16, color);
        f32_at(v, 32, intensity);
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn append_shadow(&mut self, x: f64, y: f64, w: f64, h: f64, color: u32, radii: [f64; 4], box_w: f64, box_h: f64, offset_x: f64, offset_y: f64, blur: f64) {
        let v = self.reserve(20, 80);
        for (i, value) in [x, y, w, h].into_iter().enumerate() {
            f32_at(v, i * 4, value);
        }
        color_at(v, 16, color);
        let tail = [radii[0], radii[1], radii[2], radii[3], box_w, box_h, offset_x, offset_y, blur];
        for (i, value) in tail.into_iter().enumerate() {
            f32_at(v, 32 + i * 4, value);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn append_linear_gradient(&mut self, x: f64, y: f64, w: f64, h: f64, box_w: f64, box_h: f64, radius: f64, from: u32, to: u32, dir_x: f64, dir_y: f64) {
        let v = self.reserve(12, 80);
        for (i, value) in [x, y, w, h, box_w, box_h, radius, 0.0].into_iter().enumerate() {
            f32_at(v, i * 4, value);
        }
        color_at(v, 32, from);
        color_at(v, 48, to);
        f32_at(v, 64, dir_x);
        f32_at(v, 68, dir_y);
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn append_radial_gradient(&mut self, x: f64, y: f64, w: f64, h: f64, box_w: f64, box_h: f64, radius: f64, from: u32, to: u32) {
        let v = self.reserve(13, 80);
        for (i, value) in [x, y, w, h, box_w, box_h, radius, 0.0].into_iter().enumerate() {
            f32_at(v, i * 4, value);
        }
        color_at(v, 32, from);
        color_at(v, 48, to);
    }

    pub(crate) fn append_scissor(&mut self, x: u32, y: u32, w: u32, h: u32) {
        let v = self.reserve(21, 16);
        for (i, value) in [x, y, w, h].into_iter().enumerate() {
            u32_at(v, i * 4, value);
        }
    }

    /// The packed graph, as `GeometryStream.flush` hands it to `vexart_paint_dispatch`.
    pub(crate) fn finish(&self) -> Vec<u8> {
        let body: usize = self.commands.iter().map(|(_, payload)| 8 + payload.len()).sum();
        let mut out = Vec::with_capacity(16 + body);
        out.extend_from_slice(&GRAPH_MAGIC.to_le_bytes());
        out.extend_from_slice(&GRAPH_VERSION.to_le_bytes());
        out.extend_from_slice(&(self.commands.len() as u32).to_le_bytes());
        out.extend_from_slice(&(body as u32).to_le_bytes());
        for (kind, payload) in &self.commands {
            out.extend_from_slice(&kind.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            out.extend_from_slice(payload);
        }
        out
    }
}

/// The same drawing fed to the TypeScript transliteration and to the typed
/// `CommandBuffer`, in pixel coordinates on a `width` x `height` target (the way the TS
/// op packer calls `GeometryStream`). Values are integers or halves so f32 and f64
/// inputs are the same number.
pub(crate) struct Both {
    pub(crate) oracle: Stream,
    pub(crate) typed: super::CommandBuffer,
    width: f64,
    height: f64,
}

impl Both {
    pub(crate) fn new(width: u32, height: u32) -> Self {
        Self { oracle: Stream::default(), typed: super::CommandBuffer::new(), width: width as f64, height: height as f64 }
    }

    fn ndc(&self, left: f64, top: f64, w: f64, h: f64) -> [f64; 4] {
        [
            left / self.width * 2.0 - 1.0,
            1.0 - top / self.height * 2.0,
            w / self.width * 2.0,
            -(h / self.height * 2.0),
        ]
    }

    fn rect(&self, left: f64, top: f64, w: f64, h: f64) -> super::Rect {
        super::Rect::from_pixels(left, top, w, h, self.width, self.height)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn shape_rect(&mut self, left: f64, top: f64, w: f64, h: f64, radius: f64, fill: u32, stroke: u32, stroke_width: f64, emulated: bool) {
        let [x, y, nw, nh] = self.ndc(left, top, w, h);
        if emulated {
            self.oracle.append_shape_rect_emulated(x, y, nw, nh, w, h, radius, fill, stroke, stroke_width);
        } else {
            self.oracle.append_shape_rect(x, y, nw, nh, w, h, radius, fill, stroke, stroke_width);
        }
        let shape = super::ShapeRect {
            rect: self.rect(left, top, w, h),
            size: super::Size { w: w as f32, h: h as f32 },
            radii: super::Radii::Uniform(radius as f32),
            fill: super::Color::from_rgba_u32(fill),
            stroke: super::Color::from_rgba_u32(stroke),
            stroke_width: stroke_width as f32,
            emulated_clip: emulated,
        };
        self.typed.push_shape_rect(&shape).unwrap();
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn shape_rect_corners(&mut self, left: f64, top: f64, w: f64, h: f64, radii: [f64; 4], fill: u32, stroke: u32, stroke_width: f64) {
        let [x, y, nw, nh] = self.ndc(left, top, w, h);
        self.oracle.append_shape_rect_corners(x, y, nw, nh, w, h, radii, fill, stroke, stroke_width);
        let shape = super::ShapeRect {
            rect: self.rect(left, top, w, h),
            size: super::Size { w: w as f32, h: h as f32 },
            radii: super::Radii::PerCorner(super::CornerRadii {
                tl: radii[0] as f32,
                tr: radii[1] as f32,
                br: radii[2] as f32,
                bl: radii[3] as f32,
            }),
            fill: super::Color::from_rgba_u32(fill),
            stroke: super::Color::from_rgba_u32(stroke),
            stroke_width: stroke_width as f32,
            emulated_clip: false,
        };
        self.typed.push_shape_rect(&shape).unwrap();
    }

    pub(crate) fn glow(&mut self, left: f64, top: f64, w: f64, h: f64, color: u32, intensity: f64) {
        let [x, y, nw, nh] = self.ndc(left, top, w, h);
        self.oracle.append_glow(x, y, nw, nh, color, intensity);
        self.typed.push_glow(&super::Glow {
            rect: self.rect(left, top, w, h),
            color: super::Color::from_rgba_u32(color),
            intensity: intensity as f32,
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn shadow(&mut self, left: f64, top: f64, w: f64, h: f64, color: u32, radii: [f64; 4], offset: [f64; 2], blur: f64) {
        let [x, y, nw, nh] = self.ndc(left, top, w, h);
        self.oracle.append_shadow(x, y, nw, nh, color, radii, w, h, offset[0], offset[1], blur);
        self.typed.push_shadow(&super::Shadow {
            rect: self.rect(left, top, w, h),
            color: super::Color::from_rgba_u32(color),
            radii: super::CornerRadii {
                tl: radii[0] as f32,
                tr: radii[1] as f32,
                br: radii[2] as f32,
                bl: radii[3] as f32,
            },
            size: super::Size { w: w as f32, h: h as f32 },
            offset: [offset[0] as f32, offset[1] as f32],
            blur: blur as f32,
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn linear_gradient(&mut self, left: f64, top: f64, w: f64, h: f64, radius: f64, from: u32, to: u32, angle_degrees: f64) {
        let [x, y, nw, nh] = self.ndc(left, top, w, h);
        let (dir_x, dir_y) = ((angle_degrees * std::f64::consts::PI / 180.0).cos(), (angle_degrees * std::f64::consts::PI / 180.0).sin());
        self.oracle.append_linear_gradient(x, y, nw, nh, w, h, radius, from, to, dir_x, dir_y);
        self.typed.push_gradient(&super::Gradient::Linear {
            rect: self.rect(left, top, w, h),
            size: super::Size { w: w as f32, h: h as f32 },
            radius: radius as f32,
            from: super::Color::from_rgba_u32(from),
            to: super::Color::from_rgba_u32(to),
            direction: [dir_x as f32, dir_y as f32],
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn radial_gradient(&mut self, left: f64, top: f64, w: f64, h: f64, radius: f64, from: u32, to: u32) {
        let [x, y, nw, nh] = self.ndc(left, top, w, h);
        self.oracle.append_radial_gradient(x, y, nw, nh, w, h, radius, from, to);
        self.typed.push_gradient(&super::Gradient::Radial {
            rect: self.rect(left, top, w, h),
            size: super::Size { w: w as f32, h: h as f32 },
            radius: radius as f32,
            from: super::Color::from_rgba_u32(from),
            to: super::Color::from_rgba_u32(to),
        });
    }

    pub(crate) fn scissor(&mut self, x: u32, y: u32, w: u32, h: u32) {
        self.oracle.append_scissor(x, y, w, h);
        self.typed.push_scissor(super::Scissor { x, y, w, h });
    }
}

/// The representative command mixes the parity tests compare, as `(name, builder)`.
#[allow(clippy::type_complexity)]
pub(crate) fn mixes() -> Vec<(&'static str, fn(&mut Both))> {
    vec![
        ("rect with stroke", |b| {
            b.shape_rect(4.0, 4.0, 40.0, 24.0, 6.0, 0x3366ccff, 0xffcc00ff, 2.0, false);
            b.shape_rect(10.0, 30.0, 30.0, 20.0, 0.0, 0x00000080, 0, 0.0, false);
            b.shape_rect(40.0, 8.0, 20.0, 20.0, 10.0, 0, 0xff0000ff, 3.0, false);
        }),
        ("per-corner radii", |b| {
            b.shape_rect_corners(2.0, 2.0, 60.0, 40.0, [12.0, 0.0, 12.0, 4.0], 0xee5522ff, 0x112233ff, 2.0);
            b.shape_rect_corners(8.0, 44.0, 48.0, 16.0, [0.0, 8.0, 0.0, 8.0], 0x22dd88c0, 0, 0.0);
        }),
        ("gradients", |b| {
            b.linear_gradient(0.0, 0.0, 64.0, 32.0, 8.0, 0xff0000ff, 0x0000ffff, 35.0);
            b.radial_gradient(0.0, 32.0, 64.0, 32.0, 6.0, 0xffffffff, 0x000000ff);
        }),
        ("shadow and glow", |b| {
            b.shadow(12.0, 12.0, 40.0, 40.0, 0x000000b0, [8.0, 8.0, 8.0, 8.0], [2.0, 4.0], 6.0);
            b.shape_rect(12.0, 12.0, 40.0, 40.0, 8.0, 0xffffffff, 0, 0.0, false);
            b.glow(4.0, 4.0, 56.0, 56.0, 0x88aaffff, 0.75);
        }),
        ("scissor", |b| {
            b.scissor(8, 8, 24, 24);
            b.shape_rect(0.0, 0.0, 64.0, 64.0, 0.0, 0x20c040ff, 0, 0.0, false);
            b.scissor(40, 0, 24, 64);
            b.shape_rect(0.0, 0.0, 64.0, 64.0, 4.0, 0xc02040ff, 0xffffffff, 1.0, false);
            b.scissor(0, 0, 0, 0);
            b.shape_rect(30.0, 30.0, 4.0, 4.0, 0.0, 0x000000ff, 0, 0.0, false);
        }),
        ("emulated clip", |b| {
            b.shape_rect(6.0, 6.0, 52.0, 52.0, 10.0, 0x4080c0a0, 0xffffffff, 2.0, true);
            b.shape_rect(20.0, 20.0, 24.0, 24.0, 4.0, 0xc08040ff, 0, 0.0, false);
        }),
    ]
}
