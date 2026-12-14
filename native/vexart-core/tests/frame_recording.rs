//! A frame is recorded into one command encoder and submitted once, with one coalesced upload:
//! the layers, composites, filters, copies and the readback of a presentation share a single
//! `queue.submit`. These tests read `Context::gpu_stats` around whole frames, and check that the
//! recording stays correct where it is easiest to break: when a frame outgrows the upload buffer,
//! when an operation fails half way, and when nothing was recorded at all.
#![cfg(feature = "gpu-tests")]

mod common;

use common::*;
use vexart_core::{BackdropFilter, Color, CommandBuffer, Context, GpuStats, LayerQuad, LoadMode, PixelRect, Radii, Rect, ShapeRect, Size, SurfaceFilter, TargetId};

const W: u32 = 64;
const H: u32 = 32;

fn fill(context: &mut Context, target: TargetId, rect: (f64, f64, f64, f64), color: u32) {
    let mut commands = CommandBuffer::new();
    commands
        .push_shape_rect(&ShapeRect {
            rect: Rect::from_pixels(rect.0, rect.1, rect.2, rect.3, W as f64, H as f64),
            size: Size { w: rect.2 as f32, h: rect.3 as f32 },
            radii: Radii::Uniform(0.0),
            fill: Color::from_rgba_u32(color),
            stroke: Color::TRANSPARENT,
            stroke_width: 0.0,
            emulated_clip: false,
        })
        .expect("shape");
    context.submit(target, &commands).expect("fill");
}

fn pixel(pixels: &[u8], x: u32, y: u32) -> [u8; 4] {
    let at = ((y * W + x) * 4) as usize;
    [pixels[at], pixels[at + 1], pixels[at + 2], pixels[at + 3]]
}

/// Run `frame` and return what it cost.
fn measure(context: &mut Context, frame: impl FnOnce(&mut Context)) -> GpuStats {
    let before = context.gpu_stats();
    frame(context);
    context.gpu_stats().since(before)
}

#[test]
fn a_frame_with_several_layers_is_one_submit_and_one_upload() {
    let Some(mut context) = gpu() else { return };
    let cost = measure(&mut context, |context| {
        // A child layer, composited into a parent, the parent copied to an image and read back.
        let child = context.create_target(W, H).unwrap();
        context.begin_layer(child, LoadMode::Clear(Color::TRANSPARENT)).unwrap();
        fill(context, child, (0.0, 0.0, 32.0, 32.0), 0xff0000ff);
        context.end_layer(child).unwrap();

        let parent = context.create_target(W, H).unwrap();
        context.begin_layer(parent, LoadMode::Clear(Color::from_rgba_u32(0x0000ffff))).unwrap();
        fill(context, parent, (32.0, 0.0, 32.0, 32.0), 0x00ff00ff);
        context.composite_layers(parent, &[LayerQuad::rect(child, PixelRect::new(0, 0, W, H), W, H, 1.0)]).unwrap();
        context.end_layer(parent).unwrap();
        context.copy_region_to_image(parent, 0, 0, W, H).unwrap();
        let pixels = readback(context, parent, W, H);
        assert_eq!(pixel(&pixels, 4, 4), [255, 0, 0, 255], "child over parent");
        assert_eq!(pixel(&pixels, 48, 4), [0, 255, 0, 255], "parent's own fill");
        context.destroy_target(child).unwrap();
        context.destroy_target(parent).unwrap();
    });
    assert_eq!(cost.submits, 1, "{cost:?}");
    assert_eq!(cost.uploads, 1, "{cost:?}");
    assert_eq!(cost.compute_passes, 1, "{cost:?}");
    assert!(cost.render_passes >= 3, "{cost:?}");
}

#[test]
fn filters_and_surfaces_stay_in_the_frames_single_submit() {
    let Some(mut context) = gpu() else { return };
    let cost = measure(&mut context, |context| {
        let surface = context.create_target(W, H).unwrap();
        context.begin_layer(surface, LoadMode::Clear(Color::TRANSPARENT)).unwrap();
        fill(context, surface, (8.0, 8.0, 16.0, 16.0), 0xff0000ff);
        context.end_layer(surface).unwrap();
        let set = context
            .filter_surfaces(&[SurfaceFilter { target: surface, filter: BackdropFilter { blur: 4.0, ..BackdropFilter::IDENTITY } }])
            .unwrap();
        context.destroy_target(surface).unwrap();

        let parent = context.create_target(W, H).unwrap();
        context.begin_layer(parent, LoadMode::Clear(Color::from_rgba_u32(0x0000ffff))).unwrap();
        let quad = LayerQuad::rect(TargetId::default(), PixelRect::new(0, 0, W, H), W, H, 1.0).quad;
        context.draw_filtered_surface(parent, set, 0, &quad).unwrap();
        context.release_backdrops(set).unwrap();
        context.end_layer(parent).unwrap();
        let pixels = readback(context, parent, W, H);
        assert_ne!(pixel(&pixels, 16, 16), [0, 0, 255, 255], "the filtered surface was drawn");
        context.destroy_target(parent).unwrap();
    });
    assert_eq!(cost.submits, 1, "{cost:?}");
    assert_eq!(cost.uploads, 1, "{cost:?}");
}

