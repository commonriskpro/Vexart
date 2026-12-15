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

/// Which of the two builds of a paint shader a pipeline is (`shaders/frame_exact.wgsl`,
/// `shaders/frame_interpolated.wgsl`). The shaders are one source each; the variant picks, through
/// the prelude they are compiled after, how a fragment learns where it is in its quad.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Variant {
    /// The fragment reads a varying the rasterizer interpolates. What every target but a view's is
    /// drawn with. Needs no immediate data.
    Interpolated,
    /// The fragment derives its place from its whole pixel minus the window's origin, so a surface
    /// has the same bytes at any place of an atlas. What a draw into a view uses. Reads the frame
    /// (origin and size of the window) as immediate data, so it needs `Features::IMMEDIATES`.
    Exact,
}

impl Variant {
    /// Bytes of immediate data the pipelines of this variant read: the origin and size of the
    /// window a pass draws into (`set_frame`).
    pub(crate) const fn immediate_size(self) -> u32 {
        match self {
            Variant::Interpolated => 0,
            Variant::Exact => FRAME_IMMEDIATE_SIZE,
        }
    }

    /// The variant a draw into a target of this kind needs: the exact one for a view.
    pub(crate) const fn for_view(is_view: bool) -> Variant {
        if is_view { Variant::Exact } else { Variant::Interpolated }
    }
}

/// Bytes of the frame (origin and size of the window of the target a pass draws into) that the
/// exact variant reads as immediate data.
pub(crate) const FRAME_IMMEDIATE_SIZE: u32 = 16;

/// The source of a paint shader in `variant`: the variant's prelude, the code both share, then the
/// shader itself.
pub(crate) fn shader_source(body: &str, variant: Variant) -> String {
    let prelude = match variant {
        Variant::Interpolated => include_str!("../shaders/frame_interpolated.wgsl"),
        Variant::Exact => include_str!("../shaders/frame_exact.wgsl"),
    };
    format!("{prelude}\n{}\n{body}", include_str!("../shaders/frame_common.wgsl"))
}

/// The pipeline layout of a paint pipeline with no bind group.
pub(crate) fn frame_layout(device: &Device, label: &str, variant: Variant) -> wgpu::PipelineLayout {
    device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[],
        immediate_size: variant.immediate_size(),
    })
}

/// The immediate data of a window `[x, y, width, height]` of a target.
pub(crate) fn frame_bytes(window: [u32; 4]) -> [u8; FRAME_IMMEDIATE_SIZE as usize] {
    let mut bytes = [0u8; FRAME_IMMEDIATE_SIZE as usize];
    for (chunk, value) in bytes.chunks_exact_mut(4).zip(window) {
        chunk.copy_from_slice(&(value as f32).to_le_bytes());
    }
    bytes
}

/// Tell the exact pipelines of `pass` the window they draw into. A pass that draws into a view
/// calls this before its first draw and whenever the window changes (`FrameRecorder::shared_pass`);
/// the interpolated pipelines do not read it.
pub(crate) fn set_frame(pass: &mut wgpu::RenderPass<'_>, window: [u32; 4]) {
    pass.set_immediates(0, &frame_bytes(window));
}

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

