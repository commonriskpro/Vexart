//! Backdrop sets: boxes captured together share one snapshot and a few passes, and each box
//! filters exactly as it would alone.

mod common;

use common::*;
use vexart_core::{
    BackdropBox, BackdropFilter, BackdropStats, Color, CommandBuffer, Context, CornerRadii, LoadMode, PixelRect, Radii, Rect, ShapeRect, Size,
    TargetId,
};

const W: u32 = 192;
const H: u32 = 128;

/// A deterministic high-frequency pattern: 6 x 4 pixel cells of pseudo-random colour.
fn pattern() -> CommandBuffer {
    let mut commands = CommandBuffer::new();
    let (cw, ch) = (6u32, 4u32);
    for cy in 0..H / ch {
        for cx in 0..W / cw {
            let h = (cx * 7919 + cy * 104_729 + cx * cy * 31).wrapping_mul(2_654_435_761);
            let fill = Color::from_rgba_u32(((h >> 8) & 0xffffff) << 8 | 0xff);
            commands
                .push_shape_rect(&ShapeRect {
                    rect: Rect::from_pixels((cx * cw) as f64, (cy * ch) as f64, cw as f64, ch as f64, W as f64, H as f64),
                    size: Size { w: cw as f32, h: ch as f32 },
                    radii: Radii::Uniform(0.0),
                    fill,
                    stroke: Color::TRANSPARENT,
                    stroke_width: 0.0,
                    emulated_clip: false,
                })
                .expect("shape");
        }
    }
    commands
}

/// A solid rectangle.
fn solid(x: u32, y: u32, w: u32, h: u32, rgba: u32) -> CommandBuffer {
    let mut commands = CommandBuffer::new();
    commands
        .push_shape_rect(&ShapeRect {
            rect: Rect::from_pixels(x as f64, y as f64, w as f64, h as f64, W as f64, H as f64),
            size: Size { w: w as f32, h: h as f32 },
            radii: Radii::Uniform(0.0),
            fill: Color::from_rgba_u32(rgba),
            stroke: Color::TRANSPARENT,
            stroke_width: 0.0,
            emulated_clip: false,
        })
        .expect("shape");
    commands
}

/// A target with the pattern drawn and its layer still open.
fn scene(context: &mut Context) -> TargetId {
    let target = context.create_target(W, H).expect("target");
    context.begin_layer(target, LoadMode::Clear(Color::from_rgba_u32(0x000000ff))).expect("begin");
    context.submit(target, &pattern()).expect("pattern");
    target
}

fn finish(context: &mut Context, target: TargetId) -> Vec<u8> {
    context.end_layer(target).expect("end");
    let pixels = readback(context, target, W, H);
    context.destroy_target(target).expect("destroy");
    pixels
}

fn blur(radius: f32) -> BackdropFilter {
    BackdropFilter { blur: radius, ..BackdropFilter::IDENTITY }
}

fn bx(x: u32, y: u32, w: u32, h: u32, radii: CornerRadii, filter: BackdropFilter) -> BackdropBox {
    BackdropBox { rect: PixelRect::new(x, y, w, h), radii, filter }
}

/// Boxes that do not overlap, covering every kind of work: a full-resolution blur, a reduced one,
/// a colour filter alone, a blur followed by a colour filter, and one that applies nothing.
fn boxes() -> Vec<BackdropBox> {
    vec![
        bx(8, 8, 64, 48, CornerRadii::uniform(12.0), blur(6.0)),
        bx(100, 8, 80, 48, CornerRadii::default(), blur(16.0)),
        bx(8, 70, 64, 50, CornerRadii { tl: 4.0, tr: 16.0, br: 4.0, bl: 16.0 }, BackdropFilter { brightness: 140.0, ..BackdropFilter::IDENTITY }),
        bx(100, 70, 80, 50, CornerRadii::uniform(10.0), BackdropFilter { blur: 10.0, saturate: 30.0, ..BackdropFilter::IDENTITY }),
        bx(80, 60, 16, 12, CornerRadii::default(), BackdropFilter::IDENTITY),
    ]
}

