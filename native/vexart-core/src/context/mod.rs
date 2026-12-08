// native/vexart-core/src/context/mod.rs
// The owned, safe entry point of the `vexart-core` crate.
//
// A `Context` owns every piece of native engine state: the GPU (`PaintContext`:
// device, pipelines, targets, images, texture pool, atlases), the font system and
// MSDF atlas, and the Kitty transport (output sink, frame caches, SHM segments, zlib
// workers). The C ABI (the `libvexart` crate) is a thin layer that locks one global `Context`
// and calls these methods; a Rust frontend can instead create and own its own.
//
// ── Ownership of former globals ───────────────────────────────────────────────
// Moved in (fields of `Context` or of what it owns): the paint context, font system,
// MSDF atlas, image handle counter, presentation frame counter, resource budget and
// high-water mark, transport mode, frame/digest caches, tmux placeholder ownership,
// SHM handle table and ring, zlib worker pool and band cache, and the output sink.
//
// Deliberately still process-wide, each because the thing it names is process-wide:
// * the last-error slot, `CONTEXT_REF_COUNT` and the global `Context` itself live in
//   `libvexart`, not here: they are the C ABI's handle semantics (one shared
//   instance, reference counted), not engine state.
// * SHM name counters (`shm_posix::NEXT_KITTY_SHM_NAME`, `shm_ring::NEXT_RING_GEN`):
//   segment names live in the kernel's process-wide namespace.
// * `font::msdf_atlas::NEXT_ATLAS_ID`: an identity token that must differ between any
//   two atlases ever created in the process (text-run caches are bound to it).
// * `shm::EMERGENCY` and the `atexit`/panic hook: weak references so process-exit
//   hooks can unlink live segments without a `Context` or its lock; they own nothing.
//
// ── Teardown order (`reset`, and `Drop`, which runs `reset` first) ────────────────
//  1. GPU: `PaintContext::drop` joins the pipeline warm-up thread, then drops targets,
//     images, atlases, pools and buffers, and last the device/queue/pipelines.
//  2. MSDF atlas replaced by a fresh one (new atlas id; text-run cache rebinds).
//  3. Budget and high-water counters reset.
//  4. Transport: every SHM segment (handles and ring) is unlinked and unmapped, frame
//     caches are cleared, zlib workers are joined. The sink, mode and placeholder
//     ownership survive a `reset` and go away with the `Context`.
//  Then the remaining fields drop in declaration order: GPU slot (already empty),
//  transport, text.
//  `reset` keeps the font database (a system font scan is expensive and has no GPU or
//  terminal state) and the image-handle counter (so a handle from before a reset can
//  never alias an image created after it).
//
// ── Lock order ────────────────────────────────────────────────────────────────────
// `Context` methods take `&mut self`: there is no interior locking, so no method can
// re-enter another. Across the C ABI exactly one lock guards the instance
// (`libvexart`'s global context); the only other lock that can be taken beneath it is a SHM state
// mutex (`kitty::shm::SharedShm`), never the reverse. The pipeline warm-up thread
// takes neither (only per-pipeline `OnceLock`s). Nothing holds the context lock while
// waiting for another thread, and the lock is held across a GPU readback exactly as
// the paint lock always was.

mod present;
mod text;

use crate::composite::{self, BridgeLayerBatchItem};
use crate::error::{check, Error, Result};
use crate::kitty::transport::Transport;
use crate::kitty::writer::Sink;
use crate::paint::{Dispatch, PaintContext};
use crate::types::FrameStats;

pub use present::*;
pub use text::*;

/// Default memory budget: 512MB (per ARCHITECTURE §8.3).
pub const DEFAULT_BUDGET_BYTES: u64 = 512 * 1024 * 1024;
/// Minimum allowed budget: 32MB (per ARCHITECTURE §8.3).
pub const MIN_BUDGET_BYTES: u64 = 32 * 1024 * 1024;

macro_rules! handle {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
        pub struct $name(pub u64);

        impl $name {
            /// The wrapped raw handle value (the C-ABI representation).
            pub fn raw(self) -> u64 {
                self.0
            }
        }
    };
}

handle! {
    /// An offscreen render target. `TargetId::DEFAULT` (0) names the built-in 64x64
    /// scratch target that `dispatch` falls back to.
    TargetId
}
handle! {
    /// A GPU image.
    ImageId
}
handle! {
    /// A SHM segment handed to the caller until the terminal consumes it.
    ShmHandle
}
handle! {
    /// An opaque identifier of a resolved font face.
    FontHandle
}

impl TargetId {
    /// The built-in scratch target.
    pub const DEFAULT: TargetId = TargetId(0);
}

