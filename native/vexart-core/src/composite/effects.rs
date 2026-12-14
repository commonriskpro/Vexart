// native/vexart-core/src/composite/effects.rs
// Backdrop filter passes, blur downsampling/upsampling, and rounded rect clipping.

use crate::error::{Error, Result};
use crate::composite::filter_batch::{self, FilterJob};
use crate::paint::instances::ImageMaskInstance;
use crate::composite::ops::{BackdropFilter, RoundedMask};
use crate::paint::recorder::FrameRecorder;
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
    recorder: &'e mut FrameRecorder,
    device: &wgpu::Device,
    label: &'static str,
    view: &wgpu::TextureView,
) -> wgpu::RenderPass<'e> {
    recorder.render_pass(
        device,
        &wgpu::RenderPassDescriptor {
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
        },
    )
}

/// The largest blur radius in pixels; larger requests are clamped to it.
pub(crate) const MAX_BLUR_RADIUS: f32 = 32.0;
/// Smallest `sigma` of the Gaussian on its own grid, in texels of the grid, that a reduced blur
/// accepts (derived at `BlurPlan`).
const MIN_GRID_SIGMA: f32 = 2.0;
/// Up to this radius the blur stays on the image: a grid of 2 texels is the first the quality
/// bound allows (`sigma = 2 * MIN_GRID_SIGMA`, radius `2 * sigma`), and the kernel's support is
/// then exactly the radius (an impulse spreads no further), which a coarser grid cannot promise:
/// its box average and interpolation reach up to `1.5 * factor` pixels beyond.
const FULL_RESOLUTION_MAX_RADIUS: f32 = 4.0 * MIN_GRID_SIGMA;
/// Largest grid factor: the box of the downsampling pass is `ceil(factor / 2)` squared fetches
/// (the loops of `box_fetch` in `backdrop_blur_core.wgsl` are bounded by it).
const MAX_FACTOR: u32 = 8;
/// Taps per side the blur shader holds (`MAX_TAPS` in `backdrop_blur_core.wgsl`).
const MAX_TAPS_PER_SIDE: u32 = 8;
/// The smallest `sigma` of the kernel: a pixel is a box filter, about a Gaussian of 0.3 px, and a
/// narrower kernel would alias.
const MIN_SIGMA: f32 = 0.75;

// Pass modes of `backdrop_blur_core.wgsl`.
const MODE_HORIZONTAL_DIRECT: f32 = 0.0;
const MODE_BOX_DOWN: f32 = 1.0;
const MODE_VERTICAL_FULL: f32 = 2.0;
const MODE_BOX_DOWN_PREMULTIPLIED: f32 = 3.0;
const MODE_HORIZONTAL_DIRECT_PREMULTIPLIED: f32 = 4.0;
const MODE_VERTICAL_PREMULTIPLIED: f32 = 5.0;
const MODE_UPSAMPLE: f32 = 6.0;

/// A pass of a blur: the instance parameters `[radius, mode, scale, sigma]` of
/// `backdrop_blur_core.wgsl` (radius and sigma in texels of the grid the pass runs on).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct BlurPass {
    pub(crate) params: [f32; 4],
}

impl BlurPass {
    #[cfg(test)]
    fn mode(&self) -> f32 {
        self.params[1]
    }
}

/// How a blur of one radius is evaluated.
///
/// Up to a radius of 8 px (`sigma` 4) the Gaussian runs at full resolution in two passes
/// (horizontal, vertical). Wider than that it runs on a grid `factor` times coarser than the
/// image, because a Gaussian that wide is smooth: four passes, a box average down to the grid, the
/// two directions of the Gaussian on it (a few texels wide, one fetch per tap) and the bilinear
/// upsample back (one fetch per pixel). A Gaussian evaluated on the image costs a fetch per tap
/// and pixel; here the first three passes touch `1 / factor^2` of the pixels and the last one
/// fetches once.
///
/// The factor is the largest the quality allows. The grid has to sample the Gaussian well, and the
/// upsample interpolates it linearly, whose error is at most `h^2 / 8` times the curvature of what
/// it interpolates (`h` is one texel; an edge blurred by `sigma` has a curvature of at most
/// `0.242 / sigma^2` of its height): with `sigma` at least `MIN_GRID_SIGMA = 2` texels on the grid
/// that is `0.242 / (8 * 4)` = 0.76 % of the contrast, 2 levels of 255, on the sharpest edge
/// there is. The shader's tap limit (`radius / factor <= 8`) is the other bound.
///
/// The box average widens the kernel: a box of `factor` texels has a variance of
/// `(factor^2 - 1) / 12` px^2, which the Gaussian on the grid leaves out (`grid_sigma`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct BlurPlan {
    /// The radius in pixels, clamped to `0..=MAX_BLUR_RADIUS`.
    pub(crate) radius: f32,
    /// Texels of the image per texel of the blur grid: 1 for narrow blurs, up to `MAX_FACTOR`.
    pub(crate) factor: u32,
}

