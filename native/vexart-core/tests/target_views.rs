//! Views of a target: a handle that draws land in a rectangle of its parent's texture. What a view
//! has to keep: a surface drawn in one comes out as the same bytes wherever the rectangle is, in an
//! atlas of any size and beside any neighbours (the content is made of ties: a stroke exactly 2.5
//! wide, texel edges); nothing drawn in one lands outside it; views of one parent share one render
//! pass; and what a view cannot be given is refused, not drawn wrong.
//!
//! A view is drawn with the exact variant of the paint shaders (a fragment's place in its quad from
//! its whole pixel) and a standalone target with the interpolated one (what the shaders always
//! did), so the same draws are not byte for byte the same in a view and in a target of its own: they
//! differ by rounding (`a_surface_in_a_view_is_close_to_the_same_surface_in_a_target_of_its_own`).

mod common;

use common::*;
use vexart_core::{
    BackdropFilter, Color, CommandBuffer, Context, CornerRadii, Error, Glow, Gradient, ImageId, ImageQuad, LoadMode, Radii, Rect, Shadow, ShapeRect, Size,
    SurfaceFilter, TargetId, TextRun,
};

/// A transparent atlas of `w` x `h` with its layer open.
fn atlas(context: &mut Context, w: u32, h: u32) -> TargetId {
    let target = context.create_target(w, h).expect("atlas");
    context.begin_layer(target, LoadMode::Clear(Color::TRANSPARENT)).expect("begin");
    target
}

/// Where and how the pieces of one surface's content are placed, as fractions of its size.
/// `overflow` pushes shapes, shadow, glow, text and picture past the surface's own box.
#[derive(Clone, Copy)]
struct Content {
    w: u32,
    h: u32,
    seed: u32,
    overflow: bool,
}

impl Content {
    fn px(&self, left: f64, top: f64, width: f64, height: f64) -> Rect {
        Rect::from_pixels(left, top, width, height, self.w as f64, self.h as f64)
    }

    /// Shapes, a gradient, a shadow and a glow, at fractional positions.
    fn shapes(&self) -> CommandBuffer {
        let (w, h) = (self.w as f64, self.h as f64);
        let jitter = |k: u32| ((self.seed.wrapping_mul(2_654_435_761) >> (k * 3)) & 7) as f64 / 8.0;
        let grow = if self.overflow { 0.5 } else { 0.0 };
        let mut commands = CommandBuffer::new();
        let bleed = |v: f64, by: f64| v - by * grow;
        commands.push_gradient(&Gradient::Linear {
            rect: self.px(bleed(1.3 + jitter(0), w * 0.3), bleed(2.7 + jitter(1), h * 0.3), w * (0.8 + grow), h * (0.6 + grow)),
            size: Size { w: (w * (0.8 + grow)) as f32, h: (h * (0.6 + grow)) as f32 },
            radius: 6.5,
            from: Color::rgba(240, 90, 30, 255),
            to: Color::rgba(40, 60, 220, 255),
            direction: [0.6, 0.8],
        });
        let (sw, sh) = (w * 0.5 + 9.3 * grow * 3.0, h * 0.4 + 7.1 * grow * 3.0);
        commands
            .push_shape_rect(&ShapeRect {
                rect: self.px(bleed(w * 0.25 + jitter(2), w * 0.4), bleed(h * 0.35 + jitter(3), h * 0.4), sw, sh),
                size: Size { w: sw as f32, h: sh as f32 },
                radii: Radii::PerCorner(CornerRadii { tl: 3.5, tr: 9.25, br: 1.0, bl: 12.5 }),
                fill: Color::rgba(20, 200, 120, 220),
                stroke: Color::rgba(255, 255, 255, 255),
                stroke_width: 2.5,
                emulated_clip: false,
            })
            .expect("shape");
        // A shadow whose quad is padded the way the frontend pads one: it reaches past the box (and
        // with `overflow` past the cell too).
        let blur = 9.0f32;
        let pad = (blur * 1.5).ceil() as f64 + 1.0;
        let (bx, by, bw, bh) = (w * 0.3 + jitter(4), h * 0.3 + jitter(5), w * 0.4, h * 0.3);
        let (ox, oy) = (4.5f64, 6.25f64);
        let (qx, qy) = (bx + ox.min(0.0) - pad - 30.0 * grow, by + oy.min(0.0) - pad - 30.0 * grow);
        let (qw, qh) = (bw + ox.abs() + 2.0 * pad, bh + oy.abs() + 2.0 * pad);
        commands.push_shadow(&Shadow {
            rect: self.px(qx, qy, qw, qh),
            color: Color::rgba(0, 0, 0, 200),
            radii: CornerRadii::uniform(5.0),
            size: Size { w: bw as f32, h: bh as f32 },
            offset: [ox as f32, oy as f32],
            blur,
        });
        commands.push_glow(&Glow { rect: self.px(w * 0.1 - 24.0 * grow, h * 0.1 - 24.0 * grow, w * 0.3 + 48.0 * grow, h * 0.3 + 48.0 * grow), color: Color::rgba(250, 220, 40, 255), intensity: 0.8 });
        commands
    }