/// Snapshot of GPU resource usage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ResourceStats {
    pub budget_bytes: u64,
    pub current_usage: u64,
    pub high_water_mark: u64,
    pub image_count: u32,
    pub image_bytes: u64,
    pub target_count: u32,
    pub target_bytes: u64,
}

impl ResourceStats {
    /// The JSON document the C ABI reports (`vexart_resource_get_stats`).
    pub fn to_json(&self) -> String {
        let mut kinds = Vec::new();
        if self.image_count > 0 {
            kinds.push(format!(
                "\"ImageSprite\":{{\"count\":{},\"bytes\":{}}}",
                self.image_count, self.image_bytes
            ));
        }
        if self.target_count > 0 {
            kinds.push(format!(
                "\"LayerTarget\":{{\"count\":{},\"bytes\":{}}}",
                self.target_count, self.target_bytes
            ));
        }
        format!(
            "{{\"budgetBytes\":{},\"currentUsage\":{},\"highWaterMark\":{},\"resourcesByKind\":{{{}}},\"evictionsLastFrame\":0,\"evictionsTotal\":0}}",
            self.budget_bytes,
            self.current_usage,
            self.high_water_mark,
            kinds.join(","),
        )
    }
}

/// The owned native engine. See the module comment for ownership, teardown order and
/// lock order.
pub struct Context {
    // Field order is drop order (after `Drop::drop` has run `reset`).
    paint: Option<PaintContext>,
    transport: Transport,
    text: text::TextState,
    budget_bytes: u64,
    high_water_mark: u64,
    /// First image handle the next GPU instance will hand out (carried across `reset`).
    image_handle_floor: u64,
}

impl Context {
    /// A context with the GPU initialised and output going to stdout.
    pub fn new() -> Result<Self> {
        let mut context = Self::without_gpu();
        context.ensure_gpu()?;
        Ok(context)
    }

    /// A context that has not touched the GPU yet. Fonts, the transport and SHM work
    /// immediately; every GPU method initialises the device on first use, and again
    /// after a `reset`. This is what the C ABI instantiates.
    pub fn without_gpu() -> Self {
        Self {
            paint: None,
            transport: Transport::new(),
            text: text::TextState::new(),
            budget_bytes: DEFAULT_BUDGET_BYTES,
            high_water_mark: 0,
            image_handle_floor: 1,
        }
    }

    /// Replace the destination of every terminal byte this context produces
    /// (stdout by default). Caches keep describing what the previous sink was shown.
    pub fn set_writer(&mut self, writer: Sink) {
        self.transport.set_writer(writer);
    }

    /// Initialise the GPU now (idempotent). Fails with `Error::GpuInit` when no adapter or
    /// device is available.
    pub fn ensure_gpu(&mut self) -> Result<()> {
        Self::gpu(&mut self.paint, self.image_handle_floor).map(|_| ())
    }

    /// Whether the GPU is currently initialised.
    /// The paint context, if the GPU is initialised (tests inspect its tables directly).
    #[cfg(test)]
    pub(crate) fn paint_ref(&self) -> Option<&PaintContext> {
        self.paint.as_ref()
    }

    #[cfg(test)]
    pub(crate) fn budget_bytes(&self) -> u64 {
        self.budget_bytes
    }

    #[cfg(test)]
    pub(crate) fn high_water_mark(&self) -> u64 {
        self.high_water_mark
    }

    #[cfg(test)]
    pub(crate) fn advance_frame_for_test(&mut self) {
        if let Some(paint) = self.paint.as_mut() {
            paint.advance_presentation_frame();
        }
    }

    pub fn has_gpu(&self) -> bool {
        self.paint.is_some()
    }

    /// Release every GPU, SHM and worker resource and return to the freshly-created
    /// state (see the module comment for the exact order). The GPU is re-created on next use.
    pub fn reset(&mut self) {
        // 1. GPU. Dropping the paint context joins the warm-up thread first.
        if let Some(mut paint) = self.paint.take() {
            paint.texture_pool.clear();
            self.image_handle_floor = self.image_handle_floor.max(paint.next_image_handle());
            drop(paint);
        }
        // 2. Atlas.
        self.text.reset_atlas();
        // 3. Counters.
        self.budget_bytes = DEFAULT_BUDGET_BYTES;
        self.high_water_mark = 0;
        // 4. Transport: SHM segments, frame caches, zlib workers.
        self.transport.cleanup();
    }