impl BlurPlan {
    pub(crate) fn new(radius: f32) -> Self {
        let radius = if radius.is_finite() { radius.clamp(0.0, MAX_BLUR_RADIUS) } else { 0.0 };
        let factor = if radius <= FULL_RESOLUTION_MAX_RADIUS {
            1
        } else {
            let by_quality = ((radius * 0.5) / MIN_GRID_SIGMA).floor() as u32;
            // Few enough taps: `ceil(radius / factor) <= MAX_TAPS_PER_SIDE`.
            let by_taps = (radius / MAX_TAPS_PER_SIDE as f32).ceil() as u32;
            by_quality.max(by_taps).clamp(2, MAX_FACTOR)
        };
        debug_assert!(factor == 1 || (radius / factor as f32).ceil() as u32 <= MAX_TAPS_PER_SIDE);
        Self { radius, factor }
    }

    /// Whether the Gaussian runs on a coarser grid (four passes) rather than on the image (two).
    pub(crate) fn is_reduced(&self) -> bool {
        self.factor > 1
    }

    /// Size of the first pass's output for an image of `width` x `height`: the image itself at
    /// full resolution, otherwise its blocks plus a one texel border all round (the border holds
    /// the repeated edge texels, so the Gaussian and the upsample continue the image as repeating
    /// its edge does).
    pub(crate) fn intermediate_size(&self, width: u32, height: u32) -> (u32, u32) {
        if !self.is_reduced() {
            return (width, height);
        }
        (width.div_ceil(self.factor) + 2, height.div_ceil(self.factor) + 2)
    }

    /// Radius of the kernel in texels of the grid it runs on.
    fn grid_radius(&self) -> f32 {
        self.radius / self.factor as f32
    }

    /// `sigma` of the kernel in texels of the grid it runs on. The box average of the first pass
    /// has a variance of `(factor^2 - 1) / 12` px^2, which is taken off the Gaussian, so the two
    /// together are the `sigma = max(radius / 2, 0.75)` of the full-resolution kernel.
    fn grid_sigma(&self) -> f32 {
        let sigma = (self.radius * 0.5).max(MIN_SIGMA);
        let factor = self.factor as f32;
        let box_variance = (factor * factor - 1.0) / 12.0;
        (sigma * sigma - box_variance).max(MIN_SIGMA * MIN_SIGMA).sqrt() / factor
    }

    fn pass(&self, mode: f32) -> BlurPass {
        BlurPass { params: [self.grid_radius(), mode, self.factor as f32, self.grid_sigma()] }
    }

    /// The first pass, which reads the source: the horizontal pass at full resolution, the box
    /// average down to the grid otherwise. `premultiplied` says the source holds premultiplied
    /// colour (a rendered target, read with bilinear fetches) instead of straight alpha (an
    /// image, loaded and premultiplied texel by texel).
    pub(crate) fn first_pass(&self, premultiplied: bool) -> BlurPass {
        self.pass(match (self.is_reduced(), premultiplied) {
            (false, false) => MODE_HORIZONTAL_DIRECT,
            (false, true) => MODE_HORIZONTAL_DIRECT_PREMULTIPLIED,
            (true, false) => MODE_BOX_DOWN,
            (true, true) => MODE_BOX_DOWN_PREMULTIPLIED,
        })
    }

    /// The horizontal Gaussian on the grid (a reduced blur's second pass).
    pub(crate) fn horizontal_pass(&self) -> BlurPass {
        self.pass(MODE_HORIZONTAL_DIRECT_PREMULTIPLIED)
    }

    /// The vertical Gaussian on the grid (a reduced blur's third pass), still premultiplied.
    pub(crate) fn vertical_pass(&self) -> BlurPass {
        self.pass(MODE_VERTICAL_PREMULTIPLIED)
    }