    /// One line of text, which with `overflow` starts before the left edge and runs past the right.
    fn text(&self) -> String {
        if self.overflow { "A line of text that is much longer than the box it is drawn in".to_string() } else { format!("cell {}", self.seed) }
    }

    fn text_x(&self) -> f32 {
        if self.overflow { -9.5 } else { 3.25 }
    }

    /// A picture: `grow` takes it past every edge.
    fn picture(&self) -> ImageQuad {
        let (w, h) = (self.w as f32, self.h as f32);
        let g = if self.overflow { 0.5 } else { 0.0 };
        let ndc = |x: f32, y: f32| [x / w * 2.0 - 1.0, 1.0 - y / h * 2.0];
        let (x0, y0, x1, y1) = (w * (0.2 - g), h * (0.55 - g), w * (0.7 + g), h * (0.95 + g));
        ImageQuad { corners: [ndc(x0, y0), ndc(x1, y0), ndc(x0, y1), ndc(x1, y1)], opacity: 0.85, fit: [0.0; 2], radius: 4.0 }
    }

    /// Draw the surface onto `target` (a target of its own, or a view): shapes, text, picture.
    fn draw(&self, context: &mut Context, target: TargetId, image: ImageId) {
        context.submit(target, &self.shapes()).expect("shapes");
        let text = self.text();
        let run = TextRun { x: self.text_x(), y: self.h as f32 * 0.5 - 7.3, font_size: 14.0, line_height: 18.0, max_width: 0.0, color: Color::rgba(255, 255, 255, 255), weight: 400, italic: false, families: "", text: &text };
        context.render_text_batch(target, &[run]).expect("text");
        context.render_image_transform_layer(target, image, &self.picture(), Color::TRANSPARENT).expect("picture");
    }
}

/// A two-colour checkerboard of big texels: hard edges, so a sample taken a hair off lands on the
/// other colour (a tie the engine has to break the same way wherever the surface is).
fn picture(context: &mut Context) -> ImageId {
    let (w, h) = (6u32, 6u32);
    let rgba: Vec<u8> = (0..w * h).flat_map(|i| if (i % w + i / w) % 2 == 0 { [230, 40, 60, 255] } else { [30, 200, 120, 255] }).collect();
    context.upload_image(&rgba, w, h).expect("picture")
}

/// The surface drawn in a target of its own, as the bytes it has there (the interpolated variant).
fn standalone(context: &mut Context, content: Content, image: ImageId) -> Vec<u8> {
    let target = context.create_target(content.w, content.h).expect("surface");
    context.begin_layer(target, LoadMode::Clear(Color::TRANSPARENT)).expect("begin");
    content.draw(context, target, image);
    context.end_layer(target).expect("end");
    let pixels = readback(context, target, content.w, content.h);
    context.destroy_target(target).expect("destroy");
    pixels
}

/// The surface drawn in a view that is the whole of an atlas of its own: the bytes a view gives it,
/// which it must have in any view anywhere.
fn in_view(context: &mut Context, content: Content, image: ImageId) -> Vec<u8> {
    let atlas = atlas(context, content.w, content.h);
    let view = context.create_target_view(atlas, 0, 0, content.w, content.h).expect("view");
    content.draw(context, view, image);
    context.end_layer(atlas).expect("end");
    let pixels = readback(context, atlas, content.w, content.h);
    context.destroy_target(view).expect("destroy view");
    context.destroy_target(atlas).expect("destroy atlas");
    pixels
}

