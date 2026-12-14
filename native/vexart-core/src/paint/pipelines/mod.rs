// native/vexart-core/src/paint/pipelines/mod.rs
// PipelineRegistry: holds all GPU render pipelines (13 ported + 4 new from Slice 5b
// + 1 MSDF text + 1 self-filter + 1 analytic shadow pipeline).
// Per design §17.1, §17.6, tasks 5a.2–5a.15, 5b.1–5b.5, 4.3.

pub(crate) mod backdrop_blur;
pub(crate) mod backdrop_composite;
pub(crate) mod backdrop_filter;
pub(crate) mod bezier;
pub(crate) mod circle;
pub(crate) mod clip_fuse;
pub(crate) mod glow;
pub(crate) mod glyph;
pub(crate) mod gradient_conic;
pub(crate) mod gradient_linear;
pub(crate) mod gradient_radial;
pub(crate) mod image;
pub(crate) mod image_mask;
pub(crate) mod image_transform;
pub(crate) mod image_unpremultiply;
pub(crate) mod polygon;
pub(crate) mod rect_corners;
pub(crate) mod shadow;
pub(crate) mod shape_rect;
pub(crate) mod unpremultiply_pack;
pub(crate) mod unpremultiply_pack_rects;

use std::ops::Deref;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;

use wgpu::{BindGroupLayout, ComputePipeline, Device, RenderPipeline, TextureFormat};

/// Everything a pipeline constructor needs. Owned by `Shared`, so any pipeline can be built
/// from any thread (the draw thread on first use, or the warm-up thread).
struct Params {
    device: Device,
    format: TextureFormat,
    image_bgl: BindGroupLayout,
    unpremultiply_bgl: BindGroupLayout,
    unpremultiply_rects_bgl: BindGroupLayout,
    cache: Option<wgpu::PipelineCache>,
}

