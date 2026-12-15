// native/vexart-core/src/context/mod.rs
// The owned, safe entry point of the `vexart-core` crate.
//
// A `Context` owns every piece of native engine state: the GPU (`PaintContext`:
// device, pipelines, targets, images, texture pool, atlases), the font system and
// MSDF atlas, and the Kitty transport (output sink, frame caches, SHM segments, zlib
// workers). A frontend creates and owns its own.
//
// ── Ownership of former globals ───────────────────────────────────────────────
// Moved in (fields of `Context` or of what it owns): the paint context, font system,
// MSDF atlas, image handle counter, presentation frame counter, resource budget and
// high-water mark, transport mode, frame/digest caches, tmux placeholder ownership,
// SHM handle table and ring, zlib worker pool and band cache, and the output sink.
//
// Deliberately still process-wide, each because the thing it names is process-wide:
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
// re-enter another. The only lock that can be taken beneath a `Context` is a SHM state
// mutex (`kitty::shm::SharedShm`), never the reverse. The pipeline warm-up thread
// takes neither (only per-pipeline `OnceLock`s). Nothing holds the context lock while
// waiting for another thread, and the lock is held across a GPU readback exactly as
// the paint lock always was.

mod partial;
mod present;
mod text;

use crate::composite::{
    self, BackdropBox, BackdropFilter, BackdropStats, BridgeLayerBatchItem, ClippedRegion, ImageQuad, LayerQuad, RoundedMask, SurfaceFilter, SurfaceFilterStats,
};
use crate::error::{Error, Result};
use crate::kitty::partial::PartialEmit;
use crate::kitty::transport::{Transport, TransportMode};
use crate::kitty::writer::Sink;
use crate::paint::{Color, CommandBuffer, Dispatch, GpuStats, LoadMode, PaintContext};
use crate::types::FrameStats;

pub use partial::Recomposed;
pub use present::*;
pub use text::*;

/// Default memory budget: 512MB (per ARCHITECTURE §8.3).
pub const DEFAULT_BUDGET_BYTES: u64 = 512 * 1024 * 1024;
/// Minimum allowed budget: 32MB (per ARCHITECTURE §8.3).
pub const MIN_BUDGET_BYTES: u64 = 32 * 1024 * 1024;