/// The `w` x `h` rectangle at (`x`, `y`) of a `stride`-wide RGBA image.
fn crop(pixels: &[u8], stride: u32, x: u32, y: u32, w: u32, h: u32) -> Vec<u8> {
    (y..y + h).flat_map(|row| pixels[((row * stride + x) * 4) as usize..((row * stride + x + w) * 4) as usize].to_vec()).collect()
}

fn max_difference(a: &[u8], b: &[u8]) -> u8 {
    a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0)
}

struct Rng(u64);

impl Rng {
    fn next(&mut self, n: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 33) as u32 % n
    }
}

/// The rectangles of an `aw` x `ah` atlas around the one at (`x`, `y`) of `w` x `h`: the strips to
/// its left, right, above and below that are not empty, touching it.
fn around(aw: u32, ah: u32, [x, y, w, h]: [u32; 4]) -> Vec<[u32; 4]> {
    [[0, y, x, h], [x + w, y, aw - x - w, h], [0, 0, aw, y], [0, y + h, aw, ah - y - h]].into_iter().filter(|r| r[2] > 0 && r[3] > 0).collect()
}

/// A surface drawn in a view has the same bytes wherever the view is: at any origin (not on any nice
/// boundary), in an atlas of any size, beside neighbours that overflow into it, drawn before or
/// after it. The reference is the surface in a view at the origin of an atlas that is just its size.
#[test]
fn a_surface_drawn_in_a_view_has_the_same_bytes_at_any_origin_in_any_atlas_beside_any_neighbours() {
    let Some(mut context) = gpu() else { return };
    let image = picture(&mut context);
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for round in 0..400 {
        let content = Content { w: 20 + rng.next(120), h: 16 + rng.next(110), seed: round, overflow: round % 3 == 0 };
        let reference = in_view(&mut context, content, image);
        // Anywhere in an atlas, touching its edges, with neighbours on every side.
        let (aw, ah) = (content.w + rng.next(300), content.h + rng.next(300));
        let (x, y) = (rng.next(aw - content.w + 1), rng.next(ah - content.h + 1));
        let atlas = atlas(&mut context, aw, ah);
        let view = context.create_target_view(atlas, x, y, content.w, content.h).expect("view");
        let neighbours: Vec<(Content, TargetId)> = around(aw, ah, [x, y, content.w, content.h])
            .into_iter()
            .enumerate()
            .map(|(k, r)| (Content { w: r[2], h: r[3], seed: 1000 + round + k as u32, overflow: true }, context.create_target_view(atlas, r[0], r[1], r[2], r[3]).expect("neighbour")))
            .collect();
        let subject_first = round % 2 == 0;
        if subject_first {
            content.draw(&mut context, view, image);
        }
        for (c, v) in &neighbours {
            c.draw(&mut context, *v, image);
        }
        if !subject_first {
            content.draw(&mut context, view, image);
        }
        context.end_layer(atlas).expect("end");
        let pixels = readback(&mut context, atlas, aw, ah);
        let got = crop(&pixels, aw, x, y, content.w, content.h);
        assert_eq!(got, reference, "round {round}: {}x{} at ({x}, {y}) of {aw}x{ah}, overflow {}: differs by {}", content.w, content.h, content.overflow, max_difference(&got, &reference));
        for (_, v) in neighbours {
            context.destroy_target(v).expect("destroy neighbour");
        }
        context.destroy_target(view).expect("destroy view");
        context.destroy_target(atlas).expect("destroy atlas");
    }
}

/// Premultiplied RGBA of straight-alpha RGBA bytes: rounding of an almost transparent pixel is
/// not amplified by the division that undoes it.
fn premultiplied(pixels: &[u8]) -> Vec<u8> {
    pixels
        .chunks_exact(4)
        .flat_map(|c| {
            let a = c[3] as u32;
            [((c[0] as u32 * a + 127) / 255) as u8, ((c[1] as u32 * a + 127) / 255) as u8, ((c[2] as u32 * a + 127) / 255) as u8, c[3]]
        })
        .collect()
}