fn since(before: BackdropStats, context: &Context) -> BackdropStats {
    let now = context.backdrop_stats();
    BackdropStats { captures: now.captures - before.captures, snapshots: now.snapshots - before.snapshots, passes: now.passes - before.passes, draws: now.draws - before.draws }
}

fn max_difference(a: &[u8], b: &[u8]) -> u8 {
    a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0)
}

#[test]
fn boxes_captured_together_look_like_boxes_captured_alone() {
    let Some(mut context) = gpu() else { return };
    let boxes = boxes();

    let before = context.backdrop_stats();
    let target = scene(&mut context);
    let set = context.capture_backdrops(target, &boxes).expect("capture");
    for index in 0..boxes.len() {
        context.draw_backdrop(target, set, index).expect("draw");
    }
    context.release_backdrops(set).expect("release");
    let shared = finish(&mut context, target);
    let together = since(before, &context);
    // One snapshot; snapshot, first blur pass (horizontal, or the box average down to the grid),
    // the Gaussian on the grid in two passes (for the wide blurs: this set has radii 16 and 10),
    // last blur pass (vertical, or the upsample) and colour pass. The inert box draws nothing.
    assert_eq!((together.captures, together.snapshots, together.passes), (1, 1, 6), "{together:?}");
    assert_eq!(together.draws, 4);

    let before = context.backdrop_stats();
    let target = scene(&mut context);
    for (index, b) in boxes.iter().enumerate() {
        let set = context.capture_backdrops(target, std::slice::from_ref(b)).expect("capture");
        context.draw_backdrop(target, set, 0).unwrap_or_else(|e| panic!("box {index}: {e}"));
        context.release_backdrops(set).expect("release");
    }
    let alone = finish(&mut context, target);
    let apart = since(before, &context);
    assert_eq!((apart.captures, apart.snapshots), (4, 4), "the inert box captures nothing: {apart:?}");
    assert!(apart.passes > together.passes);

    // The images differ from the untouched pattern (the test would pass vacuously otherwise)...
    let untouched = {
        let target = scene(&mut context);
        finish(&mut context, target)
    };
    assert!(max_difference(&shared, &untouched) > 40, "the boxes changed the picture");
    // ... and the box filters the same pixels whatever it is batched with.
    let worst = max_difference(&shared, &alone);
    assert!(worst <= 1, "shared and separate captures differ by {worst} levels");
}

#[test]
fn the_snapshot_is_the_target_as_it_was_at_capture() {
    let Some(mut context) = gpu() else { return };
    let b = bx(20, 20, 80, 60, CornerRadii::uniform(8.0), blur(8.0));

    // Reference: capture and draw straight away.
    let target = scene(&mut context);
    let set = context.capture_backdrops(target, &[b]).expect("capture");
    context.draw_backdrop(target, set, 0).expect("draw");
    context.release_backdrops(set).expect("release");
    let reference = finish(&mut context, target);

    // Something is painted over the box between the capture and the draw: the box draws what the
    // capture saw, over it.
    let target = scene(&mut context);
    let set = context.capture_backdrops(target, &[b]).expect("capture");
    context.submit(target, &solid(10, 10, 120, 90, 0xff0000ff)).expect("red");
    context.draw_backdrop(target, set, 0).expect("draw");
    context.release_backdrops(set).expect("release");
    let late = finish(&mut context, target);

    let inside = |pixels: &[u8]| -> Vec<u8> { (30..70).flat_map(|y| (30..90).flat_map(move |x| pixels[((y * W + x) * 4) as usize..][..4].to_vec())).collect() };
    assert_eq!(inside(&late), inside(&reference), "the part of the box clear of its rounded corners shows the snapshot");
    let corner = &late[((21 * W + 21) * 4) as usize..][..4];
    assert!(corner[0] > 200 && corner[1] < 60, "outside the rounded corner the red painted since stays: {corner:?}");
}