    fn gpu(slot: &mut Option<PaintContext>, handle_floor: u64) -> Result<&mut PaintContext> {
        if slot.is_none() {
            let mut paint = PaintContext::try_new()?;
            paint.set_next_image_handle(handle_floor);
            *slot = Some(paint);
        }
        match slot {
            Some(paint) => Ok(paint),
            None => Err(Error::GpuDeviceLost),
        }
    }

    // ─── Targets ───────────────────────────────────────────────────────────

    /// Create an offscreen RGBA8 render target.
    pub fn create_target(&mut self, width: u32, height: u32) -> Result<TargetId> {
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        let mut handle = 0u64;
        check(composite::target_create(paint, width, height, &mut handle))?;
        Ok(TargetId(handle))
    }

    /// Destroy a target and return its texture to the pool.
    pub fn destroy_target(&mut self, target: TargetId) -> Result<()> {
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        check(composite::target_destroy(paint, target.0))
    }

    /// Drop every pooled texture (see `vexart_composite_pool_clear`).
    pub fn clear_texture_pool(&mut self) -> Result<()> {
        Self::gpu(&mut self.paint, self.image_handle_floor)?.texture_pool.clear();
        Ok(())
    }

    /// Begin a render layer on `target`; `load_mode` 0 clears to `clear_rgba`.
    pub fn begin_layer(&mut self, target: TargetId, load_mode: u32, clear_rgba: u32) -> Result<()> {
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        check(composite::target_begin_layer(paint, target.0, load_mode, clear_rgba))
    }

    /// End the active layer and submit its GPU work.
    pub fn end_layer(&mut self, target: TargetId) -> Result<()> {
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        check(composite::target_end_layer(paint, target.0))
    }

    /// Set the hardware scissor rectangle of a target.
    pub fn set_scissor(&mut self, target: TargetId, x: u32, y: u32, width: u32, height: u32) -> Result<()> {
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        check(composite::target_set_scissor(paint, target.0, x, y, width, height))
    }

    /// Clear the hardware scissor rectangle of a target.
    pub fn reset_scissor(&mut self, target: TargetId) -> Result<()> {
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        check(composite::target_reset_scissor(paint, target.0))
    }

    // ─── Painting ──────────────────────────────────────────────────────────

    /// Execute a packed paint graph (`wire` format) onto `target`.
    pub fn dispatch(&mut self, target: TargetId, graph: &[u8]) -> Result<Dispatch> {
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        paint.dispatch(target.0, graph)
    }

    /// Upload RGBA8 pixels as a new image. `rgba` may be longer than `width*height*4`.
    pub fn upload_image(&mut self, rgba: &[u8], width: u32, height: u32) -> Result<ImageId> {
        if rgba.is_empty() || width == 0 || height == 0 {
            return Err(Error::invalid("image upload needs non-empty pixels and a non-zero size"));
        }
        let bytes = (width as u64)
            .checked_mul(height as u64)
            .and_then(|px| px.checked_mul(4))
            .ok_or(Error::OutOfBudget)?;
        if (rgba.len() as u64) < bytes {
            return Err(Error::invalid("image pixel buffer is smaller than width*height*4"));
        }
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        let max_dim = paint.wgpu.device.limits().max_texture_dimension_2d;
        if width > max_dim || height > max_dim {
            return Err(Error::invalid("image exceeds the maximum texture dimension"));
        }
        let handle = paint.alloc_image_handle();
        if !paint.upload_image_record(handle, rgba, width, height) {
            return Err(Error::invalid("image upload rejected"));
        }
        Ok(ImageId(handle))
    }

    /// Register a decoded image asset; `rgba` must be exactly `width*height*4` bytes.
    pub fn register_image(&mut self, rgba: &[u8], width: u32, height: u32) -> Result<ImageId> {
        let bytes = (width as u64)
            .checked_mul(height as u64)
            .and_then(|px| px.checked_mul(4))
            .ok_or(Error::OutOfBudget)?;
        if rgba.len() as u64 != bytes {
            return Err(Error::invalid("image pixel buffer must be exactly width*height*4 bytes"));
        }
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        let handle = paint.alloc_image_handle();
        if !paint.upload_image_record(handle, rgba, width, height) {
            return Err(Error::invalid("image upload rejected"));
        }
        Ok(ImageId(handle))
    }