/// The exact and the interpolated variant draw the same picture: a surface in a view is the surface
/// in a target of its own except where the content is a tie that rounding breaks the other way (a
/// stroke exactly 2.5 wide, the hard edge of a texel: measured, up to 0.7 % of the bytes of a
/// surface of shapes, 4.7 % of one with a picture). Text, which has no ties, is within 2 levels.
#[test]
fn a_surface_in_a_view_is_close_to_the_same_surface_in_a_target_of_its_own() {
    let Some(mut context) = gpu() else { return };
    let image = picture(&mut context);
    let mut rng = Rng(0x1234_5678_9ABC_DEF1);
    let mut worst = 0f64;
    for round in 0..200 {
        let content = Content { w: 20 + rng.next(120), h: 16 + rng.next(110), seed: round, overflow: round % 3 == 0 };
        let own = premultiplied(&standalone(&mut context, content, image));
        let view = premultiplied(&in_view(&mut context, content, image));
        let far = own.iter().zip(&view).filter(|(a, b)| a.abs_diff(**b) > 2).count() as f64 / own.len() as f64;
        worst = worst.max(far);
        assert!(far <= 0.08, "round {round}: {}x{}, overflow {}: {:.1} % of the bytes differ by more than 2 levels", content.w, content.h, content.overflow, far * 100.0);
    }
    eprintln!("view against own target: worst fraction of bytes off by more than 2 levels: {worst:.4}");
}

/// A target of its own is drawn with the interpolated build of the shaders and a view with the exact
/// one. A shape whose size lanes are not its quad's size shows which: the interpolated build scales
/// the quad to the size (the shape fills the quad), the exact one puts a box of that size at the
/// quad's corner.
#[test]
fn a_target_of_its_own_and_a_view_are_drawn_with_different_builds() {
    let Some(mut context) = gpu() else { return };
    let mut commands = CommandBuffer::new();
    commands
        .push_shape_rect(&ShapeRect {
            rect: Rect::from_pixels(0.0, 0.0, 20.0, 20.0, 20.0, 20.0),
            size: Size { w: 10.0, h: 10.0 },
            radii: Radii::Uniform(0.0),
            fill: Color::rgba(255, 0, 0, 255),
            stroke: Color::TRANSPARENT,
            stroke_width: 0.0,
            emulated_clip: false,
        })
        .expect("shape");
    let alpha = |pixels: &[u8], x: usize, y: usize| pixels[(y * 20 + x) * 4 + 3];

    let own = context.create_target(20, 20).expect("target");
    context.begin_layer(own, LoadMode::Clear(Color::TRANSPARENT)).expect("begin");
    context.submit(own, &commands).expect("submit");
    context.end_layer(own).expect("end");
    let own_pixels = readback(&mut context, own, 20, 20);
    assert_eq!((alpha(&own_pixels, 5, 5), alpha(&own_pixels, 15, 15)), (255, 255), "interpolated: the quad is the shape");

    let atlas = atlas(&mut context, 30, 30);
    let view = context.create_target_view(atlas, 7, 4, 20, 20).expect("view");
    context.submit(view, &commands).expect("submit");
    context.end_layer(atlas).expect("end");
    let pixels = readback(&mut context, atlas, 30, 30);
    let view_pixels = crop(&pixels, 30, 7, 4, 20, 20);
    assert_eq!((alpha(&view_pixels, 5, 5), alpha(&view_pixels, 15, 15)), (255, 0), "exact: a box of the size lanes at the corner");
}