    /// The last pass, drawn at the final resolution and writing straight alpha: the vertical
    /// Gaussian at full resolution, the bilinear upsample of the grid otherwise.
    pub(crate) fn last_pass(&self) -> BlurPass {
        self.pass(if self.is_reduced() { MODE_UPSAMPLE } else { MODE_VERTICAL_FULL })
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
    pctx.stage_upload(offset, instance_bytes);

    {
        let PaintContext { recorder, wgpu, images, vertex_buffer, .. } = &mut *pctx;
        let src_img = images.get(&image).ok_or(Error::InvalidHandle)?;
        let mut pass = begin_effect_pass(recorder, &wgpu.device, "vexart-mask-pass", &dst_view);
        pass.set_pipeline(wgpu.pipelines.image_mask());
        pass.set_vertex_buffer(0, vertex_buffer.slice(offset as u64..(offset + instance_bytes.len()) as u64));
        pass.set_bind_group(0, &src_img.bind_group, &[]);
        pass.draw(0..6, 0..1);
    }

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
    fn test_blur_plan_picks_the_grid_from_the_kernel_within_the_shader_tap_limit() {
        for (radius, factor) in [(0.0, 1), (4.0, 1), (8.0, 1), (8.5, 2), (12.0, 3), (16.0, 4), (20.0, 5), (24.0, 6), (28.0, 7), (32.0, 8), (48.0, 8)] {
            let plan = BlurPlan::new(radius);
            assert_eq!(plan.factor, factor, "radius {radius}");
            let taps = (plan.radius / plan.factor as f32).ceil() as u32;
            assert!(taps <= MAX_TAPS_PER_SIDE, "radius {radius}: {taps} taps");
            if plan.is_reduced() {
                // `sigma / factor` (before the box variance is taken off) is the quality bound.
                assert!(radius * 0.5 / plan.factor as f32 >= MIN_GRID_SIGMA, "radius {radius}: the grid samples the Gaussian");
            }
        }
        assert_eq!(BlurPlan::new(f32::NAN).radius, 0.0);
        assert_eq!(BlurPlan::new(-3.0).radius, 0.0);
        assert_eq!(BlurPlan::new(48.0).radius, MAX_BLUR_RADIUS);
    }

    #[test]
    fn test_blur_plan_kernel_on_the_grid_makes_up_the_full_resolution_sigma() {
        for radius in [8.0f32, 12.0, 16.0, 24.0, 32.0] {
            let plan = BlurPlan::new(radius);
            let f = plan.factor as f32;
            // Variance on the image: the Gaussian on the grid plus the box average.
            let total = (plan.grid_sigma() * f).powi(2) + (f * f - 1.0) / 12.0;
            assert!((total - (radius * 0.5).powi(2)).abs() < 1e-3, "radius {radius}: {total}");
        }
        // Full resolution is the plain kernel.
        assert_eq!(BlurPlan::new(4.0).grid_sigma(), 2.0);
        assert_eq!(BlurPlan::new(1.0).grid_sigma(), 0.75);
    }

    #[test]
    fn test_blur_plan_passes_are_two_at_full_resolution_and_four_on_a_grid() {
        let full = BlurPlan::new(4.0);
        assert_eq!((full.first_pass(false).mode(), full.first_pass(true).mode(), full.last_pass().mode()), (MODE_HORIZONTAL_DIRECT, MODE_HORIZONTAL_DIRECT_PREMULTIPLIED, MODE_VERTICAL_FULL));
        let reduced = BlurPlan::new(24.0);
        assert_eq!((reduced.first_pass(false).mode(), reduced.first_pass(true).mode()), (MODE_BOX_DOWN, MODE_BOX_DOWN_PREMULTIPLIED));
        assert_eq!((reduced.horizontal_pass().mode(), reduced.vertical_pass().mode(), reduced.last_pass().mode()), (MODE_HORIZONTAL_DIRECT_PREMULTIPLIED, MODE_VERTICAL_PREMULTIPLIED, MODE_UPSAMPLE));
        // The kernel of a pass is in texels of its grid; every pass carries the factor.
        for pass in [reduced.first_pass(true), reduced.horizontal_pass(), reduced.vertical_pass(), reduced.last_pass()] {
            assert_eq!((pass.params[0], pass.params[2]), (4.0, 6.0));
        }
    }

    #[test]
    fn test_blur_plan_intermediates_are_the_image_or_its_blocks_with_a_border() {
        assert_eq!(BlurPlan::new(4.0).intermediate_size(100, 50), (100, 50));
        assert_eq!(BlurPlan::new(12.0).intermediate_size(101, 50), (34 + 2, 17 + 2));
        assert_eq!(BlurPlan::new(32.0).intermediate_size(1, 1), (3, 3));
        assert_eq!(BlurPlan::new(32.0).intermediate_size(100, 50), (13 + 2, 7 + 2));
    }
}
