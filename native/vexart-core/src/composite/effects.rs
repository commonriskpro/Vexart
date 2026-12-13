// native/vexart-core/src/composite/effects.rs
// Backdrop filter passes, blur downsampling/upsampling, and rounded rect clipping.

use crate::error::{Error, Result};
use crate::composite::filter_batch::{self, FilterJob};
use crate::paint::instances::ImageMaskInstance;
use crate::composite::ops::{BackdropFilter, RoundedMask};
use crate::paint::{PaintContext, Radii};
use bytemuck::bytes_of;

pub(crate) fn source_image_size(pctx: &PaintContext, image: u64) -> Result<(u32, u32)> {
    match pctx.images.get(&image) {
        Some(img) => {
            let size = img.texture.size();
            Ok((size.width, size.height))
        }
        None => Err(Error::InvalidHandle),
    }
}

pub(crate) fn create_effect_destination(
    pctx: &mut PaintContext,
    _label: &'static str,
    width: u32,
    height: u32,
) -> (wgpu::Texture, wgpu::TextureView) {
    let current_frame = pctx.frame;
    pctx.texture_pool
        .acquire(&pctx.wgpu.device, width, height, current_frame)
}

pub(crate) fn register_effect_output(
    pctx: &mut PaintContext,
    label: &'static str,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
) -> u64 {
    let bind_group = pctx
        .wgpu
        .device
        .create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(label),
            layout: &pctx.wgpu.image_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&pctx.wgpu.cached_sampler),
                },
            ],
        });

    let handle = pctx.alloc_image_handle();
    let size = texture.size();
    pctx.images.insert(
        handle,
        crate::paint::ImageRecord {
            texture,
            view,
            bind_group,
            width: size.width,
            height: size.height,
            references: 1,
        },
    );
    handle
}

#[cfg(test)]
pub(crate) fn remove_temp_image(pctx: &mut PaintContext, handle: u64) {
    if let Some(img) = pctx.images.remove(&handle) {
        let size = img.texture.size();
        let required_usage = wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST;
        if img.texture.format() == wgpu::TextureFormat::Rgba8Unorm
            && img.texture.usage().contains(required_usage)
            && size.depth_or_array_layers == 1
        {
            drop(img.bind_group);
            let current_frame = pctx.frame;
            pctx.texture_pool.release(
                img.texture,
                img.view,
                size.width,
                size.height,
                current_frame,
            );
        }
    }
}

/// Parameters of the 7-op color filter pass, already NaN-resolved.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ColorFilterParams {
    pub(crate) brightness: f32,
    pub(crate) contrast: f32,
    pub(crate) saturate: f32,
    pub(crate) grayscale: f32,
    pub(crate) invert: f32,
    pub(crate) sepia: f32,
    pub(crate) hue_rotate_deg: f32,
}

pub(crate) fn create_image_bind_group(
    pctx: &PaintContext,
    label: &'static str,
    view: &wgpu::TextureView,
) -> wgpu::BindGroup {
    pctx.wgpu
        .device
        .create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(label),
            layout: &pctx.wgpu.image_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&pctx.wgpu.cached_sampler),
                },
            ],
        })
}

/// Begin a full-target pass that clears to transparent and draws one
/// full-NDC instance. Every effect pass overwrites its whole destination, so a
/// pooled (previously used) texture never exposes stale texels.
pub(crate) fn begin_effect_pass<'e>(
    encoder: &'e mut wgpu::CommandEncoder,
    label: &'static str,
    view: &'e wgpu::TextureView,
) -> wgpu::RenderPass<'e> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                store: wgpu::StoreOp::Store,
            },
            depth_slice: None,
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}

/// The largest blur radius in pixels; larger requests are clamped to it.
pub(crate) const MAX_BLUR_RADIUS: f32 = 32.0;
/// Up to this radius the blur runs at full resolution.
const FULL_RESOLUTION_MAX_RADIUS: f32 = 8.0;
/// Radius per unit of the downsample factor above `FULL_RESOLUTION_MAX_RADIUS`: the grid is
/// `radius / 6` pixels (at least 2), which keeps `sigma = radius / 2` at 3 grid texels or more
/// (above 16 px: at least 2.8, where the taps per side would run out first).
const RADIUS_PER_FACTOR: f32 = 6.0;
/// Taps per side the blur shader holds (`MAX_TAPS` in `backdrop_blur.wgsl`).
const MAX_TAPS_PER_SIDE: u32 = 8;