#[test]
fn a_set_released_while_its_layer_is_open_keeps_its_textures_until_the_layer_ends() {
    let Some(mut context) = gpu() else { return };
    let b = bx(16, 16, 64, 48, CornerRadii::default(), blur(10.0));

    let target = scene(&mut context);
    let set = context.capture_backdrops(target, &[b]).expect("capture");
    context.draw_backdrop(target, set, 0).expect("draw");
    context.release_backdrops(set).expect("release");
    assert!(context.draw_backdrop(target, set, 0).is_err(), "a released set cannot be drawn");
    let reference = finish(&mut context, target);

    // The same, with work that takes textures of the box's size from the pool before the layer
    // is submitted: were the set's atlas already back in the pool, it would be overwritten.
    let target = scene(&mut context);
    let set = context.capture_backdrops(target, &[b]).expect("capture");
    context.draw_backdrop(target, set, 0).expect("draw");
    context.release_backdrops(set).expect("release");
    let copy = context.copy_region_to_image(target, 100, 60, 64, 48).expect("copy");
    let filtered = context.filter_backdrop(copy, blur(3.0)).expect("filter");
    context.remove_image(copy).unwrap();
    context.remove_image(filtered).unwrap();
    let busy = finish(&mut context, target);
    assert_eq!(busy, reference);
}

#[test]
fn a_box_without_a_region_is_an_error_and_leaves_the_layer_balanced() {
    let Some(mut context) = gpu() else { return };
    let target = scene(&mut context);
    let ok = bx(0, 0, 8, 8, CornerRadii::default(), blur(2.0));
    for bad in [PixelRect::new(0, 0, 0, 5), PixelRect::new(W, 0, 10, 10), PixelRect::new(0, H + 4, 10, 10)] {
        let result = context.capture_backdrops(target, &[ok, BackdropBox { rect: bad, ..ok }]);
        assert!(result.is_err(), "{bad:?}");
    }
    assert!(context.draw_backdrop(target, vexart_core::BackdropSetId::default(), 0).is_err());
    // Nothing was captured or ended: the layer is still the caller's.
    context.submit(target, &solid(0, 0, 4, 4, 0x00ff00ff)).expect("still drawing");
    finish(&mut context, target);

    // A region that sticks out of the target is cut to it.
    let target = scene(&mut context);
    let set = context.capture_backdrops(target, &[bx(W - 10, H - 10, 40, 40, CornerRadii::default(), blur(4.0))]).expect("cut");
    context.draw_backdrop(target, set, 0).expect("draw");
    assert!(context.draw_backdrop(target, set, 1).is_err(), "no such box");
    context.release_backdrops(set).expect("release");
    finish(&mut context, target);
}

#[test]
fn a_box_is_drawn_inside_the_targets_scissor_only() {
    let Some(mut context) = gpu() else { return };
    let b = bx(10, 10, 100, 80, CornerRadii::default(), BackdropFilter { invert: 100.0, ..BackdropFilter::IDENTITY });

    let target = scene(&mut context);
    let set = context.capture_backdrops(target, &[b]).expect("capture");
    context.set_scissor(target, 40, 30, 20, 20).expect("scissor");
    context.draw_backdrop(target, set, 0).expect("draw");
    context.reset_scissor(target).expect("reset");
    context.release_backdrops(set).expect("release");
    let scissored = finish(&mut context, target);

    let target = scene(&mut context);
    let untouched = finish(&mut context, target);
    let at = |pixels: &[u8], x: u32, y: u32| pixels[((y * W + x) * 4) as usize..][..3].to_vec();
    assert_ne!(at(&scissored, 50, 40), at(&untouched, 50, 40), "inside the scissor the box landed");
    assert_eq!(at(&scissored, 30, 40), at(&untouched, 30, 40), "outside it nothing did");
    assert_eq!(at(&scissored, 70, 60), at(&untouched, 70, 60));
}