    /// Free an image, returning its texture to the pool when reusable. Unknown ids are a no-op.
    pub fn remove_image(&mut self, image: ImageId) -> Result<()> {
        if image.0 == 0 {
            return Err(Error::invalid("image handle must be non-zero"));
        }
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        if let Some(img) = paint.images.remove(&image.0) {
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
                let frame = paint.frame;
                paint
                    .texture_pool
                    .release(img.texture, img.view, size.width, size.height, frame);
            }
        }
        Ok(())
    }

    /// Check that an image is alive.
    pub fn touch_image(&mut self, image: ImageId) -> Result<()> {
        if image.0 == 0 {
            return Err(Error::invalid("image handle must be non-zero"));
        }
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        if paint.images.contains_key(&image.0) {
            Ok(())
        } else {
            Err(Error::invalid("unknown image handle"))
        }
    }

    /// Acquire an additional owner of an image; pair with `release_image`.
    pub fn retain_image(&mut self, image: ImageId) -> Result<()> {
        if image.0 == 0 {
            return Err(Error::invalid("image handle must be non-zero"));
        }
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        match paint.images.get_mut(&image.0) {
            Some(img) => {
                img.references = img.references.saturating_add(1);
                Ok(())
            }
            None => Err(Error::invalid("unknown image handle")),
        }
    }

    /// Release one owner of an image; the last release frees it.
    pub fn release_image(&mut self, image: ImageId) -> Result<()> {
        if image.0 == 0 {
            return Err(Error::invalid("image handle must be non-zero"));
        }
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        match paint.images.get_mut(&image.0) {
            Some(img) if img.references > 1 => {
                img.references -= 1;
                Ok(())
            }
            Some(_) => {
                paint.images.remove(&image.0);
                Ok(())
            }
            None => Err(Error::invalid("unknown image handle")),
        }
    }

    // ─── Compositing ───────────────────────────────────────────────────────

    /// Composite an image onto a target at (x, y, w, h) with the given z-order.
    #[allow(clippy::too_many_arguments)]
    pub fn render_image_layer(
        &mut self,
        target: TargetId,
        image: ImageId,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        z: u32,
        clear_rgba: u32,
    ) -> Result<()> {
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        check(composite::composite_render_image_layer(
            paint, target.0, image.0, x, y, w, h, z, clear_rgba,
        ))
    }

    /// Composite an image using an explicit transformed quad + opacity
    /// (`params`: one packed `BridgeImageTransformInstance`, 48 bytes).
    pub fn render_image_transform_layer(
        &mut self,
        target: TargetId,
        image: ImageId,
        params: &[u8],
        clear_rgba: u32,
    ) -> Result<()> {
        let params = transform_params(params)?;
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        check(composite::composite_render_image_transform_layer(
            paint, target.0, image.0, params, clear_rgba,
        ))
    }

    /// Composite one retained source target onto another using only transform/opacity
    /// params (`params`: one packed `BridgeImageTransformInstance`, 48 bytes).
    pub fn update_uniform(
        &mut self,
        target: TargetId,
        source: TargetId,
        params: &[u8],
        clear_rgba: u32,
    ) -> Result<()> {
        let params = transform_params(params)?;
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        check(composite::composite_update_uniform(
            paint, target.0, source.0, params, clear_rgba,
        ))
    }

    /// Composite a batch of layer items onto a target in a single render pass.
    pub fn composite_layers(&mut self, target: TargetId, items: &[BridgeLayerBatchItem]) -> Result<()> {
        if items.is_empty() {
            return Ok(());
        }
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        check(composite::composite_layers_batch(paint, target.0, items))
    }

    /// Extract a rectangular region of a target into a new image.
    pub fn copy_region_to_image(
        &mut self,
        target: TargetId,
        x: u32,
        y: u32,
        w: u32,
        h: u32,
    ) -> Result<ImageId> {
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        let mut image = 0u64;
        check(composite::copy_region_to_image(paint, target.0, x, y, w, h, &mut image))?;
        Ok(ImageId(image))
    }

    /// Apply backdrop blur and the 7-op colour filter chain to an image, returning a new image.
    /// `params`: blur, brightness, contrast, saturate, grayscale, invert, sepia, hue_rotate_deg.
    pub fn filter_backdrop(&mut self, image: ImageId, params: &[f32; 8]) -> Result<ImageId> {
        let [blur_raw, brightness_raw, contrast_raw, saturate_raw, grayscale_raw, invert_raw, sepia_raw, hue_raw] =
            *params;
        let or = |value: f32, default: f32| if value.is_nan() { default } else { value };
        let blur = if blur_raw.is_nan() { 0.0 } else { blur_raw.max(0.0) };
        let brightness = or(brightness_raw, 100.0);
        let contrast = or(contrast_raw, 100.0);
        let saturate = or(saturate_raw, 100.0);
        let grayscale = or(grayscale_raw, 0.0);
        let invert = or(invert_raw, 0.0);
        let sepia = or(sepia_raw, 0.0);
        let hue_rotate_deg = or(hue_raw, 0.0);

        let has_blur = blur > 0.0;
        let has_color = (brightness - 100.0).abs() > f32::EPSILON
            || (contrast - 100.0).abs() > f32::EPSILON
            || (saturate - 100.0).abs() > f32::EPSILON
            || grayscale.abs() > f32::EPSILON
            || invert.abs() > f32::EPSILON
            || sepia.abs() > f32::EPSILON
            || hue_rotate_deg.abs() > f32::EPSILON;
        if !has_blur && !has_color {
            return Err(Error::invalid("backdrop filter has no effect to apply"));
        }

        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        let mut out = 0u64;
        check(composite::image_filter_backdrop(
            paint,
            image.0,
            params.as_ptr() as *const u8,
            std::mem::size_of_val(params) as u32,
            &mut out,
        ))?;
        Ok(ImageId(out))
    }

    /// Mask an image with a rounded-rect SDF. `rect`: radius_uniform, tl, tr, br, bl, mode.
    pub fn mask_rounded_rect(&mut self, image: ImageId, rect: &[f32; 6]) -> Result<ImageId> {
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        let mut out = 0u64;
        check(composite::image_mask_rounded_rect(
            paint,
            image.0,
            rect.as_ptr() as *const u8,
            &mut out,
        ))?;
        Ok(ImageId(out))
    }

    /// Mask with an explicit source-box region. `rect`: the six values of `mask_rounded_rect`
    /// followed by mask_x, mask_y, mask_w, mask_h in output NDC.
    pub fn mask_rounded_rect_region(&mut self, image: ImageId, rect: &[f32; 10]) -> Result<ImageId> {
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        let mut out = 0u64;
        check(composite::image_mask_rounded_rect_region(
            paint,
            image.0,
            rect.as_ptr() as *const u8,
            &mut out,
        ))?;
        Ok(ImageId(out))
    }

    /// Fused clipped-region composite. Consumes `src` on success.
    /// `params`: dest_x, dest_y, w, h, src_x, src_y.
    pub fn render_clipped_region(&mut self, dest: TargetId, src: TargetId, params: &[u32; 6]) -> Result<()> {
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        check(composite::composite_render_clipped_region(paint, dest.0, src.0, params))
    }

    /// Whether the clip-chain emulation is byte-identical to the legacy chain on this GPU.
    pub fn clip_emulation_exact(&mut self) -> Result<bool> {
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        Ok(composite::clip_chain_emulation_exact(paint))
    }

    /// Blocking GPU→CPU readback of a whole target as RGBA8 into `dst`
    /// (needs `width*height*4` bytes).
    pub fn readback_rgba(&mut self, target: TargetId, dst: &mut [u8]) -> Result<FrameStats> {
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        let mut stats = FrameStats::default();
        let cap = u32::try_from(dst.len()).unwrap_or(u32::MAX);
        check(composite::readback_rgba(paint, target.0, dst.as_mut_ptr(), cap, &mut stats))?;
        Ok(stats)
    }

    // ─── Resources ─────────────────────────────────────────────────────────

    /// Set the GPU memory budget in MiB (clamped to `MIN_BUDGET_BYTES`).
    pub fn set_budget_mb(&mut self, budget_mb: u32) {
        self.budget_bytes = ((budget_mb as u64) * 1024 * 1024).max(MIN_BUDGET_BYTES);
    }

    /// Current resource usage and budget.
    pub fn resource_stats(&mut self) -> Result<ResourceStats> {
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        let image_count = paint.images.len() as u32;
        let image_bytes: u64 = paint.images.values().map(|img| img.size_bytes()).sum();
        let (target_count, target_bytes) = paint.targets.stats();
        let current_usage = image_bytes + target_bytes;
        self.high_water_mark = self.high_water_mark.max(current_usage);
        Ok(ResourceStats {
            budget_bytes: self.budget_bytes,
            current_usage,
            high_water_mark: self.high_water_mark,
            image_count,
            image_bytes,
            target_count,
            target_bytes,
        })
    }
}

impl Default for Context {
    fn default() -> Self {
        Self::without_gpu()
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        self.reset();
    }
}

/// The 48 bytes of one `BridgeImageTransformInstance`.
fn transform_params(params: &[u8]) -> Result<&[u8]> {
    let expected = std::mem::size_of::<crate::paint::instances::BridgeImageTransformInstance>();
    if params.len() < expected {
        return Err(Error::invalid(format!(
            "transform params must be {expected} bytes (BridgeImageTransformInstance)"
        )));
    }
    Ok(&params[..expected])
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

#[cfg(test)]
#[path = "font_tests.rs"]
mod font_tests;
