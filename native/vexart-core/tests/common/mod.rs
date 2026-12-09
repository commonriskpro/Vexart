//! Shared helpers for the GPU pixel tests. Everything goes through the public `Context`
//! API, the same surface the frontend uses.
#![allow(dead_code)]

use vexart_core::{Context, ContextConfig, Error, ImageId, ImageQuad, LoadMode, Color, TargetId};

/// A context with a GPU, or `None` on a machine without an adapter (the test then passes
/// vacuously, as the in-crate GPU tests do).
pub fn gpu() -> Option<Context> {
    let mut context = match Context::new(ContextConfig::default()) {
        Ok(context) => context,
        Err(Error::GpuInit(_)) => return None,
        Err(error) => panic!("unexpected context error: {error}"),
    };
    match context.ensure_gpu() {
        Ok(()) => Some(context),
        Err(Error::GpuInit(_)) => None,
        Err(error) => panic!("unexpected GPU error: {error}"),
    }
}

/// Upload an image of one straight-alpha colour.
pub fn upload_uniform(context: &mut Context, rgba: [u8; 4], width: u32, height: u32) -> ImageId {
    let source = rgba.repeat((width * height) as usize);
    context.upload_image(&source, width, height).expect("upload image")
}

/// Read a whole target back as RGBA8, top row first.
pub fn readback(context: &mut Context, target: TargetId, width: u32, height: u32) -> Vec<u8> {
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    context.readback_rgba(target, &mut pixels).expect("readback");
    pixels
}

/// A `width` x `height` target cleared to `clear`, with `image` composited over all of it.
pub fn render_image(context: &mut Context, image: ImageId, width: u32, height: u32, clear: Color) -> TargetId {
    let target = context.create_target(width, height).expect("create target");
    context.begin_layer(target, LoadMode::Clear(clear)).expect("begin layer");
    context
        .render_image_layer(target, image, 0.0, 0.0, width as f32, height as f32, 0, clear)
        .expect("render image layer");
    context.end_layer(target).expect("end layer");
    target
}

/// Draw `image` through `quad` onto a fresh target cleared to `clear`, and read it back.
pub fn render_image_quad(
    context: &mut Context,
    image: ImageId,
    size: (u32, u32),
    clear: Color,
    quad: &ImageQuad,
) -> Vec<u8> {
    let target = context.create_target(size.0, size.1).expect("create target");
    context.begin_layer(target, LoadMode::Clear(clear)).expect("begin layer");
    context.render_image_transform_layer(target, image, quad, clear).expect("transform layer");
    context.end_layer(target).expect("end layer");
    let pixels = readback(context, target, size.0, size.1);
    context.destroy_target(target).expect("destroy target");
    pixels
}

pub fn pixel(pixels: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let offset = ((y * width + x) * 4) as usize;
    pixels[offset..offset + 4].try_into().unwrap()
}