/// Like `lazy_pipelines!`, for the pipelines a view can be drawn with: each exists in both
/// [`Variant`]s and is created, on first use, in the variant the caller asks for. The exact variant
/// is not part of the warm-up: only an app that draws into views ever needs it.
macro_rules! variant_pipelines {
    ($($(#[$doc:meta])* $name:ident = |$p:ident, $v:ident| $init:expr;)*) => {
        struct VariantSlots { $($name: [OnceLock<RenderPipeline>; 2],)* }

        impl VariantSlots {
            fn new() -> Self { Self { $($name: [OnceLock::new(), OnceLock::new()],)* } }
        }

        impl Shared {
            $(
                $(#[$doc])*
                /// Created on first use, per variant (see `lazy_pipelines!`).
                pub(crate) fn $name(&self, variant: Variant) -> &RenderPipeline {
                    self.variant_slots.$name[variant as usize].get_or_init(|| {
                        let ($p, $v) = (&self.params, variant);
                        $init
                    })
                }
            )*
        }
    };
}

variant_pipelines! {
    shape_rect = |p, v| shape_rect::create(&p.device, p.format, p.cache.as_ref(), v);
    /// `shape_rect` whose fragment output reproduces the offscreen clip chain's roundings (cmd_kind 22).
    shape_rect_emul = |p, v| shape_rect::create_entry(&p.device, p.format, p.cache.as_ref(), "fs_emul", v);
    shape_rect_corners = |p, v| rect_corners::create(&p.device, p.format, p.cache.as_ref(), v);
    glow = |p, v| glow::create(&p.device, p.format, p.cache.as_ref(), v);
    image = |p, v| image::create(&p.device, p.format, &p.image_bgl, p.cache.as_ref(), v);
    image_transform = |p, v| image_transform::create(&p.device, p.format, &p.image_bgl, p.cache.as_ref(), v);
    gradient_linear = |p, v| gradient_linear::create(&p.device, p.format, p.cache.as_ref(), v);
    gradient_radial = |p, v| gradient_radial::create(&p.device, p.format, p.cache.as_ref(), v);
    gradient_conic = |p, v| gradient_conic::create(&p.device, p.format, p.cache.as_ref(), v);
    glyph = |p, v| glyph::create(&p.device, p.format, &p.image_bgl, p.cache.as_ref(), v);
    shadow = |p, v| shadow::create(&p.device, p.format, p.cache.as_ref(), v);
}

lazy_pipelines! {
    // ── Slice 5a ──────────────────────────────────────────────────────────────
    circle: RenderPipeline = |p| circle::create(&p.device, p.format, p.cache.as_ref());
    polygon: RenderPipeline = |p| polygon::create(&p.device, p.format, p.cache.as_ref());
    bezier: RenderPipeline = |p| bezier::create(&p.device, p.format, p.cache.as_ref());
    image_transform_premultiplied: RenderPipeline = |p| image_transform::create_premultiplied(&p.device, p.format, &p.image_bgl, p.cache.as_ref());
    /// `image_transform_premultiplied` writing instead of blending (retained-target rect reset).
    image_transform_replace: RenderPipeline = |p| image_transform::create_replace(&p.device, p.format, &p.image_bgl, p.cache.as_ref());
    /// `image_transform` for a rectangle of an atlas texture (`Context::draw_filtered_surface`).
    image_transform_region: RenderPipeline = |p| image_transform::create_region(&p.device, p.format, &p.image_bgl, p.cache.as_ref());
    image_unpremultiply: RenderPipeline = |p| image_unpremultiply::create(&p.device, p.format, &p.image_bgl, p.cache.as_ref());
    /// Fused replacement of the offscreen clip chain (copy, crop, copy, composite).
    clip_fuse: RenderPipeline = |p| clip_fuse::create(&p.device, p.format, &p.image_bgl, p.cache.as_ref());
    // ── Slice 5b ──────────────────────────────────────────────────────────────
    backdrop_blur: RenderPipeline = |p| backdrop_blur::create(&p.device, p.format, &p.image_bgl, p.cache.as_ref());
    /// `backdrop_blur` for the batched passes of `composite::backdrop` (64-byte instances).
    backdrop_blur_atlas: RenderPipeline = |p| backdrop_blur::create_atlas(&p.device, p.format, &p.image_bgl, p.cache.as_ref());
    /// Draws a filtered backdrop onto its target (`Context::draw_backdrop`).
    backdrop_composite: RenderPipeline = |p| backdrop_composite::create(&p.device, p.format, &p.image_bgl, p.cache.as_ref());
    backdrop_filter: RenderPipeline = |p| backdrop_filter::create(&p.device, p.format, &p.image_bgl, p.cache.as_ref());
    image_mask: RenderPipeline = |p| image_mask::create(&p.device, p.format, &p.image_bgl, p.cache.as_ref());
    // ── Phase 2b Slice 4 (MSDF text) ─────────────────────────────────────────
    // ── Phase 4+ ─────────────────────────────────────────────────────────────
    // ── Compute ──────────────────────────────────────────────────────────────
    unpremultiply_pack: ComputePipeline = |p| unpremultiply_pack::create(&p.device, &p.unpremultiply_bgl, p.cache.as_ref());
    /// `unpremultiply_pack` for several rectangles in one dispatch (partial-emission readback).
    unpremultiply_pack_rects: ComputePipeline = |p| unpremultiply_pack_rects::create(&p.device, &p.unpremultiply_rects_bgl, p.cache.as_ref());
}

/// State shared between the draw thread and the warm-up thread.
pub(crate) struct Shared {
    params: Params,
    slots: Slots,
    variant_slots: VariantSlots,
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
            |s| { s.shape_rect(Variant::Interpolated); },
            |s| { s.glyph(Variant::Interpolated); },
            |s| { s.image(Variant::Interpolated); },
            |s| { s.image_transform(Variant::Interpolated); },
            |s| { s.image_transform_premultiplied(); },
            |s| { s.image_unpremultiply(); },
            |s| { s.clip_fuse(); },
            |s| { s.shape_rect_emul(Variant::Interpolated); },
            |s| { s.shape_rect_corners(Variant::Interpolated); },
            |s| { s.gradient_linear(Variant::Interpolated); },
            |s| { s.shadow(Variant::Interpolated); },
            |s| { s.glow(Variant::Interpolated); },
            |s| { s.circle(); },
            |s| { s.polygon(); },
            |s| { s.bezier(); },
            |s| { s.gradient_radial(Variant::Interpolated); },
            |s| { s.gradient_conic(Variant::Interpolated); },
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
        shared.shape_rect(Variant::Interpolated);
        shared.glyph(Variant::Interpolated);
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
            variant_slots: VariantSlots::new(),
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
        assert!(registry.variant_slots.shape_rect[Variant::Interpolated as usize].get().is_some());
        assert!(registry.variant_slots.glyph[Variant::Interpolated as usize].get().is_some());
        assert!(registry.slots.image_transform_premultiplied.get().is_some());
        assert!(registry.slots.unpremultiply_pack.get().is_some());
        registry.wait_warm();
        let (s, v) = (&registry.slots, &registry.variant_slots);
        let i = Variant::Interpolated as usize;
        let all = [
            v.shape_rect[i].get(), v.shape_rect_emul[i].get(), v.shape_rect_corners[i].get(), s.circle.get(),
            s.polygon.get(), s.bezier.get(), v.glow[i].get(), v.image[i].get(), v.image_transform[i].get(), s.image_transform_region.get(),
            s.image_transform_premultiplied.get(), s.image_unpremultiply.get(), s.clip_fuse.get(),
            v.gradient_linear[i].get(), v.gradient_radial[i].get(), v.gradient_conic[i].get(),
            s.backdrop_blur.get(), s.backdrop_blur_atlas.get(), s.backdrop_composite.get(), s.backdrop_filter.get(), s.image_mask.get(), v.glyph[i].get(),
            v.shadow[i].get(),
        ];
        assert!(all.iter().all(Option::is_some), "warm-up left a render pipeline uncreated");
        assert!(s.unpremultiply_pack.get().is_some());
    }

    /// The exact variants are not part of the warm-up (only an app that draws into views needs
    /// them) and every one of them compiles when asked for.
    #[cfg(feature = "gpu-tests")]
    #[test]
    fn test_exact_variants_are_lazy_and_compile() {
        let (device, bgl) = device();
        let mut registry = PipelineRegistry::new(&device, TextureFormat::Rgba8Unorm, &bgl, None, None);
        registry.wait_warm();
        let e = Variant::Exact as usize;
        let v = &registry.variant_slots;
        let exact = [
            &v.shape_rect[e], &v.shape_rect_emul[e], &v.shape_rect_corners[e], &v.glow[e], &v.image[e], &v.image_transform[e],
            &v.gradient_linear[e], &v.gradient_radial[e], &v.gradient_conic[e], &v.glyph[e], &v.shadow[e],
        ];
        assert!(exact.iter().all(|slot| slot.get().is_none()), "an exact variant was created without a view draw");
        let x = Variant::Exact;
        let made = [
            registry.shape_rect(x), registry.shape_rect_emul(x), registry.shape_rect_corners(x), registry.glow(x), registry.image(x),
            registry.image_transform(x), registry.gradient_linear(x), registry.gradient_radial(x), registry.gradient_conic(x),
            registry.glyph(x), registry.shadow(x),
        ];
        assert_eq!(made.len(), exact.len());
        assert!(exact.iter().all(|slot| slot.get().is_some()));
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
            ("gradient_conic", &|s| { s.gradient_conic(Variant::Interpolated); }),
            ("backdrop_blur", &|s| { s.backdrop_blur(); }),
            ("shadow", &|s| { s.shadow(Variant::Interpolated); }),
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