// Pass modes of `backdrop_blur.wgsl`.
const MODE_HORIZONTAL_DIRECT: f32 = 0.0;
const MODE_DOWNSAMPLE_HORIZONTAL: f32 = 1.0;
pub(crate) const MODE_VERTICAL_UPSAMPLE: f32 = 2.0;
const MODE_DOWNSAMPLE_HORIZONTAL_PREMULTIPLIED: f32 = 3.0;
const MODE_HORIZONTAL_DIRECT_PREMULTIPLIED: f32 = 4.0;

/// How a blur of one radius is evaluated: the Gaussian runs on a grid `factor` times coarser than
/// the image, with the factor growing with the radius.
///
/// The factor keeps the Gaussian well sampled on its own grid (`sigma = radius / 2` is at least 2.8
/// grid texels above the full-resolution threshold, where the kernel stays at full resolution) and
/// the taps per side within the shader's `MAX_TAPS` (`round(radius / factor) <= 8`). It also keeps
/// the work per image pixel of the downsampling horizontal pass bounded (one texel load per tap and
/// per texel of the box: `2 * round(radius / factor) + 1` loads per pixel, at most 17).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct BlurPlan {
    /// The radius in pixels, clamped to `0..=MAX_BLUR_RADIUS`.
    pub(crate) radius: f32,
    /// Texels of the image per texel of the blur grid: 1 up to 8 px, then 2 to 5.
    pub(crate) factor: u32,
}

impl BlurPlan {
    pub(crate) fn new(radius: f32) -> Self {
        let radius = if radius.is_finite() { radius.clamp(0.0, MAX_BLUR_RADIUS) } else { 0.0 };
        let factor = if radius <= FULL_RESOLUTION_MAX_RADIUS {
            1
        } else {
            let sampled = (radius / RADIUS_PER_FACTOR).floor() as u32;
            // Few enough taps: `round(radius / factor) <= MAX_TAPS_PER_SIDE`.
            let reaching = (radius / (MAX_TAPS_PER_SIDE as f32 + 0.5)).floor() as u32 + 1;
            sampled.max(reaching).max(2)
        };
        debug_assert!((radius / factor as f32).round() as u32 <= MAX_TAPS_PER_SIDE);
        Self { radius, factor }
    }

    /// Size of the intermediate texture for an image of `width` x `height`: the image itself at
    /// full resolution, otherwise its blocks plus a one row border above and below.
    pub(crate) fn intermediate_size(&self, width: u32, height: u32) -> (u32, u32) {
        if self.factor == 1 {
            return (width, height);
        }
        (width.div_ceil(self.factor), height.div_ceil(self.factor) + 2)
    }

    /// The `(mode, grid factor)` of each pass, in drawing order (two of them): the
    /// shader's `mode` constants of the horizontal pass (which also downsamples when the grid is
    /// coarser than the image) and of the vertical one (which also upsamples).
    ///
    /// `premultiplied` says the source holds premultiplied colour (a rendered target, read as it
    /// is) instead of a straight-alpha image: the horizontal pass then takes bilinear fetches
    /// where the straight-alpha one loads and premultiplies texel by texel.
    pub(crate) fn modes(&self, premultiplied: bool) -> [(f32, u32); 2] {
        let first = match (self.factor == 1, premultiplied) {
            (true, false) => MODE_HORIZONTAL_DIRECT,
            (false, false) => MODE_DOWNSAMPLE_HORIZONTAL,
            (true, true) => MODE_HORIZONTAL_DIRECT_PREMULTIPLIED,
            (false, true) => MODE_DOWNSAMPLE_HORIZONTAL_PREMULTIPLIED,
        };
        [(first, self.factor), (MODE_VERTICAL_UPSAMPLE, self.factor)]
    }
}

