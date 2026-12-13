//! A layer begun with `Clear` is cleared before anything reads it, whether or not anything was
//! drawn into it. Pooled textures keep the pixels of their last user, so a clear that never ran
//! would show them through every consumer of the layer: a readback, a layer composite, a
//! filtered surface, an image copied out of it.
#![cfg(feature = "gpu-tests")]

mod common;

use common::*;
use vexart_core::{BackdropFilter, Color, CommandBuffer, Context, ImageQuad, LayerQuad, LoadMode, PixelRect, Radii, Rect, ShapeRect, Size, SurfaceFilter, TargetId};

const W: u32 = 48;
const H: u32 = 32;

const RED: u32 = 0xff0000ff;
const BLUE: u32 = 0x0000ffff;

fn fill(context: &mut Context, target: TargetId, color: u32) {
    let mut commands = CommandBuffer::new();
    commands
        .push_shape_rect(&ShapeRect {
            rect: Rect::from_pixels(0.0, 0.0, W as f64, H as f64, W as f64, H as f64),
            size: Size { w: W as f32, h: H as f32 },
            radii: Radii::Uniform(0.0),
            fill: Color::from_rgba_u32(color),
            stroke: Color::TRANSPARENT,
            stroke_width: 0.0,
            emulated_clip: false,
        })
        .expect("shape");
    context.submit(target, &commands).expect("fill");
}

/// Leave one pooled texture of the test size behind, full of opaque red.
fn dirty_the_pool(context: &mut Context) {
    let target = context.create_target(W, H).expect("target");
    context.begin_layer(target, LoadMode::Clear(Color::from_rgba_u32(RED))).expect("begin");
    fill(context, target, RED);
    context.end_layer(target).expect("end");
    context.destroy_target(target).expect("destroy");
}

/// A target that reuses the dirty pooled texture, begun with `clear` and ended with no draw.
fn empty_layer(context: &mut Context, clear: u32) -> TargetId {
    dirty_the_pool(context);
    let target = context.create_target(W, H).expect("reused target");
    context.begin_layer(target, LoadMode::Clear(Color::from_rgba_u32(clear))).expect("begin");
    context.end_layer(target).expect("end");
    target
}

fn parent(context: &mut Context) -> TargetId {
    let target = context.create_target(W, H).expect("parent");
    context.begin_layer(target, LoadMode::Clear(Color::from_rgba_u32(BLUE))).expect("begin");
    fill(context, target, BLUE);
    target
}

fn all_pixels(pixels: &[u8], expected: [u8; 4]) -> bool {
    pixels.chunks_exact(4).all(|p| p == expected)
}

#[test]
fn an_empty_layer_reads_back_as_its_clear_colour() {
    let Some(mut context) = gpu() else { return };
    let transparent = empty_layer(&mut context, 0);
    assert!(all_pixels(&readback(&mut context, transparent, W, H), [0; 4]), "stale pooled pixels survived a transparent clear");
    context.destroy_target(transparent).unwrap();

    let green = empty_layer(&mut context, 0x00ff00ff);
    assert!(all_pixels(&readback(&mut context, green, W, H), [0, 255, 0, 255]), "stale pooled pixels survived a colour clear");
    context.destroy_target(green).unwrap();
}

#[test]
fn an_empty_layer_composites_as_nothing() {
    let Some(mut context) = gpu() else { return };
    let layer = empty_layer(&mut context, 0);
    let parent = parent(&mut context);
    context.composite_layers(parent, &[LayerQuad::rect(layer, PixelRect::new(0, 0, W, H), W, H, 1.0)]).expect("composite");
    context.end_layer(parent).unwrap();
    assert!(all_pixels(&readback(&mut context, parent, W, H), [0, 0, 255, 255]), "the empty layer painted stale pixels");
}

#[test]
fn an_empty_filtered_surface_stays_transparent() {
    let Some(mut context) = gpu() else { return };
    let filters = [
        BackdropFilter { blur: 6.0, ..BackdropFilter::IDENTITY },
        BackdropFilter { brightness: 140.0, ..BackdropFilter::IDENTITY },
    ];
    // Single surface and several in one batch.
    for count in [1usize, 2] {
        let surfaces: Vec<TargetId> = (0..count).map(|_| empty_layer(&mut context, 0)).collect();
        let parent = parent(&mut context);
        let jobs: Vec<SurfaceFilter> = surfaces.iter().zip(filters).map(|(&target, filter)| SurfaceFilter { target, filter }).collect();
        let set = context.filter_surfaces(&jobs).expect("filter");
        for &surface in &surfaces {
            context.destroy_target(surface).unwrap();
        }
        let quad = LayerQuad::rect(TargetId::default(), PixelRect::new(0, 0, W, H), W, H, 1.0).quad;
        for index in 0..count {
            context.draw_filtered_surface(parent, set, index, &quad).expect("draw");
        }
        context.release_backdrops(set).unwrap();
        context.end_layer(parent).unwrap();
        assert!(all_pixels(&readback(&mut context, parent, W, H), [0, 0, 255, 255]), "{count} empty filtered surface(s) painted stale pixels");
        context.destroy_target(parent).unwrap();
    }
}

#[test]
fn an_image_copied_out_of_an_empty_layer_is_transparent() {
    let Some(mut context) = gpu() else { return };
    let layer = empty_layer(&mut context, 0);
    let image = context.copy_region_to_image(layer, 0, 0, W, H).expect("copy");
    context.destroy_target(layer).unwrap();
    let parent = parent(&mut context);
    let quad: ImageQuad = LayerQuad::rect(TargetId::default(), PixelRect::new(0, 0, W, H), W, H, 1.0).quad;
    context.render_image_transform_layer(parent, image, &quad, Color::TRANSPARENT).expect("composite");
    context.end_layer(parent).unwrap();
    assert!(all_pixels(&readback(&mut context, parent, W, H), [0, 0, 255, 255]), "the copied image held stale pixels");
}