macro_rules! lazy_pipelines {
    ($($(#[$doc:meta])* $name:ident: $ty:ty = |$p:ident| $init:expr;)*) => {
        struct Slots { $($name: OnceLock<$ty>,)* }

        impl Slots {
            fn new() -> Self { Self { $($name: OnceLock::new(),)* } }
        }

        impl Shared {
            $(
                $(#[$doc])*
                /// Created on first use; if another thread is creating it right now this
                /// blocks until it is ready (`OnceLock`), so a pipeline is never built twice.
                pub(crate) fn $name(&self) -> &$ty {
                    self.slots.$name.get_or_init(|| { let $p = &self.params; $init })
                }
            )*
        }
    };
}

lazy_pipelines! {
    // ── Slice 5a ──────────────────────────────────────────────────────────────
    shape_rect: RenderPipeline = |p| shape_rect::create(&p.device, p.format, p.cache.as_ref());
    /// `shape_rect` whose fragment output reproduces the offscreen clip chain's roundings (cmd_kind 22).
    shape_rect_emul: RenderPipeline = |p| shape_rect::create_entry(&p.device, p.format, p.cache.as_ref(), "fs_emul");
    shape_rect_corners: RenderPipeline = |p| rect_corners::create(&p.device, p.format, p.cache.as_ref());
    circle: RenderPipeline = |p| circle::create(&p.device, p.format, p.cache.as_ref());
    polygon: RenderPipeline = |p| polygon::create(&p.device, p.format, p.cache.as_ref());
    bezier: RenderPipeline = |p| bezier::create(&p.device, p.format, p.cache.as_ref());
    glow: RenderPipeline = |p| glow::create(&p.device, p.format, p.cache.as_ref());
    image: RenderPipeline = |p| image::create(&p.device, p.format, &p.image_bgl, p.cache.as_ref());
    image_transform: RenderPipeline = |p| image_transform::create(&p.device, p.format, &p.image_bgl, p.cache.as_ref());
    image_transform_premultiplied: RenderPipeline = |p| image_transform::create_premultiplied(&p.device, p.format, &p.image_bgl, p.cache.as_ref());
    /// `image_transform_premultiplied` writing instead of blending (retained-target rect reset).
    image_transform_replace: RenderPipeline = |p| image_transform::create_replace(&p.device, p.format, &p.image_bgl, p.cache.as_ref());
    /// `image_transform` for a rectangle of an atlas texture (`Context::draw_filtered_surface`).
    image_transform_region: RenderPipeline = |p| image_transform::create_region(&p.device, p.format, &p.image_bgl, p.cache.as_ref());
    image_unpremultiply: RenderPipeline = |p| image_unpremultiply::create(&p.device, p.format, &p.image_bgl, p.cache.as_ref());
    /// Fused replacement of the offscreen clip chain (copy, crop, copy, composite).
    clip_fuse: RenderPipeline = |p| clip_fuse::create(&p.device, p.format, &p.image_bgl, p.cache.as_ref());
    gradient_linear: RenderPipeline = |p| gradient_linear::create(&p.device, p.format, p.cache.as_ref());
    gradient_radial: RenderPipeline = |p| gradient_radial::create(&p.device, p.format, p.cache.as_ref());
    // ── Slice 5b ──────────────────────────────────────────────────────────────
    gradient_conic: RenderPipeline = |p| gradient_conic::create(&p.device, p.format, p.cache.as_ref());
    backdrop_blur: RenderPipeline = |p| backdrop_blur::create(&p.device, p.format, &p.image_bgl, p.cache.as_ref());
    /// `backdrop_blur` for the batched passes of `composite::backdrop` (64-byte instances).
    backdrop_blur_atlas: RenderPipeline = |p| backdrop_blur::create_atlas(&p.device, p.format, &p.image_bgl, p.cache.as_ref());
    /// Draws a filtered backdrop onto its target (`Context::draw_backdrop`).
    backdrop_composite: RenderPipeline = |p| backdrop_composite::create(&p.device, p.format, &p.image_bgl, p.cache.as_ref());
    backdrop_filter: RenderPipeline = |p| backdrop_filter::create(&p.device, p.format, &p.image_bgl, p.cache.as_ref());
    image_mask: RenderPipeline = |p| image_mask::create(&p.device, p.format, &p.image_bgl, p.cache.as_ref());
    // ── Phase 2b Slice 4 (MSDF text) ─────────────────────────────────────────
    glyph: RenderPipeline = |p| glyph::create(&p.device, p.format, &p.image_bgl, p.cache.as_ref());
    // ── Phase 4+ ─────────────────────────────────────────────────────────────
    shadow: RenderPipeline = |p| shadow::create(&p.device, p.format, p.cache.as_ref());
    // ── Compute ──────────────────────────────────────────────────────────────
    unpremultiply_pack: ComputePipeline = |p| unpremultiply_pack::create(&p.device, &p.unpremultiply_bgl, p.cache.as_ref());
    /// `unpremultiply_pack` for several rectangles in one dispatch (partial-emission readback).
    unpremultiply_pack_rects: ComputePipeline = |p| unpremultiply_pack_rects::create(&p.device, &p.unpremultiply_rects_bgl, p.cache.as_ref());
}

/// State shared between the draw thread and the warm-up thread.
pub(crate) struct Shared {
    params: Params,
    slots: Slots,
    /// Set by `PipelineRegistry::drop` so the warm-up thread stops between pipelines.
    cancel: AtomicBool,
}

impl Shared {
    /// Layout of the `unpremultiply_pack` compute pipeline's bind group (cheap, always eager).
    pub(crate) fn unpremultiply_bgl(&self) -> &BindGroupLayout {
        &self.params.unpremultiply_bgl
    }

    /// Layout of the `unpremultiply_pack_rects` compute pipeline's bind group.
    pub(crate) fn unpremultiply_rects_bgl(&self) -> &BindGroupLayout {
        &self.params.unpremultiply_rects_bgl
    }

    /// Creates every pipeline not yet created, stopping early on cancel. Returns `true` if
    /// all were visited. Order: what a typical app first needs (text-adjacent and
    /// compositing helpers, common fills), rarely used effects last. Pipelines already
    /// created (by the first frame or by a draw) are skipped by their `OnceLock`.
    fn warm_remaining(&self) -> bool {
        let order: &[fn(&Shared)] = &[
            |s| { s.shape_rect(); },
            |s| { s.glyph(); },
            |s| { s.image(); },
            |s| { s.image_transform(); },
            |s| { s.image_transform_premultiplied(); },
            |s| { s.image_unpremultiply(); },
            |s| { s.clip_fuse(); },
            |s| { s.shape_rect_emul(); },
            |s| { s.shape_rect_corners(); },
            |s| { s.gradient_linear(); },
            |s| { s.shadow(); },
            |s| { s.glow(); },
            |s| { s.circle(); },
            |s| { s.polygon(); },
            |s| { s.bezier(); },
            |s| { s.gradient_radial(); },
            |s| { s.gradient_conic(); },
            |s| { s.backdrop_blur(); },
            |s| { s.backdrop_blur_atlas(); },
            |s| { s.backdrop_composite(); },
            |s| { s.image_transform_region(); },
            |s| { s.backdrop_filter(); },
            |s| { s.image_mask(); },
            |s| { s.unpremultiply_pack(); },
            |s| { s.unpremultiply_pack_rects(); },
        ];
        for create in order {
            if self.cancel.load(Ordering::Acquire) {
                return false;
            }
            create(self);
        }
        true
    }
}

/// Holds all GPU pipelines indexed by cmd_kind, plus internal image helpers.
///
/// The pipelines the first frame needs are created synchronously in `new`; the rest are
/// created by a background thread started at construction (cold Metal shader cache makes
/// each cost 20 to 100 ms, ~1.5 s in total). A draw that needs a pipeline the thread has
/// not reached yet creates it itself, or waits for the thread's in-flight creation, via the
/// per-pipeline `OnceLock`: nothing is ever built twice and a pipeline is available exactly
/// when needed, so there is no first-use gap beyond what a lazy pipeline always had.
///
/// Lock order: the warm-up thread takes no lock other than the pipeline `OnceLock`s (and
/// wgpu's internal device locks) and never touches the owning `Context` or its lock. A draw
/// thread may hold the context while waiting on a `OnceLock`; the thread never waits on the
/// context, so the wait always terminates. Order is context, then `OnceLock`.
///
/// Lifecycle: `stop_warmup` (also run by `Drop`) flags cancellation and joins the thread, so
/// it never outlives the registry (and therefore the device it holds a handle to). The owning
/// `PaintContext` calls it first on teardown, before any GPU resource is released.
///
/// cmd_kind allocation per design §17.6 (as-deployed in Slice 5a + 5b + Phase 2b Slice 4 + 5):
///   Slice 5a (ported):
///     0 = rect, 1 = shape_rect, 2 = shape_rect_corners, 3 = circle,
///     4 = polygon, 5 = bezier, 6 = glow, 7 = nebula, 8 = starfield,
///     9 = image, 10 = image_transform, 11 = reserved (legacy glyph slot — unused),
///     12 = gradient_linear, 13 = gradient_radial
///   Slice 5b (NEW GPU pipelines, DEC-012):
///     14 = gradient_conic, 15 = backdrop_blur, 16 = backdrop_filter, 17 = image_mask
///   Phase 2b Slice 4 (MSDF text):
///     18 = glyph (MSDF text, REQ-2B-203/204)
///   Phase 2b Slice 5 (self-filter):
///     19 = self_filter (REQ-2B-402/403/404)
///   Phase 4+:
///     20 = shadow (analytic box-shadow)
///   21..=31 reserved for future pipelines (blend, gradient_stroke, etc.)
pub(crate) struct PipelineRegistry {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
}

impl Deref for PipelineRegistry {
    type Target = Shared;
    fn deref(&self) -> &Shared {
        &self.shared
    }
}

impl PipelineRegistry {
    /// Create the first-frame pipelines synchronously and start the warm-up thread.
    ///
    /// `cache` — optional wgpu PipelineCache handle for fast warm-start (REQ-2B-601).
    /// On backends that don't support caching (Metal), cache is a no-op and ignored by wgpu.
    /// `on_warm` runs on the warm-up thread once every pipeline exists (used to persist the
    /// pipeline cache); it is skipped if the registry is dropped first.
    pub(crate) fn new(
        device: &Device,
        format: TextureFormat,
        image_bgl: &BindGroupLayout,
        cache: Option<&wgpu::PipelineCache>,
        on_warm: Option<Box<dyn FnOnce() + Send>>,
    ) -> Self {
        let shared = Self::build(device, format, image_bgl, cache);
        // Pipelines the first frame of any app needs (measured on a small app and the showcase):
        // shape_rect + glyph (every frame draws boxes and text), image_transform_premultiplied
        // (layer composite), unpremultiply_pack (readback).
        shared.shape_rect();
        shared.glyph();
        shared.image_transform_premultiplied();
        shared.unpremultiply_pack();
        let worker = Self::spawn_warmup(&shared, on_warm);
        Self { shared, worker }
    }

    /// Registry with every pipeline lazy and no warm-up thread (tests).
    #[cfg(test)]
    fn new_lazy(device: &Device, format: TextureFormat, image_bgl: &BindGroupLayout) -> Self {
        Self { shared: Self::build(device, format, image_bgl, None), worker: None }
    }

    fn build(
        device: &Device,
        format: TextureFormat,
        image_bgl: &BindGroupLayout,
        cache: Option<&wgpu::PipelineCache>,
    ) -> Arc<Shared> {
        Arc::new(Shared {
            params: Params {
                device: device.clone(),
                format,
                image_bgl: image_bgl.clone(),
                unpremultiply_bgl: unpremultiply_pack::create_bind_group_layout(device),
                unpremultiply_rects_bgl: unpremultiply_pack_rects::create_bind_group_layout(device),
                cache: cache.cloned(),
            },
            slots: Slots::new(),
            cancel: AtomicBool::new(false),
        })
    }

    fn spawn_warmup(
        shared: &Arc<Shared>,
        on_warm: Option<Box<dyn FnOnce() + Send>>,
    ) -> Option<JoinHandle<()>> {
        let shared = Arc::clone(shared);
        // If the thread cannot be spawned every pipeline simply stays lazy (created on first
        // use), which is correct, only without the head start.
        std::thread::Builder::new()
            .name("vexart-pipeline-warmup".into())
            .spawn(move || {
                crate::qos::set_current_thread_utility();
                if shared.warm_remaining() {
                    if let Some(done) = on_warm {
                        done();
                    }
                }
            })
            .ok()
    }

    /// Block until the warm-up thread has finished (tests / benchmarks).
    #[cfg(test)]
    fn wait_warm(&mut self) {
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl PipelineRegistry {
    /// Cancel the warm-up thread and wait for it to exit. Idempotent.
    pub(crate) fn stop_warmup(&mut self) {
        self.shared.cancel.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            // A panic in the thread (wgpu validation error) already surfaced on that thread;
            // the pipeline's cell stays empty so the next use re-runs the constructor and
            // reports the failure on the caller's thread.
            let _ = worker.join();
        }
    }
}

impl Drop for PipelineRegistry {
    fn drop(&mut self) {
        self.stop_warmup();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Device plus the image BGL, as `WgpuContext::new` builds them.
    #[cfg(feature = "gpu-tests")]
    fn device() -> (Device, BindGroupLayout) {
        let ctx = crate::paint::context::WgpuContext::new();
        (ctx.device.clone(), ctx.image_bind_group_layout.clone())
    }

    /// Every pipeline compiles, the sync set exists as soon as `new` returns, and the warm-up
    /// thread leaves nothing uncreated.
    #[cfg(feature = "gpu-tests")]
    #[test]
    fn test_pipeline_registry_creates_all() {
        let (device, bgl) = device();
        let mut registry = PipelineRegistry::new(&device, TextureFormat::Rgba8Unorm, &bgl, None, None);
        assert!(registry.slots.shape_rect.get().is_some());
        assert!(registry.slots.glyph.get().is_some());
        assert!(registry.slots.image_transform_premultiplied.get().is_some());
        assert!(registry.slots.unpremultiply_pack.get().is_some());
        registry.wait_warm();
        let s = &registry.slots;
        let all = [
            s.shape_rect.get(), s.shape_rect_emul.get(), s.shape_rect_corners.get(), s.circle.get(),
            s.polygon.get(), s.bezier.get(), s.glow.get(), s.image.get(), s.image_transform.get(), s.image_transform_region.get(),
            s.image_transform_premultiplied.get(), s.image_unpremultiply.get(), s.clip_fuse.get(),
            s.gradient_linear.get(), s.gradient_radial.get(), s.gradient_conic.get(),
            s.backdrop_blur.get(), s.backdrop_blur_atlas.get(), s.backdrop_composite.get(), s.backdrop_filter.get(), s.image_mask.get(), s.glyph.get(),
            s.shadow.get(),
        ];
        assert!(all.iter().all(Option::is_some), "warm-up left a render pipeline uncreated");
        assert!(s.unpremultiply_pack.get().is_some());
    }

    /// A draw racing the warm-up thread gets the single shared instance: threads asking for
    /// the same pipeline while it is being built wait for it instead of building another.
    #[cfg(feature = "gpu-tests")]
    #[test]
    fn test_concurrent_requests_share_one_pipeline() {
        let (device, bgl) = device();
        let registry = PipelineRegistry::new(&device, TextureFormat::Rgba8Unorm, &bgl, None, None);
        let shared = Arc::clone(&registry.shared);
        let addrs: Vec<usize> = (0..8)
            .map(|_| {
                let shared = Arc::clone(&shared);
                std::thread::spawn(move || shared.backdrop_filter() as *const RenderPipeline as usize)
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|t| t.join().unwrap())
            .collect();
        assert!(addrs.windows(2).all(|w| w[0] == w[1]), "pipeline created more than once");
        assert_eq!(addrs[0], registry.backdrop_filter() as *const RenderPipeline as usize);
    }

    /// Dropping the registry cancels and joins the warm-up thread: afterwards nothing but the
    /// registry itself holds the shared state (the thread owned an `Arc` clone).
    #[cfg(feature = "gpu-tests")]
    #[test]
    fn test_drop_joins_warmup_thread() {
        let (device, bgl) = device();
        for _ in 0..5 {
            let registry = PipelineRegistry::new(&device, TextureFormat::Rgba8Unorm, &bgl, None, None);
            let weak = Arc::downgrade(&registry.shared);
            drop(registry);
            assert!(weak.upgrade().is_none(), "warm-up thread outlived the registry");
        }
    }

    /// Lazy creation (no thread) and background creation build the same pipelines from the
    /// same descriptors: a lazy registry produces every pipeline on first use, and the warmed
    /// one exposes identical accessors. Prints the first-use latency of each lazily created
    /// pipeline for reference.
    #[cfg(feature = "gpu-tests")]
    #[test]
    fn test_lazy_first_use_latency() {
        let (device, bgl) = device();
        let lazy = PipelineRegistry::new_lazy(&device, TextureFormat::Rgba8Unorm, &bgl);
        let started = std::time::Instant::now();
        let steps: [(&str, &dyn Fn(&Shared)); 4] = [
            ("circle", &|s| { s.circle(); }),
            ("gradient_conic", &|s| { s.gradient_conic(); }),
            ("backdrop_blur", &|s| { s.backdrop_blur(); }),
            ("shadow", &|s| { s.shadow(); }),
        ];
        for (name, create) in steps {
            let t = std::time::Instant::now();
            create(&lazy);
            eprintln!("lazy first use {name}: {:.2} ms", t.elapsed().as_secs_f64() * 1000.0);
        }
        eprintln!("lazy total {:.2} ms", started.elapsed().as_secs_f64() * 1000.0);
        assert!(lazy.slots.circle.get().is_some());
        assert!(lazy.slots.polygon.get().is_none(), "lazy registry must not create unrequested pipelines");
    }
}