#[test]
fn nothing_drawn_in_a_view_lands_in_a_neighbouring_cell() {
    let Some(mut context) = gpu() else { return };
    let image = picture(&mut context);
    // A 3 x 3 block of cells that touch. The middle one overflows in every way; the others do not,
    // and the middle one is drawn first, in the middle and last in turn, so that no order hides a spill.
    let (cw, ch) = (48u32, 40u32);
    let cells: Vec<Content> = (0..9).map(|i| Content { w: cw, h: ch, seed: 10 + i, overflow: i == 4 }).collect();
    let references: Vec<Vec<u8>> = cells.iter().map(|c| in_view(&mut context, *c, image)).collect();
    for order in [[4usize, 0, 1, 2, 3, 5, 6, 7, 8], [0, 1, 2, 3, 4, 5, 6, 7, 8], [0, 1, 2, 3, 5, 6, 7, 8, 4], [8, 7, 6, 5, 4, 3, 2, 1, 0]] {
        let atlas = atlas(&mut context, cw * 3, ch * 3);
        let views: Vec<TargetId> = (0..9u32).map(|i| context.create_target_view(atlas, (i % 3) * cw, (i / 3) * ch, cw, ch).expect("view")).collect();
        for &i in &order {
            cells[i].draw(&mut context, views[i], image);
        }
        context.end_layer(atlas).expect("end");
        let pixels = readback(&mut context, atlas, cw * 3, ch * 3);
        for (i, reference) in references.iter().enumerate() {
            let got = crop(&pixels, cw * 3, (i as u32 % 3) * cw, (i as u32 / 3) * ch, cw, ch);
            assert_eq!(&got, reference, "order {order:?}: cell {i} differs from the cell drawn alone by {}", max_difference(&got, reference));
        }
        for v in views {
            context.destroy_target(v).expect("destroy view");
        }
        context.destroy_target(atlas).expect("destroy atlas");
    }
}

#[test]
fn a_views_scissor_is_in_its_own_coordinates_and_stays_in_its_cell() {
    let Some(mut context) = gpu() else { return };
    let image = picture(&mut context);
    let content = Content { w: 40, h: 30, seed: 3, overflow: true };
    // Clipped to a window of the surface, in a view of an atlas of its own ...
    let own = atlas(&mut context, 40, 30);
    let target = context.create_target_view(own, 0, 0, 40, 30).expect("surface");
    context.set_scissor(target, 5, 4, 20, 15).expect("scissor");
    content.draw(&mut context, target, image);
    context.end_layer(own).expect("end");
    let reference = readback(&mut context, own, 40, 30);
    // ... and in a view of a bigger atlas, beside a neighbour that is drawn without one.
    let atlas = atlas(&mut context, 100, 60);
    let view = context.create_target_view(atlas, 33, 17, 40, 30).expect("view");
    let neighbour = context.create_target_view(atlas, 73, 17, 27, 30).expect("neighbour");
    context.set_scissor(view, 5, 4, 20, 15).expect("scissor");
    content.draw(&mut context, view, image);
    context.reset_scissor(view).expect("reset");
    Content { w: 27, h: 30, seed: 4, overflow: false }.draw(&mut context, neighbour, image);
    context.end_layer(atlas).expect("end");
    let pixels = readback(&mut context, atlas, 100, 60);
    assert_eq!(crop(&pixels, 100, 33, 17, 40, 30), reference);
    assert_eq!(crop(&pixels, 100, 73, 17, 27, 30), in_view(&mut context, Content { w: 27, h: 30, seed: 4, overflow: false }, image));
    // Nothing beyond the two cells.
    assert!(crop(&pixels, 100, 0, 0, 100, 17).iter().all(|&b| b == 0));
    assert!(crop(&pixels, 100, 0, 17, 33, 43).iter().all(|&b| b == 0));
}