macro_rules! handle {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[repr(transparent)]
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, bytemuck::Pod, bytemuck::Zeroable)]
        pub struct $name(u64);

        impl $name {
            /// Rebuild a handle from its raw integer. Only the C boundary needs this, because
            /// it carries handles as integers; Rust callers receive handles from the
            /// `Context` that made them.
            #[doc(hidden)]
            pub const fn from_raw(raw: u64) -> Self {
                Self(raw)
            }

            /// The wrapped raw handle value (the C-ABI representation).
            #[doc(hidden)]
            pub const fn raw(self) -> u64 {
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
    /// A set of filtered images: those of one `Context::capture_backdrops` or one
    /// `Context::filter_surfaces`.
    BackdropSetId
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

/// What the GPU adapter reports about itself, for diagnostics (see [`Context::gpu_info`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuInfo {
    /// The adapter's name, as the driver reports it.
    pub name: String,
    /// The graphics API in use (`Metal`, `Vulkan`, `Dx12`, `Gl`, ...).
    pub backend: String,
    /// `DiscreteGpu`, `IntegratedGpu`, `VirtualGpu`, `Cpu` or `Other`.
    pub device_type: String,
    /// The driver's name and version (empty when the backend does not report one).
    pub driver: String,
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
    /// The resource statistics as a JSON document.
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

/// Where a context's terminal bytes go.
pub enum Output {
    /// The process's stdout, one flushed write per call. What a terminal app wants.
    Stdout,
    /// Any writer: a pipe, a file, a capture buffer.
    Writer(Sink),
    /// Nowhere. Frames are still read back and encoded, so timings stay honest.
    Discard,
}

/// Whether a context creates its GPU device when it is built.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gpu {
    /// Create it now: `Context::new` fails with `Error::GpuInit` when no adapter exists.
    Eager,
    /// Create it on the first GPU method, and again after a `reset`.
    Lazy,
}

/// Everything a `Context` is built from.
pub struct ContextConfig {
    /// GPU memory budget in bytes, raised to `MIN_BUDGET_BYTES` when smaller. Also what
    /// `reset` returns the budget to.
    pub budget_bytes: u64,
    pub transport: TransportMode,
    pub output: Output,
    pub gpu: Gpu,
    /// Dirty-region emission (see `PartialEmit`). `None` is whole frames, byte for byte; it is
    /// what `ContextConfig::default()` gives, deliberately: an embedder that writes to a
    /// `Writer`/`Discard` sink or runs headless has no terminal to answer the capability probe
    /// and must not receive probe bytes it never asked for. An application that talks to a
    /// real terminal starts from `ContextConfig::from_env()`, which turns the mode on (behind
    /// the probe) unless `VEXART_PARTIAL_EMIT` opts out, the way the C shim does, or sets
    /// `Some(PartialEmit::default())` itself.
    pub partial_emit: Option<PartialEmit>,
}

impl Default for ContextConfig {
    /// The default budget, direct transport to stdout, GPU created up front. Pure: it reads
    /// nothing from the environment (see `from_env`).
    fn default() -> Self {
        Self {
            budget_bytes: DEFAULT_BUDGET_BYTES,
            transport: TransportMode::Direct,
            output: Output::Stdout,
            gpu: Gpu::Eager,
            partial_emit: None,
        }
    }
}

impl ContextConfig {
    /// The default configuration plus what the environment says about partial emission:
    /// ON (behind the capability probe) unless `VEXART_PARTIAL_EMIT=0|false|off`, `force`
    /// without the probe (see `PartialEmit::from_env`). A frontend that presents to a real
    /// terminal calls it explicitly, or sets the fields itself.
    pub fn from_env() -> Self {
        Self { partial_emit: PartialEmit::from_env(), ..Self::default() }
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
    /// The budget `reset` returns to: the one the context was configured with.
    initial_budget_bytes: u64,
    high_water_mark: u64,
    /// First image handle the next GPU instance will hand out (carried across `reset`).
    image_handle_floor: u64,
}

impl Context {
    /// Build a context from `config`. Fonts, the transport and SHM work without a GPU;
    /// with `Gpu::Lazy` the device is created by the first GPU method.
    pub fn new(config: ContextConfig) -> Result<Self> {
        let budget_bytes = config.budget_bytes.max(MIN_BUDGET_BYTES);
        let mut transport = match config.output {
            Output::Stdout => Transport::new(),
            Output::Writer(sink) => Transport::with_writer(sink),
            Output::Discard => Transport::with_writer(Box::new(crate::kitty::writer::DiscardSink)),
        };
        transport.set_mode(config.transport);
        transport.partial.configure(config.partial_emit);
        let mut context = Self {
            paint: None,
            transport,
            text: text::TextState::new(),
            budget_bytes,
            initial_budget_bytes: budget_bytes,
            high_water_mark: 0,
            image_handle_floor: 1,
        };
        if config.gpu == Gpu::Eager {
            context.ensure_gpu()?;
        }
        Ok(context)
    }

    /// A lazy-GPU context writing to stdout, for tests of what needs no adapter.
    #[cfg(test)]
    pub(crate) fn without_gpu() -> Self {
        Self::new(ContextConfig { gpu: Gpu::Lazy, ..ContextConfig::default() })
            .expect("a lazy context cannot fail to build")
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

    /// The adapter in use, or `None` while the GPU is not initialised (a lazy context before
    /// its first GPU call).
    pub fn gpu_info(&self) -> Option<GpuInfo> {
        self.paint.as_ref().map(|paint| {
            let info = &paint.wgpu.adapter_info;
            let driver = match (info.driver.is_empty(), info.driver_info.is_empty()) {
                (true, _) => String::new(),
                (false, true) => info.driver.clone(),
                (false, false) => format!("{} {}", info.driver, info.driver_info),
            };
            GpuInfo {
                name: info.name.clone(),
                backend: format!("{:?}", info.backend),
                device_type: format!("{:?}", info.device_type),
                driver,
            }
        })
    }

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

    /// Whether the GPU is currently initialised.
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
        self.budget_bytes = self.initial_budget_bytes;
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
        composite::target_create(paint, width, height).map(TargetId)
    }

    /// Create a view of the rectangle `x, y, width, height` of `parent` (a target made by
    /// [`create_target`](Self::create_target)): a handle that draws land in that rectangle of the
    /// parent's texture, laid out as if it were a target of `width` x `height` of its own. Views
    /// of one parent draw in the parent's one render pass, so many small surfaces cost the passes
    /// of one big one: lay them out side by side in a parent, clear it once with a layer, draw
    /// each surface into its view, end the layer and filter them all
    /// ([`filter_surfaces`](Self::filter_surfaces) reads a view's rectangle).
    ///
    /// A view keeps what it draws to its rectangle: the viewport is the rectangle, so geometry
    /// beyond it is clipped, and the scissor is cut to it. Cells may touch (no gutter is needed).
    ///
    /// **What is the same bytes.** A surface drawn in a view has the same bytes wherever its
    /// rectangle is: at any origin, in an atlas of any size, beside any neighbours. That is not
    /// the bytes it has in a target of its own, nor in the main target: those are drawn with the
    /// interpolated build of the paint shaders (a fragment reads its place in its quad from a
    /// varying, which the rasterizer interpolates with a precision that follows the quad's absolute
    /// position, so the same draw would differ by rounding from place to place of an atlas), and a
    /// view with the exact build (a fragment's place derived from its whole pixel minus the
    /// view's origin). The two draw the same picture and differ where rounding breaks a tie the
    /// other way (a stroke exactly half a pixel wide, the hard edge of a texel). A caller that
    /// wants a surface's pixels to depend on the surface alone must therefore choose between a view
    /// and a target of its own by the surface alone, never by the frame, the batch or the count.
    ///
    /// A draw into a view must give the quad's size in pixels in the instance's size lanes
    /// (`ShapeRect::size`, the gradient and shadow sizes): the exact build locates the shape by it,
    /// the interpolated one scales the quad to it.
    ///
    /// The exact build reads the window of the view as immediate data, so views need an adapter
    /// with `Features::IMMEDIATES`; [`Context::new`] fails without one (every Metal adapter has it).
    ///
    /// What a view can be given: [`submit`](Self::submit) and [`dispatch`](Self::dispatch),
    /// [`render_text`](Self::render_text) and [`render_text_batch`](Self::render_text_batch),
    /// [`render_image_transform_layer`](Self::render_image_transform_layer), and
    /// [`set_scissor`](Self::set_scissor) / [`reset_scissor`](Self::reset_scissor) (in the view's
    /// own coordinates; the parent's scissor does not apply to its views), all only while the
    /// parent has an open layer: a view has no layer or pass of its own, and `begin_layer` on it
    /// is an error. [`filter_surfaces`](Self::filter_surfaces) takes a view once its parent's layer
    /// has ended, and [`destroy_target`](Self::destroy_target) forgets it.
    ///
    /// A view refuses the draw kinds that have no exact build (circles, polygons and beziers) and the
    /// ones that read other targets (backdrop blur and filter, image mask, self filter) with an
    /// error.
    ///
    /// What it cannot: be read back or presented, be the source or the destination of a copy or a
    /// composite, host a backdrop or a filtered surface drawn into it (`draw_backdrop`,
    /// `draw_filtered_surface`, `capture_backdrops`, `update_uniform`, ...), or be the parent of a
    /// view. Every such call fails with [`Error::InvalidHandle`]; nothing is drawn wrongly. A
    /// surface that needs one of them is drawn in a target of its own.
    ///
    /// The rectangle must be non-empty and inside the parent. Views are released with
    /// `destroy_target` (the view's, which leaves the parent as it is), and at the latest when the
    /// parent is destroyed, which invalidates every view of it.
    pub fn create_target_view(&mut self, parent: TargetId, x: u32, y: u32, width: u32, height: u32) -> Result<TargetId> {
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        composite::target_create_view(paint, parent.0, [x, y, width, height]).map(TargetId)
    }

    /// Destroy a target and return its texture to the pool, with every view of it. Destroying a
    /// view only forgets the view.
    pub fn destroy_target(&mut self, target: TargetId) -> Result<()> {
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        composite::target_destroy(paint, target.0)
    }

    /// Drop every pooled texture (see `vexart_composite_pool_clear`).
    pub fn clear_texture_pool(&mut self) -> Result<()> {
        Self::gpu(&mut self.paint, self.image_handle_floor)?.texture_pool.clear();
        Ok(())
    }

    /// Give back the memory that only exists to make the next frame cheaper: pooled textures,
    /// the full-frame readback buffers, the regional readback pool, the text-run cache and the
    /// compression workers and caches. Freed heap goes back to the allocator, which keeps the
    /// pages it shares with live blocks (measured: `malloc_zone_pressure_relief` returned
    /// nothing after a trim), so the GPU buffers are what a trim gives back to the system. Nothing the terminal or the caller can observe changes;
    /// each of these is rebuilt on demand, so the first frame after a trim costs a little more.
    /// Call it when the application has been idle, never between `begin_layer` and `end_layer`
    /// (a target with an open layer keeps its buffers). Returns the GPU bytes released.
    pub fn trim(&mut self) -> u64 {
        self.text.trim();
        self.transport.trim();
        let released = match self.paint.as_mut() {
            None => 0,
            Some(paint) => {
                let pooled = paint.texture_pool.total_bytes as u64;
                paint.texture_pool.clear();
                let regional = paint.regional_pool.take().map_or(0, |pool| pool.gpu_bytes());
                let readback = paint.targets.release_readback_buffers();
                pooled + regional + readback
            }
        };
        released
    }

    /// Begin a render layer on `target`; its first pass clears or loads per `load`.
    pub fn begin_layer(&mut self, target: TargetId, load: LoadMode) -> Result<()> {
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        composite::target_begin_layer(paint, target.0, load)
    }

    /// End the active layer. Its GPU work is recorded into the frame's command encoder together
    /// with every other layer, composite and readback of the frame, and submitted once: by the
    /// readback that presents the frame (`present`, `readback_rgba`), by `flush`, or by
    /// `advance_presentation_frame` at the latest. Nothing is submitted here.
    pub fn end_layer(&mut self, target: TargetId) -> Result<()> {
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        composite::target_end_layer(paint, target.0)
    }

    /// Submit what the frame has recorded so far (layers, composites, filters, copies) without
    /// reading anything back. The presenting calls do this themselves; call it to bound the
    /// latency of GPU work that is not presented, or to make a frame's GPU work start early.
    /// A layer that is still open stays open: only what it has recorded is submitted.
    pub fn flush(&mut self) -> Result<()> {
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        paint.submit_recorded();
        Ok(())
    }

    /// What the context has submitted, recorded and uploaded since it was created (cumulative:
    /// take a reading before and after a frame and use [`GpuStats::since`]). Zeroes without a GPU.
    pub fn gpu_stats(&self) -> GpuStats {
        self.paint.as_ref().map_or_else(GpuStats::default, |paint| paint.gpu_stats())
    }

    /// Set the hardware scissor rectangle of a target (of a view: in the view's coordinates).
    pub fn set_scissor(&mut self, target: TargetId, x: u32, y: u32, width: u32, height: u32) -> Result<()> {
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        composite::target_set_scissor(paint, target.0, x, y, width, height)
    }

    /// Clear the hardware scissor rectangle of a target.
    pub fn reset_scissor(&mut self, target: TargetId) -> Result<()> {
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        composite::target_reset_scissor(paint, target.0)
    }

    // ─── Painting ──────────────────────────────────────────────────────────

    /// Decode a packed paint graph (`wire` format) into the context's scratch command
    /// buffer and draw it onto `target`. Equivalent to `CommandBuffer::decode` followed
    /// by `submit`, without a buffer of your own.
    pub fn dispatch(&mut self, target: TargetId, graph: &[u8]) -> Result<Dispatch> {
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        invalidate(paint, target);
        paint.dispatch(target.0, graph)
    }

    /// Draw a command buffer onto `target`: upload its instances and record them into
    /// one render pass (or the target's active layer pass).
    pub fn submit(&mut self, target: TargetId, commands: &CommandBuffer) -> Result<FrameStats> {
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        invalidate(paint, target);
        paint.submit(target.0, commands)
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
        clear: Color,
    ) -> Result<()> {
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        invalidate(paint, target);
        composite::composite_render_image_layer(paint, target.0, image.0, x, y, w, h, z, clear)
    }

    /// Composite an image using an explicit transformed quad + opacity.
    pub fn render_image_transform_layer(
        &mut self,
        target: TargetId,
        image: ImageId,
        quad: &ImageQuad,
        clear: Color,
    ) -> Result<()> {
        let instance = bytemuck::cast(*quad);
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        invalidate(paint, target);
        composite::composite_render_image_transform_layer(paint, target.0, image.0, &instance, clear)
    }

    /// Composite one retained source target onto another using only transform/opacity.
    pub fn update_uniform(
        &mut self,
        target: TargetId,
        source: TargetId,
        quad: &ImageQuad,
        clear: Color,
    ) -> Result<()> {
        let instance = bytemuck::cast(*quad);
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        invalidate(paint, target);
        composite::composite_update_uniform(paint, target.0, source.0, &instance, clear)
    }

    /// Composite a batch of layer items onto a target in a single render pass.
    pub fn composite_layers(&mut self, target: TargetId, items: &[LayerQuad]) -> Result<()> {
        if items.is_empty() {
            return Ok(());
        }
        // `LayerQuad` and the batch item share one layout, so this is a view, not a copy.
        let items: &[BridgeLayerBatchItem] = bytemuck::cast_slice(items);
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        invalidate(paint, target);
        composite::composite_layers_batch(paint, target.0, items)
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
        composite::copy_region_to_image(paint, target.0, x, y, w, h).map(ImageId)
    }

    /// Apply backdrop blur and the colour filter chain to an image, returning a new image.
    pub fn filter_backdrop(&mut self, image: ImageId, filter: BackdropFilter) -> Result<ImageId> {
        let resolved = filter.resolved();
        if !resolved.has_blur() && !resolved.has_color() {
            return Err(Error::invalid("backdrop filter has no effect to apply"));
        }
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        composite::image_filter_backdrop(paint, image.0, resolved).map(ImageId)
    }

    /// Mask an image with a rounded-rect SDF, returning a new image.
    pub fn mask_rounded_rect(&mut self, image: ImageId, mask: &RoundedMask) -> Result<ImageId> {
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        composite::image_mask_rounded_rect(paint, image.0, mask).map(ImageId)
    }

    /// Filter the pixels under `boxes` of `target`, each box's region: a few render passes for all
    /// of them (a blur-only set is two, however many boxes it has; the blur reads the target as it
    /// is, and a box that only has a colour filter is copied to straight alpha first, one more pass). The images are drawn onto the target with
    /// [`draw_backdrop`](Self::draw_backdrop), in paint order, and released with
    /// [`release_backdrops`](Self::release_backdrops).
    ///
    /// What a box's filter sees is the target as it is **now**: if the target has an open layer
    /// it is submitted first (so every draw so far is in the snapshot) and a new one is opened
    /// (`LoadMode::Load`, same scissor). A box may therefore share a set with another only when
    /// nothing drawn between this call and the moment either box is drawn touches the box's
    /// region: anything that does is something its backdrop has to show, and the box belongs in a
    /// set captured after it was drawn. The engine does not check this; the caller's paint-order
    /// bookkeeping guarantees it.
    ///
    /// A box's region is cut to the target; an empty region, or one entirely outside the target,
    /// is an error and nothing is captured. A box whose filter applies nothing is inert.
    pub fn capture_backdrops(&mut self, target: TargetId, boxes: &[BackdropBox]) -> Result<BackdropSetId> {
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        composite::backdrop::capture(paint, target.0, boxes).map(BackdropSetId)
    }

    /// Draw box `index` (its position in the `boxes` of the capture) of `set` onto `target`: the
    /// filtered pixels, corners rounded by the box's radii, blended over what the target holds,
    /// as a quad in the open layer's pass (no pass of its own). The target must have an open
    /// layer. An inert box draws nothing.
    pub fn draw_backdrop(&mut self, target: TargetId, set: BackdropSetId, index: usize) -> Result<()> {
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        invalidate(paint, target);
        composite::backdrop::draw(paint, target.0, set.0, index)
    }

    /// Release a set: its textures go back to the pool. A layer that has drawn the set and is
    /// still open keeps them until it is ended, so a set may be released as soon as its last
    /// box is drawn.
    pub fn release_backdrops(&mut self, set: BackdropSetId) -> Result<()> {
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        composite::backdrop::release(paint, set.0)
    }

    /// Filter finished offscreen surfaces together: a few render passes
    /// for all of them (a blur-only batch is two, however many surfaces it has). Each surface is
    /// drawn with [`draw_filtered_surface`](Self::draw_filtered_surface), in paint order, and the
    /// set is released with [`release_backdrops`](Self::release_backdrops).
    ///
    /// A surface is a target, or a view of one ([`create_target_view`](Self::create_target_view)): the
    /// rectangle of its parent. Surfaces drawn into views of one parent are read from that one
    /// texture, each from its own rectangle, and come out as they do from a target of their own.
    ///
    /// Every surface's layer (a view's parent's) must have ended (its draws are submitted). A surface's pixels do not
    /// depend on its parent, so any surfaces may share a call, whatever they overlap or whatever is
    /// drawn between them; a surface whose own subtree holds filtered surfaces must be filtered
    /// after those. The snapshot copies a surface whole, so the target (and the views of it, once
    /// every one of them was filtered) may be destroyed as soon as this returns. A filter that applies nothing is an error (draw that surface itself).
    pub fn filter_surfaces(&mut self, surfaces: &[SurfaceFilter]) -> Result<BackdropSetId> {
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        let jobs: Vec<(u64, BackdropFilter)> = surfaces.iter().map(|s| (s.target.0, s.filter)).collect();
        composite::surface_filter::filter(paint, &jobs).map(BackdropSetId)
    }

    /// Draw surface `index` (its position in the `surfaces` of the call) of `set` onto `target` as
    /// the quad `quad` (corners, opacity, rounding as for
    /// [`render_image_transform_layer`](Self::render_image_transform_layer); `fit` must be zero),
    /// blended over what the target holds, in the open layer's pass (no pass of its own). The
    /// target must have an open layer.
    pub fn draw_filtered_surface(&mut self, target: TargetId, set: BackdropSetId, index: usize, quad: &ImageQuad) -> Result<()> {
        let instance = bytemuck::cast(*quad);
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        invalidate(paint, target);
        composite::surface_filter::draw(paint, target.0, set.0, index, &instance)
    }

    /// What the surface filters have done so far (zero before the GPU exists).
    pub fn surface_filter_stats(&self) -> SurfaceFilterStats {
        self.paint.as_ref().map(|paint| paint.backdrops.surface_stats).unwrap_or_default()
    }

    /// What the backdrop machinery has done so far (zero before the GPU exists).
    pub fn backdrop_stats(&self) -> BackdropStats {
        self.paint.as_ref().map(|paint| paint.backdrops.stats).unwrap_or_default()
    }

    /// Fused clipped-region composite. Consumes `src` on success.
    pub fn render_clipped_region(&mut self, dest: TargetId, src: TargetId, region: ClippedRegion) -> Result<()> {
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        invalidate(paint, dest);
        composite::composite_render_clipped_region(paint, dest.0, src.0, region)
    }

    /// Whether the clip-chain emulation is byte-identical to the legacy chain on this GPU.
    pub fn clip_emulation_exact(&mut self) -> Result<bool> {
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        Ok(composite::clip_chain_emulation_exact(paint))
    }

    /// Blocking GPU→CPU readback of a whole target as RGBA8 into `dst`
    /// (needs `width*height*4` bytes). The stats describe the readback itself: `draw_calls`
    /// is the one pack dispatch, `primitives` the pixels read, `gpu_time_us` the time until the
    /// GPU's result was mapped and `cpu_time_us` the whole call.
    pub fn readback_rgba(&mut self, target: TargetId, dst: &mut [u8]) -> Result<FrameStats> {
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        composite::readback_rgba(paint, target.0, dst)
    }

    /// Render `commands` onto a fresh `width` x `height` target whose first pass is `load`,
    /// and return its RGBA8 pixels (`width * height * 4` bytes, top row first). The target
    /// exists only for the call. Convenience for tests and offline rendering.
    pub fn render_to_rgba(
        &mut self,
        width: u32,
        height: u32,
        load: LoadMode,
        commands: &CommandBuffer,
    ) -> Result<Vec<u8>> {
        let target = self.create_target(width, height)?;
        let rendered = self.render_target_rgba(target, width, height, load, commands);
        // The target goes whatever happened, so a failed render leaks nothing.
        let released = self.destroy_target(target);
        let pixels = rendered?;
        released?;
        Ok(pixels)
    }

    fn render_target_rgba(
        &mut self,
        target: TargetId,
        width: u32,
        height: u32,
        load: LoadMode,
        commands: &CommandBuffer,
    ) -> Result<Vec<u8>> {
        self.begin_layer(target, load)?;
        let submitted = self.submit(target, commands);
        let ended = self.end_layer(target);
        submitted?;
        ended?;
        let mut pixels = vec![0u8; width as usize * height as usize * 4];
        self.readback_rgba(target, &mut pixels)?;
        Ok(pixels)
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

/// Something other than `Context::recompose` may write `target`: the partial-emission ledger
/// can no longer vouch for its pixels.
fn invalidate(paint: &mut PaintContext, target: TargetId) {
    // Drawing into a view writes its parent.
    let owner = paint.targets.owner(target.0);
    if let Some(record) = paint.targets.get_mut(owner) {
        record.ledger.invalidate();
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        self.reset();
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

#[cfg(test)]
#[path = "font_tests.rs"]
mod font_tests;

#[cfg(test)]
#[path = "partial_tests.rs"]
mod partial_tests;