#[test]
fn flush_submits_what_is_recorded_and_nothing_twice() {
    let Some(mut context) = gpu() else { return };
    let target = context.create_target(W, H).unwrap();
    let cost = measure(&mut context, |context| {
        context.begin_layer(target, LoadMode::Clear(Color::TRANSPARENT)).unwrap();
        fill(context, target, (0.0, 0.0, 16.0, 16.0), 0xff0000ff);
        context.end_layer(target).unwrap();
        context.flush().unwrap();
        // Nothing new was recorded: a second flush is free.
        context.flush().unwrap();
    });
    assert_eq!(cost.submits, 1, "{cost:?}");
    assert_eq!(cost.uploads, 1, "{cost:?}");
    // Reading back after a flush still sees the flushed work, in one more submit (the readback pass).
    let after = measure(&mut context, |context| {
        let pixels = readback(context, target, W, H);
        assert_eq!(pixel(&pixels, 4, 4), [255, 0, 0, 255]);
    });
    assert_eq!(after.submits, 1, "{after:?}");
}

#[test]
fn a_failed_operation_leaves_the_frame_recordable() {
    let Some(mut context) = gpu() else { return };
    let target = context.create_target(W, H).unwrap();
    let cost = measure(&mut context, |context| {
        context.begin_layer(target, LoadMode::Clear(Color::from_rgba_u32(0x0000ffff))).unwrap();
        fill(context, target, (0.0, 0.0, 32.0, 32.0), 0xff0000ff);
        // Unknown source target: refused before anything is recorded for it.
        let missing = TargetId::default();
        assert!(context.composite_layers(target, &[LayerQuad::rect(missing, PixelRect::new(0, 0, W, H), W, H, 1.0)]).is_err());
        // Beginning a second layer is refused, the first stays open and usable.
        assert!(context.begin_layer(target, LoadMode::Load).is_err());
        fill(context, target, (32.0, 0.0, 32.0, 32.0), 0x00ff00ff);
        context.end_layer(target).unwrap();
        // Ending twice is refused, and nothing is left half recorded.
        assert!(context.end_layer(target).is_err());
        let pixels = readback(context, target, W, H);
        assert_eq!(pixel(&pixels, 4, 4), [255, 0, 0, 255]);
        assert_eq!(pixel(&pixels, 48, 4), [0, 255, 0, 255]);
    });
    assert_eq!(cost.submits, 1, "{cost:?}");
}

#[test]
fn a_frame_larger_than_the_upload_buffer_grows_it_and_keeps_every_range() {
    let Some(mut context) = gpu() else { return };
    let target = context.create_target(W, H).unwrap();
    context.begin_layer(target, LoadMode::Clear(Color::TRANSPARENT)).unwrap();
    // Drawn before the growth: must survive in the buffer the early passes were recorded with.
    fill(&mut context, target, (0.0, 0.0, 16.0, 32.0), 0xff0000ff);
    // Several MB of instances in one frame, past the base capacity.
    let mut commands = CommandBuffer::new();
    for _ in 0..24_000 {
        commands
            .push_shape_rect(&ShapeRect {
                rect: Rect::from_pixels(16.0, 0.0, 16.0, 32.0, W as f64, H as f64),
                size: Size { w: 16.0, h: 32.0 },
                radii: Radii::Uniform(0.0),
                fill: Color::from_rgba_u32(0x00ff00ff),
                stroke: Color::TRANSPARENT,
                stroke_width: 0.0,
                emulated_clip: false,
            })
            .unwrap();
    }
    context.submit(target, &commands).unwrap();
    // Drawn after the growth.
    fill(&mut context, target, (32.0, 0.0, 16.0, 32.0), 0x0000ffff);
    context.end_layer(target).unwrap();
    let cost = measure(&mut context, |context| {
        let pixels = readback(context, target, W, H);
        assert_eq!(pixel(&pixels, 4, 4), [255, 0, 0, 255], "range from before the growth");
        assert_eq!(pixel(&pixels, 20, 4), [0, 255, 0, 255], "range that caused the growth");
        assert_eq!(pixel(&pixels, 40, 4), [0, 0, 255, 255], "range from after the growth");
    });
    // The frame's upload went out in the readback's submit; the growth flushed the part staged
    // before it, so the frame took two writes, not one per range.
    assert_eq!(cost.submits, 1, "{cost:?}");
    assert!(cost.uploads <= 2, "{cost:?}");

    // The buffer is reused by later frames: one upload each, no matter how many frames.
    for _ in 0..8 {
        let cost = measure(&mut context, |context| {
            context.begin_layer(target, LoadMode::Clear(Color::TRANSPARENT)).unwrap();
            fill(context, target, (0.0, 0.0, 16.0, 32.0), 0xff0000ff);
            context.end_layer(target).unwrap();
            let _ = readback(context, target, W, H);
        });
        assert_eq!((cost.submits, cost.uploads), (1, 1), "{cost:?}");
    }
}