/// A surface in a view is filtered to the same bytes wherever its cell is, in an atlas of any size
/// and beside any neighbours (cells of other sizes and filters, before and after it).
#[test]
fn a_filtered_view_filters_to_the_same_bytes_wherever_the_cell_is() {
    let Some(mut context) = gpu() else { return };
    let image = picture(&mut context);
    let (w, h) = (240u32, 160u32);
    let subject = Content { w: 43, h: 37, seed: 7, overflow: false };
    let place = |context: &mut Context, set, index: usize| -> Vec<u8> {
        let parent = context.create_target(w, h).expect("parent");
        context.begin_layer(parent, LoadMode::Clear(Color::rgba(32, 48, 64, 255))).expect("begin");
        let (sx, sy, sw, sh) = (20.37f32, 20.61f32, 43.0f32, 37.0f32);
        let ndc = |x: f32, y: f32| [x / w as f32 * 2.0 - 1.0, 1.0 - y / h as f32 * 2.0];
        let quad = ImageQuad { corners: [ndc(sx, sy), ndc(sx + sw, sy), ndc(sx, sy + sh), ndc(sx + sw, sy + sh)], opacity: 1.0, fit: [0.0; 2], radius: 0.0 };
        context.draw_filtered_surface(parent, set, index, &quad).expect("draw");
        context.end_layer(parent).expect("end");
        let pixels = readback(context, parent, w, h);
        context.destroy_target(parent).expect("destroy");
        pixels
    };
    let mut rng = Rng(0x2545_F491_4F6C_DD1D);
    for filter in [
        BackdropFilter { blur: 2.2, ..BackdropFilter::IDENTITY },
        BackdropFilter { blur: 7.9, brightness: 120.0, ..BackdropFilter::IDENTITY },
        BackdropFilter { blur: 16.0, ..BackdropFilter::IDENTITY },
        BackdropFilter { blur: 27.3, saturate: 140.0, ..BackdropFilter::IDENTITY },
        BackdropFilter { grayscale: 100.0, sepia: 30.0, ..BackdropFilter::IDENTITY },
    ] {
        // Reference: the surface in a view that is the whole of an atlas of its own.
        let own = atlas(&mut context, subject.w, subject.h);
        let target = context.create_target_view(own, 0, 0, subject.w, subject.h).expect("surface");
        subject.draw(&mut context, target, image);
        context.end_layer(own).expect("end");
        let set = context.filter_surfaces(&[SurfaceFilter { target, filter }]).expect("filter");
        let reference = place(&mut context, set, 0);
        context.release_backdrops(set).expect("release");
        context.destroy_target(target).expect("destroy view");
        context.destroy_target(own).expect("destroy atlas");
        assert!(max_difference(&reference, &vec![0; reference.len()]) > 0);

        for round in 0..25 {
            // Cells of other sizes and filters around the subject, in a row layout whose width
            // varies: the subject lands anywhere, in an atlas of any size.
            let mut cells = vec![(subject, filter)];
            for k in 0..1 + rng.next(7) {
                let content = Content { w: 1 + rng.next(120), h: 1 + rng.next(150), seed: 100 + k, overflow: rng.next(2) == 0 };
                let other = BackdropFilter { blur: [1.7, 3.3, 9.6, 16.4, 24.8, 32.0, 6.1][rng.next(7) as usize], ..BackdropFilter::IDENTITY };
                let at = if rng.next(2) == 0 { cells.len() } else { 0 };
                cells.insert(at, (content, other));
            }
            let subject_at = cells.iter().position(|(c, _)| c.seed == 7).expect("subject");
            let widest = cells.iter().map(|(c, _)| c.w).max().unwrap_or(1);
            let row = widest + rng.next(300);
            let (mut x, mut y, mut shelf, mut used) = (0u32, 0u32, 0u32, 0u32);
            let mut rects = Vec::new();
            for (c, _) in &cells {
                if x > 0 && x + c.w > row {
                    y += shelf;
                    (x, shelf) = (0, 0);
                }
                rects.push([x, y, c.w, c.h]);
                x += c.w;
                shelf = shelf.max(c.h);
                used = used.max(x);
            }
            let atlas = atlas(&mut context, used, y + shelf);
            let views: Vec<TargetId> = rects.iter().map(|r| context.create_target_view(atlas, r[0], r[1], r[2], r[3]).expect("view")).collect();
            for ((c, _), &v) in cells.iter().zip(&views) {
                c.draw(&mut context, v, image);
            }
            context.end_layer(atlas).expect("end");
            let jobs: Vec<SurfaceFilter> = cells.iter().zip(&views).map(|((_, f), &target)| SurfaceFilter { target, filter: *f }).collect();
            let set = context.filter_surfaces(&jobs).expect("filter views");
            let got = place(&mut context, set, subject_at);
            context.release_backdrops(set).expect("release");
            for v in views {
                context.destroy_target(v).expect("destroy view");
            }
            context.destroy_target(atlas).expect("destroy atlas");
            assert_eq!(got, reference, "filter {filter:?}, round {round}, subject {subject_at} of {}: differs by {}", cells.len(), max_difference(&got, &reference));
        }
    }
}