/// Render `[blur] -> [color filter]` for `image` (one batch of one image: see
/// `filter_batch`), returning the new image handle.
///
/// The blur is a separable Gaussian evaluated by `BlurPlan`; every intermediate texture comes
/// from the texture pool and goes back to it once the submission that reads them is recorded.
pub(crate) fn render_effect_chain(
    pctx: &mut PaintContext,
    image: u64,
    blur_radius: Option<f32>,
    color: Option<ColorFilterParams>,
) -> Result<u64> {
    let (width, height) = source_image_size(pctx, image)?;
    let bind_group = pctx.images.get(&image).ok_or(Error::InvalidHandle)?.bind_group.clone();
    let job = FilterJob { source: [0, 0, width, height], blur: blur_radius.map(BlurPlan::new), color };
    let mut filtered = filter_batch::run(pctx, &filter_batch::Source::Image { bind_group }, &[job])?;
    let Some(atlas) = filtered.atlases.pop() else { return Err(Error::invalid("effect chain produced no output")) };
    // A single image fills its atlas, so the atlas is the image.
    debug_assert_eq!((atlas.size, filtered.placed[0].1), ((width, height), [0, 0]));
    drop(atlas.bind_group);
    Ok(register_effect_output(pctx, "vexart-effect-chain-bind-group", atlas.texture, atlas.view))
}

#[cfg(test)]
pub(crate) fn render_blur_image(pctx: &mut PaintContext, image: u64, blur_radius: f32) -> Result<u64> {
    render_effect_chain(pctx, image, Some(blur_radius), None)
}

/// Apply backdrop blur + color filter chain to an image, producing a new image handle.
///
/// `params_ptr` points to a 32-byte buffer: 8 × f32 in order:
///   blur, brightness, contrast, saturate, grayscale, invert, sepia, hue_rotate_deg
///
/// NaN means "parameter absent" from the TS caller.
/// Blur is applied first, then the 7-op color filter chain.
/// Returns the new image handle in `*out_image`.
pub(crate) fn image_filter_backdrop(
    pctx: &mut PaintContext,
    image: u64,
    filter: BackdropFilter,
) -> Result<u64> {
    let filter = filter.resolved();
    let has_blur = filter.has_blur();
    let has_color = filter.has_color();

    source_image_size(pctx, image)?;

    if !has_blur && !has_color {
        return Err(Error::invalid("backdrop filter has no effect to apply"));
    }

    // Blur (if any) then color filter (if any), recorded into one encoder.
    let color = has_color.then_some(ColorFilterParams {
        brightness: filter.brightness,
        contrast: filter.contrast,
        saturate: filter.saturate,
        grayscale: filter.grayscale,
        invert: filter.invert,
        sepia: filter.sepia,
        hue_rotate_deg: filter.hue_rotate_deg,
    });
    render_effect_chain(pctx, image, has_blur.then_some(filter.blur), color)
}