#[test]
fn the_views_of_one_parent_share_one_render_pass() {
    let Some(mut context) = gpu() else { return };
    let image = picture(&mut context);
    let before = context.gpu_stats();
    let atlas = atlas(&mut context, 400, 100);
    let views: Vec<TargetId> = (0..8u32).map(|i| context.create_target_view(atlas, i * 50, 0, 50, 100).expect("view")).collect();
    for (i, &v) in views.iter().enumerate() {
        Content { w: 50, h: 100, seed: i as u32, overflow: false }.draw(&mut context, v, image);
    }
    context.end_layer(atlas).expect("end");
    let spent = context.gpu_stats().since(before);
    assert_eq!((spent.render_passes, spent.submits), (1, 0), "{spent:?}");
}

#[test]
fn what_a_view_cannot_do_is_refused() {
    let Some(mut context) = gpu() else { return };
    let image = picture(&mut context);
    let atlas = atlas(&mut context, 100, 80);
    let view = context.create_target_view(atlas, 10, 10, 40, 30).expect("view");
    let other = context.create_target(40, 30).expect("other");

    // Where a view can be.
    assert!(context.create_target_view(view, 0, 0, 10, 10).is_err(), "a view of a view");
    assert!(context.create_target_view(atlas, 0, 0, 0, 10).is_err(), "an empty view");
    assert!(context.create_target_view(atlas, 90, 0, 11, 10).is_err(), "a view past the right edge");
    assert!(context.create_target_view(atlas, 0, 79, 10, 2).is_err(), "a view past the bottom edge");
    assert!(context.create_target_view(atlas, u32::MAX, 0, 2, 2).is_err(), "an overflowing view");
    assert!(context.create_target_view(TargetId::from_raw(987_654), 0, 0, 1, 1).is_err(), "no such parent");
    assert!(context.create_target_view(TargetId::DEFAULT, 0, 0, 1, 1).is_err(), "the default target is not a parent");

    // A view has no layer.
    assert!(context.begin_layer(view, LoadMode::Load).is_err());
    assert!(context.end_layer(view).is_err());
    // Nothing is read from, or composited to or from, a view.
    let mut pixels = vec![0u8; 40 * 30 * 4];
    assert!(context.readback_rgba(view, &mut pixels).is_err(), "readback");
    assert!(context.copy_region_to_image(view, 0, 0, 10, 10).is_err(), "copy");
    assert!(context.update_uniform(view, other, &ImageQuad { corners: [[-1.0, 1.0], [1.0, 1.0], [-1.0, -1.0], [1.0, -1.0]], opacity: 1.0, fit: [0.0; 2], radius: 0.0 }, Color::TRANSPARENT).is_err(), "a view as a composite's destination");
    assert!(context.update_uniform(atlas, view, &ImageQuad { corners: [[-1.0, 1.0], [1.0, 1.0], [-1.0, -1.0], [1.0, -1.0]], opacity: 1.0, fit: [0.0; 2], radius: 0.0 }, Color::TRANSPARENT).is_err(), "a view as a composite's source");
    assert!(context.capture_backdrops(view, &[]).is_err(), "a backdrop capture of a view");
    assert!(context.emit_frame(view, 1).is_err(), "presenting a view");
    // A filtered surface is not drawn into a view.
    let kid = context.create_target(20, 20).expect("kid");
    context.begin_layer(kid, LoadMode::Clear(Color::TRANSPARENT)).expect("begin");
    context.end_layer(kid).expect("end");
    let set = context.filter_surfaces(&[SurfaceFilter { target: kid, filter: BackdropFilter { blur: 3.0, ..BackdropFilter::IDENTITY } }]).expect("filter");
    let quad = ImageQuad { corners: [[-1.0, 1.0], [1.0, 1.0], [-1.0, -1.0], [1.0, -1.0]], opacity: 1.0, fit: [0.0; 2], radius: 0.0 };
    assert!(context.draw_filtered_surface(view, set, 0, &quad).is_err(), "a filtered surface in a view");
    context.release_backdrops(set).expect("release");

    // A view is a surface to filter only once its parent's layer has ended, and is not drawn
    // into while the parent is not open.
    let filter = BackdropFilter { blur: 3.0, ..BackdropFilter::IDENTITY };
    assert!(context.filter_surfaces(&[SurfaceFilter { target: view, filter }]).is_err(), "the parent's layer is open");
    Content { w: 40, h: 30, seed: 1, overflow: false }.draw(&mut context, view, image);
    context.end_layer(atlas).expect("end");
    assert!(context.submit(view, &Content { w: 40, h: 30, seed: 1, overflow: false }.shapes()).is_err(), "a view is drawn while its parent is open");
    let run = TextRun { x: 0.0, y: 0.0, font_size: 12.0, line_height: 14.0, max_width: 0.0, color: Color::rgba(255, 255, 255, 255), weight: 400, italic: false, families: "", text: "x" };
    assert!(context.render_text_batch(view, &[run]).is_err());
    assert!(context.render_image_transform_layer(view, image, &quad, Color::TRANSPARENT).is_err());
    let set = context.filter_surfaces(&[SurfaceFilter { target: view, filter }]).expect("a view of a finished parent");
    context.release_backdrops(set).expect("release");
    // A parent drawn again after its layer reopens.
    context.begin_layer(atlas, LoadMode::Load).expect("reopen");
    Content { w: 40, h: 30, seed: 1, overflow: false }.draw(&mut context, view, image);
    context.end_layer(atlas).expect("end");

    // Release is symmetric: a view goes alone, and goes with its parent.
    context.destroy_target(view).expect("destroy the view");
    assert!(matches!(context.destroy_target(view), Err(Error::InvalidHandle)), "twice");
    let again = context.create_target_view(atlas, 0, 0, 10, 10).expect("another view");
    context.destroy_target(atlas).expect("destroy the parent");
    assert!(matches!(context.destroy_target(again), Err(Error::InvalidHandle)), "the parent took its views with it");
    assert!(context.filter_surfaces(&[SurfaceFilter { target: again, filter }]).is_err());
    context.destroy_target(other).expect("destroy");
    context.destroy_target(kid).expect("destroy");
}