/// Apply a rounded-rect SDF mask to an image, producing a new image handle. A `region`
/// retains the original box geometry for a cropped source image.
pub(crate) fn image_mask_rounded_rect(
    pctx: &mut PaintContext,
    image: u64,
    mask: &RoundedMask,
) -> Result<u64> {
    // The shader reads `radius_uniform` in mode 0 and the four corners in mode 1.
    let (radius_uniform, radius_tl, radius_tr, radius_br, radius_bl, mode) = match mask.radii {
        Radii::Uniform(radius) => (radius, 0.0, 0.0, 0.0, 0.0, 0.0),
        Radii::PerCorner(c) => (0.0, c.tl, c.tr, c.br, c.bl, 1.0),
    };
    let mask_rect = mask.region.map(|r| [r.x, r.y, r.w, r.h]);

    // Determine source image size.
    let (src_w, src_h) = source_image_size(pctx, image)?;

    // Create destination texture.
    let (dst_texture, dst_view) =
        create_effect_destination(pctx, "vexart-mask-dst", src_w, src_h);

    // Build mask instance (full-NDC quad, mask fills same region).
    let instance = ImageMaskInstance {
        x: -1.0,
        y: -1.0,
        w: 2.0,
        h: 2.0,
        mask_x: mask_rect.map(|rect| rect[0]).unwrap_or(-1.0),
        mask_y: mask_rect.map(|rect| rect[1]).unwrap_or(-1.0),
        mask_w: mask_rect.map(|rect| rect[2]).unwrap_or(2.0),
        mask_h: mask_rect.map(|rect| rect[3]).unwrap_or(2.0),
        radius_uniform,
        radius_tl,
        radius_tr,
        radius_br,
        radius_bl,
        mode,
        _pad0: 0.0,
        _pad1: 0.0,
    };

    let instance_bytes = bytes_of(&instance);
    let offset = pctx.alloc_vertex_space(instance_bytes.len());
    pctx.wgpu
        .queue
        .write_buffer(&pctx.vertex_buffer, offset as u64, instance_bytes);

    // Extract source bind group before mutable ops.
    let src_img = pctx.images.get(&image).ok_or(Error::InvalidHandle)?;
    let src_bg_ptr: *const wgpu::BindGroup = &src_img.bind_group as *const wgpu::BindGroup;

    let mut encoder = pctx
        .wgpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("vexart-mask-encoder"),
        });

    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("vexart-mask-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &dst_view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
                depth_slice: None,
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });

        pass.set_pipeline(&pctx.wgpu.pipelines.image_mask());
        pass.set_vertex_buffer(
            0,
            pctx.vertex_buffer
                .slice(offset as u64..(offset + instance_bytes.len()) as u64),
        );
        // SAFETY: src_bg_ptr is stable — image is in pctx.images (heap map).
        pass.set_bind_group(0, unsafe { &*src_bg_ptr }, &[]);
        pass.draw(0..6, 0..1);
    }

    pctx.wgpu.queue.submit(std::iter::once(encoder.finish()));

    // Register new image.
    let dst_bind_group = pctx
        .wgpu
        .device
        .create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vexart-mask-bind-group"),
            layout: &pctx.wgpu.image_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&dst_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&pctx.wgpu.cached_sampler),
                },
            ],
        });

    let handle = pctx.alloc_image_handle();
    pctx.images.insert(
        handle,
        crate::paint::ImageRecord {
            texture: dst_texture,
            view: dst_view,
            bind_group: dst_bind_group,
            width: src_w,
            height: src_h,
            references: 1,
        },
    );

    Ok(handle)
}

#[cfg(test)]
mod plan_tests {
    use super::*;

    #[test]
    fn test_blur_plan_picks_the_grid_from_the_radius_within_the_shader_tap_limit() {
        for (radius, factor, passes) in [(0.0, 1, 2), (4.0, 1, 2), (8.0, 1, 2), (8.5, 2, 2), (16.0, 2, 2), (17.0, 3, 2), (18.0, 3, 2), (24.0, 4, 2), (30.0, 5, 2), (32.0, 5, 2), (48.0, 5, 2)] {
            let plan = BlurPlan::new(radius);
            assert_eq!((plan.factor, plan.modes(false).len()), (factor, passes), "radius {radius}");
            assert!(plan.modes(false).iter().all(|&(_, f)| f == plan.factor));
            let taps = (plan.radius / plan.factor as f32).round() as u32;
            assert!(taps <= MAX_TAPS_PER_SIDE, "radius {radius}: {taps} taps");
        }
        assert_eq!(BlurPlan::new(f32::NAN).radius, 0.0);
        assert_eq!(BlurPlan::new(-3.0).radius, 0.0);
        assert_eq!(BlurPlan::new(48.0).radius, MAX_BLUR_RADIUS);
    }

    #[test]
    fn test_blur_plan_intermediates_are_the_image_or_its_blocks_with_a_border() {
        assert_eq!(BlurPlan::new(4.0).intermediate_size(100, 50), (100, 50));
        assert_eq!(BlurPlan::new(12.0).intermediate_size(101, 50), (51, 25 + 2));
        assert_eq!(BlurPlan::new(32.0).intermediate_size(1, 1), (1, 3));
        assert_eq!(BlurPlan::new(32.0).intermediate_size(100, 50), (20, 10 + 2));
    }
}