/// A draw into the parent between draws into a view of it, all in one pass: the view draws after it
/// come out as in a pass of views alone (the exact variant needs its frame again after the parent's
/// interpolated pipeline changed the layout). Metal keeps immediates across layout changes, so this
/// cannot fail there; the state it guards is checked by `test_frame_immediates_are_invalidated_by_a_draw_outside_a_view`.
#[test]
fn a_view_drawn_after_its_parent_in_one_pass_is_drawn_like_one_drawn_alone() {
    let Some(mut context) = gpu() else { return };
    let image = picture(&mut context);
    let content = Content { w: 40, h: 40, seed: 3, overflow: false };

    let alone = in_view(&mut context, content, image);

    let before = context.gpu_stats();
    let atlas = atlas(&mut context, 100, 40);
    let first = context.create_target_view(atlas, 0, 0, 40, 40).expect("view");
    let second = context.create_target_view(atlas, 50, 0, 40, 40).expect("view");
    let mut parent = CommandBuffer::new();
    parent
        .push_shape_rect(&ShapeRect {
            rect: Rect::from_pixels(92.0, 4.0, 6.0, 6.0, 100.0, 40.0),
            size: Size { w: 6.0, h: 6.0 },
            radii: Radii::Uniform(0.0),
            fill: Color::rgba(0, 0, 255, 255),
            stroke: Color::TRANSPARENT,
            stroke_width: 0.0,
            emulated_clip: false,
        })
        .expect("shape");
    content.draw(&mut context, first, image);
    context.submit(atlas, &parent).expect("parent draw");
    content.draw(&mut context, second, image);
    context.end_layer(atlas).expect("end");
    let spent = context.gpu_stats().since(before);
    assert_eq!(spent.render_passes, 1, "one pass for parent and views: {spent:?}");
    let pixels = readback(&mut context, atlas, 100, 40);
    assert_eq!(crop(&pixels, 100, 0, 0, 40, 40), alone, "the view before the parent draw");
    assert_eq!(crop(&pixels, 100, 50, 0, 40, 40), alone, "the view after the parent draw");
    assert_eq!(crop(&pixels, 100, 92, 4, 6, 6), vec![0, 0, 255, 255].repeat(36), "the parent draw landed");
    context.destroy_target(first).expect("destroy view");
    context.destroy_target(second).expect("destroy view");
    context.destroy_target(atlas).expect("destroy atlas");
}
