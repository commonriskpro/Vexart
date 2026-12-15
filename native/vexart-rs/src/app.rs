//! The frame loop: queued changes -> tree -> layout -> command buffer -> GPU -> Kitty.
//!
//! Nothing runs unless something is dirty. A frame with no change returns `None` without
//! touching the GPU or the terminal.

use crate::events::Input;
use crate::input::{MouseCoords, Parser};
use crate::pacing::FramePacing;
use crate::paint::{Op, PaintScratch};
use crate::surfaces::{view_size, Atlas, Cell, SurfaceBatches};
use crate::reactive::{self, create_root, Pending, RootHandle};
use crate::style::*;
use crate::tree::{Change, Node, NodeId, Tree};
use crate::ui::El;
use std::rc::Rc;
use std::time::Instant;
use taffy::AvailableSpace;
use vexart_core::{
    BackdropFilter, BackdropSetId, Color, Context, ContextConfig, CornerRadii, Gpu, ImageQuad, LayerQuad, LoadMode, Output, PartialEmit,
    NativePresentationStats, PixelRect, Radii, Recomposed, Result, RoundedMask, ShmHandle, Sink, SurfaceFilter, TargetId, TransportMode,
};

/// What `draw` returns to when a surface closes.
struct Parent {
    target: TargetId,
    scissor: Option<[u32; 4]>,
    size: (u32, u32),
}

/// Where `draw` is: the target being drawn on, its scissor, and the enclosing surfaces.
struct DrawRun {
    target: TargetId,
    scissor: Option<[u32; 4]>,
    size: (u32, u32),
    /// The parents of the open surfaces: target, its scissor and size.
    stack: Vec<Parent>,
    /// Surfaces already composited, kept alive until their parent's pass is submitted.
    deferred: Vec<TargetId>,
    /// Processed (filtered / masked) images the parent's open pass still samples; they go back
    /// to the pool once that pass is submitted, or a later copy would overwrite them first.
    images: Vec<vexart_core::ImageId>,
    /// The capture of each backdrop group of the frame (by group number), once its first box was
    /// reached and until its last was drawn.
    sets: Vec<Option<BackdropSetId>>,
    /// The filtered images of each group of surfaces (by group number) once the group was drawn
    /// and filtered, until its last surface was composited.
    surface_sets: Vec<Option<BackdropSetId>>,
    /// The surfaces of the group being filtered.
    kids: Vec<SurfaceFilter>,
    glyphs: u32,
}

/// The vectors of a `DrawRun`, kept by the app between frames.
#[derive(Default)]
struct DrawSpare {
    stack: Vec<Parent>,
    deferred: Vec<TargetId>,
    images: Vec<vexart_core::ImageId>,
    sets: Vec<Option<BackdropSetId>>,
    surface_sets: Vec<Option<BackdropSetId>>,
    kids: Vec<SurfaceFilter>,
}

/// Where Kitty bytes go.
pub enum Presentation {
    /// To the process's stdout.
    Stdout,
    /// Nowhere (frames are still read back and encoded).
    Discard,
    /// Kitty bytes go to this sink.
    Writer(Sink),
}

/// Construction options of an `App`.
pub struct AppConfig {
    /// Target size in pixels.
    pub width: u32,
    /// Target height in pixels.
    pub height: u32,
    /// How frames reach the terminal (SHM ring or direct payload).
    pub transport: TransportMode,
    /// Where the encoded frames are written.
    pub presentation: Presentation,
    /// GPU memory budget in bytes for retained resources.
    pub budget_bytes: u64,
    /// Color the frame is cleared to before drawing.
    pub clear: Color,
    /// Kitty graphics image id the frame is transmitted under.
    pub kitty_image_id: u32,
    /// `Gpu::Lazy` builds no device until something is drawn: input, focus, layout and tree
    /// logic run without an adapter (headless tests).
    pub gpu: Gpu,
    /// Pixels one wheel tick scrolls: the terminal's cell height, like the TypeScript engine
    /// (the run loop sets the real one; 16 until then).
    pub wheel_step: f32,
    /// Most lines (of `wheel_step` pixels) the wheel may scroll between two frames, like the
    /// TypeScript engine's `scrollSpeed`; `None` accumulates every tick.
    pub scroll_speed: Option<f32>,
    /// Partial emission: the frontend works out which pixels changed, recomposes only those
    /// and sends them to the terminal as Kitty animation-frame patches (while at most half of
    /// the screen changed; past that the frame goes out whole, and costs what a whole frame
    /// costs); a frame where nothing changed sends nothing. `None` presents every frame whole.
    /// The terminal must confirm support first (see [`PartialEmit`]), and until it does,
    /// frames stay whole.
    ///
    /// `AppConfig::default()` is `None`, deliberately: it is a pure value for headless tests and
    /// embedders with a `Writer`/`Discard` sink, which have no terminal to answer the probe and
    /// must not be sent probe bytes. [`AppConfig::from_env`], what an application that draws to
    /// a real terminal starts from, turns the mode ON (behind the probe) unless
    /// `VEXART_PARTIAL_EMIT=0|false|off`.
    pub partial_emit: Option<PartialEmit>,
    /// Present every frame whole, whatever `partial_emit` says (the TypeScript compositor's
    /// `fullFramesOnly`): inside tmux the frame goes out through the placeholder path and no
    /// image the terminal holds is patched in place. [`AppConfig::from_env`] sets it from the
    /// environment; the framework sets it from the terminal capabilities. `false` by default.
    pub full_frames_only: bool,
    /// How the run loop paces the frames of an app that stays dirty (default: capped at 60 fps).
    /// Only [`runtime::run`](crate::runtime::run) and
    /// [`runtime::run_headless`](crate::runtime::run_headless) pace; [`App::frame`] runs when
    /// called.
    pub frame_pacing: FramePacing,
}

impl AppConfig {
    /// A configuration for tests and embedders: `width` x `height` pixels, no GPU device until
    /// something is drawn (`Gpu::Lazy`), direct transport and frames discarded. Input, focus,
    /// layout and the tree all work, so an app crate can drive its own view in tests without
    /// a dependency on `vexart-core`.
    ///
    /// ```
    /// use vexart_rs::{boxed, text, App, AppConfig};
    ///
    /// let mut app = App::new(AppConfig::headless(200, 80), || boxed().child(text("hi"))).unwrap();
    /// app.frame().unwrap();
    /// assert!(app.tree().children(app.frame_root()).next().is_some());
    /// ```
    pub fn headless(width: u32, height: u32) -> Self {
        Self { width, height, gpu: Gpu::Lazy, transport: TransportMode::Direct, presentation: Presentation::Discard, ..Self::default() }
    }

    /// The default configuration plus the environment: partial emission is ON, with the
    /// capability probe, unless `VEXART_PARTIAL_EMIT` is `0`, `false` or `off` (`force` skips
    /// the probe), read the way the TypeScript engine's native shim reads it; and never inside
    /// tmux. `AppConfig::default()` never reads the environment and leaves the mode off.
    pub fn from_env() -> Self {
        let full_frames_only = crate::term::in_tmux(&|k| std::env::var(k).ok().filter(|v| !v.is_empty()));
        Self { partial_emit: PartialEmit::from_env(), full_frames_only, ..Self::default() }
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
            transport: TransportMode::Direct,
            presentation: Presentation::Stdout,
            budget_bytes: vexart_core::DEFAULT_BUDGET_BYTES,
            clear: Color::rgba(0, 0, 0, 255),
            kitty_image_id: 1,
            gpu: Gpu::Eager,
            wheel_step: 16.0,
            scroll_speed: None,
            partial_emit: None,
            full_frames_only: false,
            frame_pacing: FramePacing::default(),
        }
    }
}

/// Wall time of the phases of one presented frame, in nanoseconds.
#[derive(Debug, Clone, Copy, Default)]
pub struct FrameTimes {
    /// Applying queued changes and running taffy.
    pub layout_ns: u64,
    /// Tree walk into the command buffer and text runs.
    pub build_ns: u64,
    /// begin_layer, submit, text batch, end_layer: CPU encode + queue submission.
    pub submit_ns: u64,
    /// Readback (waits for the GPU) + Kitty encode + write.
    pub present_ns: u64,
    /// Dirty commands applied this frame.
    pub applied: u32,
    /// Draw batches submitted this frame.
    pub batches: u32,
    /// Draw segments (scissor/z-order boundaries): 1 in the common case.
    pub segments: u32,
    /// Glyphs drawn this frame.
    pub glyphs: u32,
    /// Bytes of the encoded frame payload.
    pub payload_bytes: u64,
    /// How the frame was handled when partial emission is on (`None`: it is off). `Full`: the
    /// frame is whole (damage unknown, past the policy's threshold, or the terminal has not
    /// confirmed patches yet) and was painted straight onto the presented target, as with the
    /// mode off; `Damaged`: painted on the scene target, only the damaged rectangles
    /// recomposed; `Unchanged`: nothing was drawn.
    pub recomposed: Option<Recomposed>,
    /// Pixels in the damage rectangles handed to the engine (`0` when partial emission is off
    /// or the damage was not known and the whole target was redone).
    pub damaged_px: u64,
    /// Allocation calls per phase (layout, build, submit, present); all zero without the
    /// `count-alloc` feature.
    pub allocs: [u32; 4],
}

#[cfg(feature = "count-alloc")]
fn allocs() -> u64 {
    crate::alloc_count::snapshot().0
}
#[cfg(not(feature = "count-alloc"))]
fn allocs() -> u64 {
    0
}

/// A frame whose layout is done and whose painting is still to run (see `App::settle`).
pub(crate) struct Settled {
    layout_ns: u64,
    applied: u32,
    layout_allocs: u32,
}

/// The application: reactive UI tree, layout, input state, GPU context and presentation.
pub struct App {
    pub(crate) core: Context,
    /// This app's component-API state; see `ctx` (the per-app context).
    pub(crate) ctx: Rc<crate::ctx::Ctx>,
    pub(crate) tree: Tree,
    pub(crate) root: Option<RootHandle>,
    scratch: PaintScratch,
    /// Which filtered surfaces of the plan are filtered together.
    batches: SurfaceBatches,
    draw_spare: DrawSpare,
    pending: Vec<Pending>,
    target: Option<TargetId>,
    /// With partial emission: the target the scene is painted on each frame (`target` is then
    /// the retained final target that `Context::recompose` updates and that is emitted).
    scene: Option<TargetId>,
    /// Partial emission is on: frames are painted on `scene`, their damage is tracked and
    /// `target` is recomposed from it.
    partial: bool,
    /// Something outside the tree changed what every node paints (fonts): the next frame's
    /// damage is not known.
    damage_unknown: bool,
    clear: Color,
    width: u32,
    height: u32,
    /// The internal root box sized to the target; the user's scene is its only child.
    frame_root: NodeId,
    transport: TransportMode,
    discard: bool,
    image_id: u32,
    pub(crate) parser: Parser,
    pub(crate) inbuf: Vec<Input>,
    pub(crate) ix: crate::interact::State,
    pub(crate) wheel_step: f32,
    pub(crate) scroll_speed: Option<f32>,
    loader: crate::media::Loader,
    pub(crate) cell: (f32, f32),
    /// The selection the painted highlight was computed for, and whether a layout ran since.
    sel_cache: Option<crate::hooks::TextSelection>,
    sel_stale: bool,
    /// What the engine reported for the most recent presented frame (readback wait, encode, SHM
    /// copy, write).
    last_present: NativePresentationStats,
    frame_pacing: FramePacing,
}

impl App {
    /// Build the context (GPU eager), a full-size target and the scene. `build` runs inside the
    /// reactive root, so the signals and effects it creates live as long as the app.
    pub fn new(config: AppConfig, build: impl FnOnce() -> El) -> Result<App> {
        let discard = matches!(config.presentation, Presentation::Discard);
        let output = match config.presentation {
            Presentation::Stdout => Output::Stdout,
            Presentation::Discard => Output::Discard,
            Presentation::Writer(w) => Output::Writer(w),
        };
        // The last word on the mode, after the environment, the options and `force`: a terminal
        // that cannot take patches never arms them.
        let partial_emit = config.partial_emit.filter(|_| !config.full_frames_only);
        let core = Context::new(ContextConfig {
            budget_bytes: config.budget_bytes,
            transport: config.transport,
            output,
            gpu: config.gpu,
            partial_emit,
        })?;
        let partial = partial_emit.is_some();
        let mut scratch = PaintScratch::default();
        scratch.set_tracking(partial);
        let mut tree = Tree::new();
        let mut scene = None;
        // The context's signals are created in the root, so they are disposed with it. Everything
        // the view and the code below run reads this app's context, not another app's.
        let mut made = None;
        let root = create_root(|| made = Some(crate::ctx::Ctx::new()));
        let ctx = made.expect("create_root runs its closure");
        let entered = crate::ctx::enter(&ctx);
        root.run_in(|| {
            let el = build();
            scene = Some(tree.mount(el));
        });
        let frame_root = tree.create_box(Style {
            dir: Dir::Column,
            width: Dim::Px(config.width as f32),
            height: Dim::Px(config.height as f32),
            ..Style::default()
        });
        if let Some(id) = scene {
            tree.append(frame_root, id);
        }
        tree.set_root(frame_root);
        tree.sync_overlay();
        drop(entered);
        Ok(App {
            core,
            ctx,
            tree,
            root: Some(root),
            scratch,
            batches: SurfaceBatches::default(),
            draw_spare: DrawSpare::default(),
            pending: Vec::new(),
            target: None,
            scene: None,
            partial,
            damage_unknown: true,
            clear: config.clear,
            width: config.width,
            height: config.height,
            frame_root,
            transport: config.transport,
            discard,
            image_id: config.kitty_image_id,
            parser: Parser::new(MouseCoords::Pixels),
            inbuf: Vec::new(),
            ix: Default::default(),
            wheel_step: config.wheel_step,
            sel_cache: None,
            sel_stale: false,
            last_present: NativePresentationStats::default(),
            scroll_speed: config.scroll_speed,
            loader: Default::default(),
            cell: (9.0, 18.0),
            frame_pacing: config.frame_pacing,
        })
    }

    /// Run `f` with the app's reactive root current: signal writes from outside the scene
    /// closure (timers, input handlers) must happen inside it.
    pub fn in_root<T>(&self, f: impl FnOnce() -> T) -> T {
        let _entered = self.enter();
        match &self.root {
            Some(root) => root.run_in(f),
            None => f(),
        }
    }

    /// Make this app's context current until the guard is dropped: the entry points call it so the
    /// free-function component API reads this app's state (see `ctx` (the per-app context)).
    pub(crate) fn enter(&self) -> crate::ctx::Entered {
        crate::ctx::enter(&self.ctx)
    }

    /// Time until this app's earliest timer is due (`None`: no timer).
    pub fn next_timer_in(&self, now: Instant) -> Option<std::time::Duration> {
        let _entered = self.enter();
        crate::timers::next_deadline(now)
    }

    /// Whether a frame has been requested (see [`frames`](crate::frames)): an animation is running
    /// and wants the next frame. The run loop schedules it on the pacing grid.
    pub fn frame_requested(&self) -> bool {
        let _entered = self.enter();
        crate::frames::pending_count() > 0
    }

    /// Run the pending frame requests as if the frame started at `now` (the run loop does it at
    /// every frame start, and so does [`frame`](App::frame)). A test that steps an app by hand
    /// calls it, then [`update`](App::update), to advance animations without waiting.
    pub fn run_frame_callbacks(&mut self, now: Instant) -> usize {
        self.in_root(|| crate::frames::run_pending(now))
    }

    /// The descriptor that becomes readable when one of this app's background tasks finished
    /// (`-1` before the first task).
    pub fn tasks_wake_fd(&self) -> i32 {
        let _entered = self.enter();
        crate::tasks::wake_fd()
    }

    /// Write the queued clipboard and title requests of this app to the terminal.
    pub fn flush_host(&self) {
        let _entered = self.enter();
        crate::host::flush();
    }

    /// Drop the queued clipboard and title requests (an app with no terminal).
    pub fn discard_host(&self) {
        let _entered = self.enter();
        crate::host::take();
    }

    /// The UI tree (read only).
    pub fn tree(&self) -> &Tree {
        &self.tree
    }

    /// Direct tree access (scroll offsets, tests). Property writes from application code
    /// should go through signals instead.
    pub fn tree_mut(&mut self) -> &mut Tree {
        &mut self.tree
    }

    /// The native engine context.
    pub fn core(&mut self) -> &mut Context {
        &mut self.core
    }

    /// Frame size in pixels `(width, height)`.
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Whether presentation uses the SHM ring (a consumer must drain it).
    pub fn uses_shm_ring(&self) -> bool {
        self.transport == TransportMode::Shm && !self.discard
    }

    /// Whether every SHM ring slot has been released by the terminal.
    pub fn shm_ring_drained(&self) -> bool {
        self.core.shm_ring_is_drained()
    }

    /// Drain queued changes and structural operations into the tree (new nodes queue their
    /// own initial values, so this runs until quiet) and lay it out. Returns
    /// `(applied, layout_ran)`.
    pub fn update(&mut self) -> (u32, bool) {
        let _entered = self.enter();
        self.ix.wheel_acc = [0.0; 2];
        let mut applied = 0;
        let mut focus_ops: Vec<crate::reactive::FocusOp> = Vec::new();
        loop {
            reactive::take_pending(&mut self.pending);
            if self.pending.is_empty() {
                break;
            }
            applied += self.pending.len() as u32;
            for p in self.pending.drain(..) {
                match p {
                    Pending::Change(id, change) => {
                        self.tree.apply(id, change);
                    }
                    Pending::Op(op) => self.tree.apply_op(op),
                    Pending::Focus(op) => focus_ops.push(op),
                }
            }
        }
        if !focus_ops.is_empty() {
            // Focus moves run layout (scroll into view) and fire handlers, so they wait until the
            // queue is drained; handlers may queue more changes, which the next update applies.
            for op in focus_ops {
                match op {
                    crate::reactive::FocusOp::Scope(c) => {
                        if let Some(id) = c.get() {
                            self.push_focus_scope(id);
                        }
                    }
                    crate::reactive::FocusOp::Release => self.pop_focus_scope(),
                    crate::reactive::FocusOp::Focus(c) => {
                        if let Some(id) = c.get() {
                            self.set_focus(Some(id));
                        }
                    }
                    crate::reactive::FocusOp::RestoreIfLost(c) => {
                        let lost = self.ix_focus_lost();
                        if let Some(id) = c.get().filter(|&n| lost && self.tree.node(n).is_some()) {
                            self.set_focus(Some(id));
                        }
                    }
                    crate::reactive::FocusOp::Clear => self.set_focus(None),
                    crate::reactive::FocusOp::ScrollTo(c, to) => {
                        if let Some(id) = c.get() {
                            let cur = self.tree.scroll_offset(id);
                            self.tree.scroll_by(id, to[0] - cur[0], to[1] - cur[1]);
                        }
                    }
                    crate::reactive::FocusOp::ScrollBy(c, by) => {
                        if let Some(id) = c.get() {
                            self.tree.scroll_by(id, by[0], by[1]);
                        }
                    }
                    crate::reactive::FocusOp::IntoView(c, pad) => {
                        if let Some(id) = c.get() {
                            self.tree.scroll_into_view_padded(id, pad);
                        }
                    }
                    crate::reactive::FocusOp::FirstIn(c) => {
                        if let Some(id) = c.get().filter(|&n| self.tree.node(n).is_some()) {
                            let mut order = Vec::new();
                            self.tree.focus_order_in(Some(id), &mut order);
                            self.set_focus(order.first().copied());
                        }
                    }
                }
            }
            let (n, ran) = self.update();
            return (applied + n, ran);
        }
        if crate::fonts::take_clear() {
            self.tree.reset_text_measures();
            self.damage_unknown = true;
        }
        self.fix_stale_interaction();
        self.pump_media();
        let core = &mut self.core;
        let ran = self.tree.compute_layout(self.width as f32, self.height as f32, &mut |node, families, known, avail| {
            measure_text(core, node, families, known, avail)
        });
        let mut ran = ran;
        // Portals: place against anchors; a move needs one more layout (twice at most).
        for _ in 0..2 {
            if !self.tree.place_portals([self.width as f32, self.height as f32]) {
                break;
            }
            ran |= self.tree.compute_layout(self.width as f32, self.height as f32, &mut |node, families, known, avail| {
                measure_text(core, node, families, known, avail)
            });
        }
        if ran {
            self.sel_stale = true;
            self.tree.update_reach();
            self.tree.resolve_ellipsis(&mut |node, families, text, wrap| text_extent(core, node, families, text, wrap));
        }
        (applied, ran)
    }

    /// The read end of the image decoder's wake pipe (`-1` before any image was requested): the
    /// run loop polls it so a finished decode wakes it up.
    pub fn media_fd(&self) -> i32 {
        self.loader.wake_fd()
    }

    /// Whether an image decode is outstanding.
    pub fn media_busy(&self) -> bool {
        self.loader.busy()
    }

    /// Block up to `ms` milliseconds until every requested decode has landed (tests, headless
    /// renders); returns whether nothing is outstanding.
    pub fn wait_media(&mut self, ms: u64) -> bool {
        let _entered = self.enter();
        let deadline = Instant::now() + std::time::Duration::from_millis(ms);
        self.pump_media();
        while self.loader.busy() {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            match self.loader.wait(left.as_millis() as u64) {
                Some(done) => self.finish_decode(done),
                None => return false,
            }
        }
        self.update();
        true
    }

    /// Show the frame of every animated image that is due at `now`.
    fn advance_animations(&mut self, now: Instant) {
        if self.loader.anims.is_empty() {
            return;
        }
        let mut changed: Vec<(String, Option<vexart_core::ImageId>)> = Vec::new();
        for (src, anim) in &mut self.loader.anims {
            let (frame, _) = anim.at(now);
            if frame != anim.shown {
                anim.shown = frame;
                changed.push((src.clone(), anim.ids[frame]));
            }
        }
        for (src, tex) in changed {
            if let Some(e) = self.loader.cache.get_mut(&src) {
                e.id = tex;
            }
            self.tree.show_image_frame(&src, tex);
        }
    }

    /// Time until an animated image next changes frame (`None` when nothing animates): the run
    /// loop sleeps no longer than this.
    pub fn next_animation_in(&self, now: Instant) -> Option<std::time::Duration> {
        self.loader.anims.values().map(|a| a.at(now).1).min()
    }

    /// The frame of the animated image `node` shows now (`None` for a still image or a node
    /// that is not an image).
    pub fn image_frame(&self, node: NodeId) -> Option<usize> {
        let src = self.tree.image_src(node)?;
        self.loader.anims.get(&src).map(|a| a.shown)
    }

    /// Run the animations as if it were `now` (the run loop does it every frame; a test can
    /// pass a later instant instead of sleeping).
    pub fn advance_animations_to(&mut self, now: Instant) {
        let _entered = self.enter();
        self.advance_animations(now);
    }

    /// Start requested loads, land finished decodes, upload canvas pixels, free textures.
    fn pump_media(&mut self) {
        self.advance_animations(Instant::now());
        self.loader.drain_wake();
        for idx in std::mem::take(&mut self.tree.image_requests) {
            let Some(id) = self.tree.live_slot(idx) else { continue };
            let Some(src) = self.tree.image_src(id) else { continue };
            if let Some(e) = self.loader.cache.get(&src) {
                let (size, tex) = (e.size, e.id);
                self.tree.image_loaded(id, Some(size), tex);
                continue;
            }
            let list = self.loader.waiting.entry(src.clone()).or_default();
            list.push(id);
            if list.len() == 1 {
                self.loader.request(&src);
            }
        }
        while let Some(done) = self.loader.poll() {
            self.finish_decode(done);
        }
        for idx in std::mem::take(&mut self.tree.canvas_dirty) {
            let Some(id) = self.tree.live_slot(idx) else { continue };
            let Some((pixels, size, old)) = self.tree.canvas_take(id) else { continue };
            if let Some(old) = old {
                let _ = self.core.release_image(old);
            }
            let tex = self.core.register_image(&pixels, size[0], size[1]).ok();
            self.tree.canvas_uploaded(id, tex);
        }
        for r in std::mem::take(&mut self.tree.image_releases) {
            match r {
                crate::media::Release::Src(src) => {
                    let cached = self.loader.cache.remove(&src);
                    match self.loader.anims.remove(&src) {
                        // Every frame of an animation has its own texture.
                        Some(anim) => anim.ids.into_iter().flatten().for_each(|t| {
                            let _ = self.core.release_image(t);
                        }),
                        None => {
                            if let Some(t) = cached.and_then(|e| e.id) {
                                let _ = self.core.release_image(t);
                            }
                        }
                    }
                }
                crate::media::Release::Id(t) => {
                    let _ = self.core.release_image(t);
                }
            }
        }
    }

    fn finish_decode(&mut self, (src, result): crate::media::Done) {
        let nodes = self.loader.waiting.remove(&src).unwrap_or_default();
        // Nodes may have left or changed `src` while it decoded; the cache entry is kept only
        // while somebody uses the file.
        let decoded = result.ok();
        let frames = decoded.as_ref().map_or(0, crate::media::playable);
        let mut textures: Vec<Option<vexart_core::ImageId>> = Vec::new();
        if let Some(d) = &decoded {
            for f in d.frames.iter().take(frames) {
                textures.push(self.core.register_image(&f.rgba, d.w, d.h).ok());
            }
        }
        let size_tex = decoded.as_ref().map(|d| ([d.w, d.h], textures.first().copied().flatten()));
        let used = nodes.iter().any(|&n| self.tree.image_src(n).as_deref() == Some(src.as_str()));
        if let (Some((size, tex)), true) = (size_tex, used) {
            self.loader.cache.insert(src.clone(), crate::media::Entry { id: tex, size, users: 0 });
            if let (Some(d), true) = (&decoded, frames > 1) {
                self.loader.anims.insert(src.clone(), crate::media::start_animation(textures, d, Instant::now()));
            }
        } else {
            for t in textures.into_iter().flatten() {
                let _ = self.core.release_image(t);
            }
        }
        for n in nodes {
            if self.tree.image_src(n).as_deref() != Some(src.as_str()) {
                continue;
            }
            match size_tex {
                Some((size, tex)) => self.tree.image_loaded(n, Some(size), tex),
                None => self.tree.image_loaded(n, None, None),
            }
        }
    }

    fn ensure_target(&mut self) -> Result<TargetId> {
        if let Some(t) = self.target {
            return Ok(t);
        }
        let t = self.core.create_target(self.width, self.height)?;
        self.target = Some(t);
        Ok(t)
    }

    /// The target the scene is painted on when it is not painted straight onto the presented
    /// one: with partial emission the separate scene target, created by the first frame that
    /// is patched (a scene whose frames are all whole never allocates it), otherwise the
    /// presented target itself.
    fn paint_target(&mut self) -> Result<TargetId> {
        if !self.partial {
            return self.ensure_target();
        }
        if let Some(t) = self.scene {
            return Ok(t);
        }
        let t = self.core.create_target(self.width, self.height)?;
        self.scene = Some(t);
        Ok(t)
    }

    /// Draw the built segments onto `main` (no presentation).
    fn draw(&mut self, main: TargetId) -> Result<u32> {
        self.core.begin_layer(main, LoadMode::Clear(self.clear))?;
        self.batches.build(self.scratch.segments().iter().map(|s| s.op));
        // The bookkeeping vectors live in the app between frames: a frame without surfaces
        // allocates none of them.
        let mut spare = std::mem::take(&mut self.draw_spare);
        let mut run = DrawRun {
            target: main,
            scissor: None,
            size: (self.width, self.height),
            stack: std::mem::take(&mut spare.stack),
            deferred: std::mem::take(&mut spare.deferred),
            images: std::mem::take(&mut spare.images),
            sets: std::mem::take(&mut spare.sets),
            surface_sets: std::mem::take(&mut spare.surface_sets),
            kids: std::mem::take(&mut spare.kids),
            glyphs: 0,
        };
        let result = self.draw_range(0..self.scratch.segments().len(), &mut run);
        // Unwind on an error: close every open surface and reset the scissors.
        self.unwind(&mut run, 0);
        if run.scissor.is_some() {
            let _ = self.core.reset_scissor(run.target);
        }
        let ended = if result.is_ok() { self.core.end_layer(main) } else { Ok(()) };
        // A surface's texture goes back to the pool only now: the encoder of its parent, which
        // samples it, is submitted by the `end_layer` above.
        for t in run.deferred.drain(..) {
            let _ = self.core.destroy_target(t);
        }
        for i in run.images.drain(..) {
            let _ = self.core.remove_image(i);
        }
        // Sets whose boxes or surfaces were not all drawn (an error stopped the frame).
        for set in run.sets.drain(..).flatten().chain(run.surface_sets.drain(..).flatten()) {
            let _ = self.core.release_backdrops(set);
        }
        let glyphs = run.glyphs;
        run.stack.clear();
        run.kids.clear();
        self.draw_spare = DrawSpare { stack: run.stack, deferred: run.deferred, images: run.images, sets: run.sets, surface_sets: run.surface_sets, kids: run.kids };
        result?;
        ended?;
        Ok(glyphs)
    }

    /// Close the surfaces opened since `run.stack` held `depth` entries (an error left them open):
    /// their layers are ended, their targets freed with the frame, and `run` is back on the
    /// surface that was current at `depth`.
    fn unwind(&mut self, run: &mut DrawRun, depth: usize) {
        while run.stack.len() > depth {
            let Some(Parent { target: parent, scissor, size }) = run.stack.pop() else { break };
            let _ = self.core.end_layer(run.target);
            run.deferred.push(run.target);
            run.target = parent;
            run.scissor = scissor;
            run.size = size;
        }
    }

    /// Draw segments `range` onto `run`'s current surface. A surface that is filtered in a group
    /// (see [`SurfaceBatches`]) is not entered where its `Op::Push` stands: its whole group is
    /// drawn and filtered when the first of its surfaces is reached, and each is composited
    /// where its `Op::Pop` stands.
    fn draw_range(&mut self, range: std::ops::Range<usize>, run: &mut DrawRun) -> Result<()> {
        let mut i = range.start;
        while i < range.end {
            if let Some(member) = self.batches.member(i) {
                self.composite_grouped(member, run)?;
                i = member.pop + 1;
                continue;
            }
            self.draw_segment(i, run)?;
            i += 1;
        }
        Ok(())
    }

    /// Draw the surfaces of group `group` and filter them together. The surfaces that hold only plain
    /// draws and pictures ([`view_size`]) are drawn into cells of atlas targets, one render pass per
    /// atlas page (see [`Atlas`]); the others onto targets of their own. Each is drawn from nothing,
    /// so its pixels do not depend on `run`'s surface, nor on its cell or its neighbours, and which of
    /// the two a surface gets depends on the surface alone: the engine draws a view and a target of
    /// its own with shader variants that differ by rounding, so a choice that followed the frame or
    /// the batch would make a surface's pixels change with what is drawn beside it.
    fn filter_group(&mut self, group: usize, run: &mut DrawRun) -> Result<()> {
        let mut kids = std::mem::take(&mut run.kids);
        kids.clear();
        let pushes: Vec<usize> = self.batches.group(group).to_vec();
        let sizes: Vec<Option<(u32, u32)>> = pushes
            .iter()
            .map(|&push| {
                let member = self.batches.member(push)?;
                let segments = self.scratch.segments();
                view_size(segments[push].op, segments[push + 1..member.pop].iter().map(|s| s.op))
            })
            .collect();
        // The larger side of the main target bounds a page, so an atlas is not bigger than the frame.
        let Atlas { cells, pages } = Atlas::pack(&sizes, self.width.max(self.height));
        let mut result = Ok(());
        let mut targets: Vec<Option<TargetId>> = vec![None; pushes.len()];
        let mut standalone: Vec<TargetId> = Vec::new();
        // Surfaces that need a target of their own first: a page's pass stays one pass.
        for (k, &push) in pushes.iter().enumerate() {
            if cells[k].is_some() {
                continue;
            }
            let Some(member) = self.batches.member(push) else { continue };
            match self.draw_surface(push, member.pop, run) {
                Ok(target) => {
                    targets[k] = Some(target);
                    standalone.push(target);
                }
                Err(e) => {
                    result = Err(e);
                    break;
                }
            }
        }
        let mut atlases: Vec<TargetId> = Vec::new();
        let mut views: Vec<TargetId> = Vec::new();
        for (page, &(pw, ph)) in pages.iter().enumerate() {
            if result.is_err() {
                break;
            }
            result = self.draw_page(page, (pw, ph), (&pushes, &cells), run, (&mut atlases, &mut views, &mut targets));
        }
        if result.is_ok() {
            for (k, &push) in pushes.iter().enumerate() {
                let Some(member) = self.batches.member(push) else { continue };
                let Op::Pop { filter: Some(filter), .. } = self.scratch.segments()[member.pop].op else { continue };
                if let Some(target) = targets[k] {
                    kids.push(SurfaceFilter { target, filter });
                }
            }
        }
        let set = match result {
            Ok(()) => self.core.filter_surfaces(&kids),
            Err(e) => Err(e),
        };
        // The batch read the surfaces whole: their textures are free again.
        for view in views {
            let _ = self.core.destroy_target(view);
        }
        for target in atlases.into_iter().chain(standalone) {
            if set.is_ok() {
                let _ = self.core.destroy_target(target);
            } else {
                run.deferred.push(target);
            }
        }
        kids.clear();
        run.kids = kids;
        if run.surface_sets.len() <= group {
            run.surface_sets.resize(group + 1, None);
        }
        run.surface_sets[group] = Some(set?);
        Ok(())
    }

    /// Draw the surfaces of atlas page `page` (of `extent` pixels) into their cells, in one render
    /// pass. The atlas is pushed on `atlases` and each view on `views` as it is made (the caller frees
    /// them whatever happens here), and a view is also the `targets` entry of its surface.
    fn draw_page(
        &mut self,
        page: usize,
        extent: (u32, u32),
        (pushes, cells): (&[usize], &[Option<Cell>]),
        run: &mut DrawRun,
        (atlases, views, targets): (&mut Vec<TargetId>, &mut Vec<TargetId>, &mut [Option<TargetId>]),
    ) -> Result<()> {
        let atlas = self.core.create_target(extent.0, extent.1)?;
        atlases.push(atlas);
        self.core.begin_layer(atlas, LoadMode::Clear(Color::TRANSPARENT))?;
        let mut drawn = Ok(());
        for (k, &push) in pushes.iter().enumerate() {
            let Some(Cell { page: cell_page, rect: [cx, cy, w, h] }) = cells[k] else { continue };
            if cell_page != page {
                continue;
            }
            let Some(member) = self.batches.member(push) else { continue };
            drawn = self.core.create_target_view(atlas, cx, cy, w, h).and_then(|view| {
                views.push(view);
                targets[k] = Some(view);
                let outer = (run.target, run.scissor, run.size);
                (run.target, run.scissor, run.size) = (view, None, (w, h));
                let drawn = self.draw_range(push + 1..member.pop, run);
                (run.target, run.scissor, run.size) = outer;
                drawn
            });
            if drawn.is_err() {
                break;
            }
        }
        let ended = self.core.end_layer(atlas);
        drawn.and(ended)
    }

    /// Draw segments `push + 1..pop` (the content of the surface opened at `push`) onto a target
    /// of its own and finish it. Returns the target; on an error it is freed with the frame.
    fn draw_surface(&mut self, push: usize, pop: usize, run: &mut DrawRun) -> Result<TargetId> {
        let Op::Push { w, h } = self.scratch.segments()[push].op else { return Err(vexart_core::Error::InvalidArg("a surface does not start at a push".into())) };
        let child = self.core.create_target(w, h)?;
        if let Err(e) = self.core.begin_layer(child, LoadMode::Clear(Color::TRANSPARENT)) {
            run.deferred.push(child);
            return Err(e);
        }
        let outer = (run.target, run.scissor, run.size);
        let depth = run.stack.len();
        (run.target, run.scissor, run.size) = (child, None, (w, h));
        let drawn = self.draw_range(push + 1..pop, run);
        self.unwind(run, depth);
        let ended = self.core.end_layer(child);
        (run.target, run.scissor, run.size) = outer;
        match drawn.and(ended) {
            Ok(()) => Ok(child),
            Err(e) => {
                run.deferred.push(child);
                Err(e)
            }
        }
    }

    /// Composite the grouped surface `member` into the current surface at its `Op::Pop`: its
    /// filtered image, as the quad the pop describes. The first surface of a group to be reached
    /// draws and filters the whole group; the last one frees the group's textures.
    fn composite_grouped(&mut self, member: crate::surfaces::Member, run: &mut DrawRun) -> Result<()> {
        let needs_set = run.surface_sets.get(member.group).is_none_or(Option::is_none);
        if needs_set {
            self.filter_group(member.group, run)?;
        }
        let Some(set) = run.surface_sets[member.group] else { return Err(vexart_core::Error::InvalidArg("a surface group was not filtered".into())) };
        let seg = &self.scratch.segments()[member.pop];
        let (Op::Pop { corners, radii, opacity, .. }, scissor) = (seg.op, seg.scissor) else { return Err(vexart_core::Error::InvalidArg("a surface does not end at a pop".into())) };
        self.set_scissor_to(run, scissor)?;
        // The quad is in clip space of the parent, vertices ordered TL, TR, BL, BR.
        let (pw, ph) = (run.size.0 as f32, run.size.1 as f32);
        let ndc = |p: [f32; 2]| [p[0] / pw * 2.0 - 1.0, 1.0 - p[1] / ph * 2.0];
        let quad = ImageQuad { corners: [ndc(corners[0]), ndc(corners[1]), ndc(corners[3]), ndc(corners[2])], opacity, fit: [0.0; 2], radius: radii[0] };
        let drawn = self.core.draw_filtered_surface(run.target, set, member.index, &quad);
        // The last surface of the group: the layer keeps the textures until it is submitted.
        if member.index + 1 == self.batches.group(member.group).len() {
            run.surface_sets[member.group] = None;
            self.core.release_backdrops(set)?;
        }
        drawn
    }

    fn set_scissor_to(&mut self, run: &mut DrawRun, want: Option<[u32; 4]>) -> Result<()> {
        if run.scissor == want {
            return Ok(());
        }
        match want {
            Some([x, y, w, h]) => self.core.set_scissor(run.target, x, y, w, h)?,
            None => self.core.reset_scissor(run.target)?,
        }
        run.scissor = want;
        Ok(())
    }

    fn draw_segment(&mut self, i: usize, run: &mut DrawRun) -> Result<()> {
        let seg = &self.scratch.segments()[i];
        let (op, scissor) = (seg.op, seg.scissor);
        match op {
            Op::Draw => {
                if seg.commands.is_empty() && seg.texts.is_empty() {
                    return Ok(());
                }
                self.set_scissor_to(run, scissor)?;
                self.core.submit(run.target, &self.scratch.segments()[i].commands)?;
                let runs = self.scratch.runs(i, &self.tree, &mut self.core);
                let drawn = self.core.render_text_batch(run.target, &runs);
                self.scratch.finish_runs(runs);
                run.glyphs += drawn?;
            }
            Op::Push { w, h } => {
                let child = self.core.create_target(w, h)?;
                self.core.begin_layer(child, LoadMode::Clear(Color::TRANSPARENT))?;
                run.stack.push(Parent { target: run.target, scissor: run.scissor, size: run.size });
                run.target = child;
                run.scissor = None;
                run.size = (w, h);
            }
            Op::Pop { corners, radii, filter, opacity } => {
                let child = run.target;
                self.core.end_layer(child)?;
                let size = run.size;
                let Parent { target: parent, scissor: parent_scissor, size: parent_size } = run.stack.pop().expect("balanced surfaces");
                run.size = parent_size;
                run.target = parent;
                run.scissor = parent_scissor;
                self.set_scissor_to(run, scissor)?;
                // The quad is in clip space of the parent, vertices ordered TL, TR, BL, BR.
                let (pw, ph) = (run.size.0 as f32, run.size.1 as f32);
                let ndc = |p: [f32; 2]| [p[0] / pw * 2.0 - 1.0, 1.0 - p[1] / ph * 2.0];
                let uniform = radii.iter().all(|&r| r == radii[0]);
                let quad = ImageQuad {
                    corners: [ndc(corners[0]), ndc(corners[1]), ndc(corners[3]), ndc(corners[2])],
                    opacity,
                    fit: [0.0; 2],
                    radius: if uniform { radii[0] } else { 0.0 },
                };
                let mask = (!uniform).then_some(radii);
                let composited = match (filter, mask) {
                    (None, None) => self.core.update_uniform(parent, child, &quad, Color::TRANSPARENT),
                    (f, m) => self.composite_processed(parent, child, size, &quad, f, m, &mut run.images),
                };
                run.deferred.push(child);
                composited?;
                // Many surfaces in one frame: submit the main pass so their textures can be reused.
                if run.stack.is_empty() && run.deferred.len() >= 8 {
                    self.core.end_layer(parent)?;
                    for t in run.deferred.drain(..) {
                        self.core.destroy_target(t)?;
                    }
                    for i in run.images.drain(..) {
                        self.core.remove_image(i)?;
                    }
                    self.core.begin_layer(parent, LoadMode::Load)?;
                    let scissor = run.scissor.take();
                    self.set_scissor_to(run, scissor)?;
                }
            }
            Op::Backdrop { group, index } => {
                self.set_scissor_to(run, scissor)?;
                self.draw_backdrop(run, group, index)?;
            }
            Op::Image { rect, image, fit, radius, opacity } => {
                self.set_scissor_to(run, scissor)?;
                let (pw, ph) = (run.size.0 as f32, run.size.1 as f32);
                let ndc = |px: f32, py: f32| [px / pw * 2.0 - 1.0, 1.0 - py / ph * 2.0];
                let [x, y, w, h] = rect;
                let quad = ImageQuad {
                    corners: [ndc(x, y), ndc(x + w, y), ndc(x, y + h), ndc(x + w, y + h)],
                    opacity,
                    fit,
                    radius,
                };
                self.core.render_image_transform_layer(run.target, image, &quad, Color::TRANSPARENT)?;
            }
        }
        Ok(())
    }

    /// Composite `child` onto `parent` after running `filter` on its pixels and rounding it with
    /// per-corner `mask` radii (the pipeline's own radius is a single value).
    #[allow(clippy::too_many_arguments)]
    fn composite_processed(&mut self, parent: TargetId, child: TargetId, size: (u32, u32), quad: &ImageQuad, filter: Option<BackdropFilter>, mask: Option<[f32; 4]>, keep: &mut Vec<vexart_core::ImageId>) -> Result<()> {
        let image = self.core.copy_region_to_image(child, 0, 0, size.0, size.1)?;
        let mut current = image;
        if let Some(f) = filter {
            // A filter with nothing to apply leaves the image as it is.
            if let Ok(filtered) = self.core.filter_backdrop(current, f) {
                let _ = self.core.remove_image(current);
                current = filtered;
            }
        }
        if let Some(r) = mask {
            let corner = CornerRadii { tl: r[0], tr: r[1], br: r[2], bl: r[3] };
            let masked = self.core.mask_rounded_rect(current, &RoundedMask { radii: Radii::PerCorner(corner), region: None });
            let _ = self.core.remove_image(current);
            current = masked?;
        }
        let drawn = self.core.render_image_transform_layer(parent, current, quad, Color::TRANSPARENT);
        // The parent's pass is still open and samples `current`.
        keep.push(current);
        drawn
    }

    /// Draw box `index` of backdrop group `group`: the pixels behind it, filtered and rounded to
    /// its corners, over the current surface.
    ///
    /// The group's boxes are captured together when its first box is reached (the surface's
    /// pending draws are submitted, one snapshot of it is filtered for all of them) and each box
    /// is then drawn in its own place in paint order, in the surface's open pass. The plan builder
    /// only puts boxes in a group when nothing painted after the first one touches them.
    fn draw_backdrop(&mut self, run: &mut DrawRun, group: u32, index: u32) -> Result<()> {
        let slot = group as usize;
        if run.sets.len() <= slot {
            run.sets.resize(slot + 1, None);
        }
        let set = match run.sets[slot] {
            Some(set) => set,
            None => {
                let set = self.core.capture_backdrops(run.target, self.scratch.backdrop_group(group))?;
                run.sets[slot] = Some(set);
                set
            }
        };
        let drawn = self.core.draw_backdrop(run.target, set, index as usize);
        // The last box of the group: the layer keeps the textures until it is submitted.
        if index as usize + 1 == self.scratch.backdrop_group(group).len() {
            run.sets[slot] = None;
            self.core.release_backdrops(set)?;
        }
        drawn
    }

    /// Run one frame. `None` when nothing was dirty (no GPU or terminal work happened).
    ///
    /// Not paced: the frame runs now. The run loop paces frames around this call (see
    /// [`FramePacing`]); code that drives `frame` itself (tests, benchmarks) decides the rate. The
    /// frame starts by running the pending frame requests (animations, see
    /// [`frames`](crate::frames)) with the current instant, so a caller that calls `frame` in a
    /// loop animates at its own rate.
    pub fn frame(&mut self) -> Result<Option<FrameTimes>> {
        self.run_frame_callbacks(Instant::now());
        match self.settle() {
            None => Ok(None),
            Some(settled) => self.paint_settled(settled).map(Some),
        }
    }

    /// How the run loop paces this app's frames.
    pub fn frame_pacing(&self) -> FramePacing {
        self.frame_pacing
    }

    /// Change how the run loop paces this app's frames; takes effect when the loop is next started.
    pub fn set_frame_pacing(&mut self, pacing: FramePacing) {
        self.frame_pacing = pacing;
    }

    /// The first half of a frame: apply what changed and lay it out. `None` when nothing needs
    /// painting. The run loop settles on every wake and paints only when pacing allows, so it
    /// always knows exactly whether a frame is wanted, whatever made the app dirty (a signal, a
    /// finished image decode, an animated image frame).
    pub(crate) fn settle(&mut self) -> Option<Settled> {
        let _entered = self.enter();
        let t0 = Instant::now();
        let a0 = allocs();
        let (applied, _) = self.update();
        self.sync_selection();
        self.in_root(|| crate::scroll::publish(&self.tree));
        if !self.tree.needs_paint() {
            return None;
        }
        Some(Settled { layout_ns: (Instant::now() - t0).as_nanos() as u64, applied, layout_allocs: (allocs() - a0) as u32 })
    }

    /// The second half of a frame: build, paint and present what `settle` found dirty.
    pub(crate) fn paint_settled(&mut self, settled: Settled) -> Result<FrameTimes> {
        let _entered = self.enter();
        let t1 = Instant::now();
        let a1 = allocs();
        {
            let core = &mut self.core;
            self.scratch.build(&self.tree, self.width as f32, self.height as f32, &mut |node, families, text, wrap| text_extent(core, node, families, text, wrap));
        }
        self.tree.finish_frame();
        let t2 = Instant::now();
        let a2 = allocs();
        let (glyphs, recomposed, damaged_px) = self.paint_frame()?;
        let t3 = Instant::now();
        let a3 = allocs();
        let payload = match self.present() {
            Ok(bytes) => bytes,
            Err(e) => {
                // The target is ahead of the terminal, and the baseline says they agree.
                self.forget_damage();
                return Err(e);
            }
        };
        let t4 = Instant::now();
        let a4 = allocs();
        Ok(FrameTimes {
            layout_ns: settled.layout_ns,
            build_ns: (t2 - t1).as_nanos() as u64,
            submit_ns: (t3 - t2).as_nanos() as u64,
            present_ns: (t4 - t3).as_nanos() as u64,
            applied: settled.applied,
            batches: self.scratch.batch_count() as u32,
            segments: self.scratch.segments().len() as u32,
            glyphs,
            payload_bytes: payload,
            recomposed,
            damaged_px,
            allocs: [settled.layout_allocs, (a2 - a1) as u32, (a3 - a2) as u32, (a4 - a3) as u32],
        })
    }

    /// Paint the built frame. Without partial emission that is `draw` onto the presented
    /// target. With it, the frame's damage decides: nothing changed (nothing is drawn or sent),
    /// the damage is known (the scene is painted whole, and only the damaged rectangles of the
    /// final target are recomposed from it, which is all the terminal is sent), or it is not
    /// known (the final target is recomposed whole).
    ///
    /// Returns `(glyphs, how it was recomposed, pixels of damage handed to the engine)`.
    ///
    /// The footprints of the frame become the baseline the next frame is compared with as soon as
    /// `damage` is asked, before anything is drawn. A frame that fails after that never reached the
    /// terminal, so a baseline describing it would leave the tiles that differ stale: any error
    /// forgets the baseline and the next frame is whole.
    fn paint_frame(&mut self) -> Result<(u32, Option<Recomposed>, u64)> {
        if !self.partial {
            let target = self.ensure_target()?;
            return Ok((self.draw(target)?, None, 0));
        }
        let result = self.paint_partial();
        if result.is_err() {
            self.forget_damage();
        }
        result
    }

    /// The footprint baseline no longer describes what the terminal shows: the next frame is whole.
    fn forget_damage(&mut self) {
        self.scratch.invalidate_damage();
        self.damage_unknown = true;
    }

    fn paint_partial(&mut self) -> Result<(u32, Option<Recomposed>, u64)> {
        let mut damage = self.scratch.damage();
        if std::mem::take(&mut self.damage_unknown) {
            damage = crate::damage::Damage::Full;
        }
        if damage == crate::damage::Damage::Nothing {
            // Every pixel of the target is what the frame would draw: skip the GPU entirely. The
            // final target must already exist, it was recomposed by the frame the damage is
            // relative to.
            if self.target.is_some() {
                return Ok((0, Some(Recomposed::Unchanged), 0));
            }
            damage = crate::damage::Damage::Full;
        }
        let target = self.ensure_target()?;
        // The engine's own rule (armed, retained, patches that cost no more than a whole frame
        // under its cost model) answers before anything is drawn whether this frame can be sent
        // as patches at all.
        let plan = match damage {
            crate::damage::Damage::Rects => self.core.plan_recompose(target, self.scratch.damage_rects()),
            _ => Recomposed::Full,
        };
        match plan {
            Recomposed::Unchanged => Ok((0, Some(Recomposed::Unchanged), 0)),
            // A whole frame: paint it straight onto the presented target, exactly as with partial
            // emission off, and tell the engine the target holds the whole composite. No scene
            // target, no second pass, and the next frame may still be a patch.
            Recomposed::Full => {
                let glyphs = self.draw(target)?;
                self.core.mark_composed(target)?;
                Ok((glyphs, Some(Recomposed::Full), 0))
            }
            // Patches: the scene is painted whole on its own target and only the damaged
            // rectangles of the final target are recomposed from it.
            Recomposed::Damaged => {
                let scene = self.paint_target()?;
                let glyphs = self.draw(scene)?;
                let (w, h) = (self.width, self.height);
                let layers = [LayerQuad::rect(scene, PixelRect::whole(w, h), w, h, 1.0)];
                let rects = self.scratch.damage_rects();
                let px = rects.iter().map(|r| r.area()).sum();
                let recomposed = self.core.recompose(target, &layers, Some(rects))?;
                Ok((glyphs, Some(recomposed), px))
            }
        }
    }

    fn present(&mut self) -> Result<u64> {
        let id = self.image_id;
        let target = self.ensure_target()?;
        let stats = match self.transport {
            TransportMode::Direct => self.core.emit_frame(target, id)?,
            TransportMode::Shm if self.discard => {
                // No consumer will unlink ring slots: use a private segment and release it.
                let (handle, stats): (ShmHandle, _) = self.core.emit_frame_shm_owned(target, id)?;
                self.core.shm_release(handle, true)?;
                stats
            }
            TransportMode::Shm => self.core.emit_frame_shm_ring(target, id)?,
        };
        self.last_present = stats;
        Ok(stats.payload_bytes)
    }

    /// The engine's timing of the most recent presented frame: GPU readback wait
    /// (`readback_us`, which includes waiting for the frame's GPU work), encode and SHM copy
    /// (`encode_us`, `shm_prepare_us`) and the write to the terminal (`write_us`). All zero before
    /// the first frame.
    pub fn last_present_stats(&self) -> NativePresentationStats {
        self.last_present
    }

    /// Resize the target to `width` x `height` pixels: the old target is destroyed (its GPU
    /// memory returns to the pool), the next frame creates the new one and lays out again.
    pub fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        let _entered = self.enter();
        let (width, height) = (width.max(1), height.max(1));
        if (width, height) == (self.width, self.height) {
            return Ok(());
        }
        if let Some(t) = self.target.take() {
            self.core.destroy_target(t)?;
        }
        if let Some(t) = self.scene.take() {
            self.core.destroy_target(t)?;
        }
        self.scratch.invalidate_damage();
        self.width = width;
        self.height = height;
        self.tree.apply(self.frame_root, Change::Width(Dim::Px(width as f32)));
        self.tree.apply(self.frame_root, Change::Height(Dim::Px(height as f32)));
        self.tree.sync_overlay();
        // Repaint even if the scene's own layout does not depend on the size.
        self.tree.mark_all_paint();
        self.publish_dimensions();
        Ok(())
    }

    /// `(decoded images, pending decodes)` for [`crate::debug::ImageCacheStats`].
    pub(crate) fn image_counts(&self) -> (usize, usize) {
        (self.loader.cache.len(), self.loader.waiting.len())
    }

    /// Width and height of `text` in the given font families, on one line (`measureText`).
    pub fn measure_text(&mut self, text: &str, families: &[&str], size: f32, weight: u16, italic: bool) -> (f32, f32) {
        self.core.measure_text(text, families, size, weight, italic)
    }

    /// Tell the `use_terminal_dimensions` signal the frame size in cells and pixels.
    fn publish_dimensions(&self) {
        let (cw, ch) = self.cell;
        let size = crate::hooks::TerminalSize { cols: (self.width as f32 / cw).floor() as u16, rows: (self.height as f32 / ch).floor() as u16, width: self.width, height: self.height };
        self.in_root(|| crate::hooks::set_dimensions(size));
    }

    /// Set the size of a terminal cell in pixels (`cols` and `rows` of the dimensions signal, the
    /// wheel step): the run loop calls it with the real cell size.
    pub fn set_cell_size(&mut self, w: f32, h: f32) {
        self.cell = (w.max(1.0), h.max(1.0));
        self.wheel_step = self.cell.1;
        self.publish_dimensions();
    }

    /// The selection point in the text of `root` (its text nodes, in tree order) nearest to the
    /// frame point `(x, y)`: the node under it (else the nearest one, rows before columns), then
    /// the character on the wrapped line under `y` nearest to `x`. A pointer above a node's
    /// first line or below its last selects its start or end.
    pub(crate) fn selection_point(&mut self, root: NodeId, x: f32, y: f32) -> Option<crate::hooks::TextPoint> {
        let mut nodes = Vec::new();
        self.tree.text_nodes(root, &mut nodes);
        let gap = |lo: f32, len: f32, v: f32| if v < lo { lo - v } else if v > lo + len { v - lo - len } else { 0.0 };
        let node = nodes.iter().copied().filter_map(|n| self.tree.abs_rect(n).map(|r| (n, r))).min_by(|(_, a), (_, b)| {
            let key = |r: &[f32; 4]| (gap(r[1], r[3], y), gap(r[0], r[2], x));
            key(a).partial_cmp(&key(b)).unwrap_or(std::cmp::Ordering::Equal)
        });
        let (node, rect) = node?;
        let total = self.tree.node(node)?.text.chars().count();
        let offset = if y < rect[1] {
            0
        } else if y >= rect[1] + rect[3] {
            total
        } else {
            self.char_at(node, x, y)?
        };
        Some(crate::hooks::TextPoint { node, offset })
    }

    /// Character offset in `node`'s text under the frame point `(x, y)`: the wrapped line `y`
    /// falls on, then the character boundary on it nearest to `x`.
    fn char_at(&mut self, node: NodeId, x: f32, y: f32) -> Option<usize> {
        let lines = node_lines(&mut self.core, &self.tree, node)?;
        let rect = self.tree.abs_rect(node)?;
        let n = self.tree.node(node)?;
        let lh = n.tstyle.line_px();
        let line = (((y - rect[1]) / lh).floor().max(0.0) as usize).min(lines.len().saturating_sub(1));
        let rec = lines.get(line)?;
        let (a, b) = (rec.start_byte as usize, rec.end_byte as usize);
        let slice = n.text.get(a..b)?.trim_end_matches(['\n', '\r']);
        let dx = x - rect[0] - line_offset(&n.tstyle, rect[2], rec.width);
        let ends: Vec<usize> = slice.char_indices().map(|(i, _)| i).skip(1).chain(std::iter::once(slice.len())).collect();
        let count = slice.chars().count();
        let core = &mut self.core;
        let families = &self.tree.families;
        let mut width = |end: usize| text_extent(core, n, families, &slice[..end], None).0;
        // Smallest prefix whose width reaches dx, then the nearer boundary around it.
        let (mut lo, mut hi) = (0usize, count);
        while lo < hi {
            let mid = (lo + hi) / 2;
            if width(ends[mid]) >= dx {
                hi = mid;
            } else {
                lo = mid + 1;
            }
        }
        let inside = if dx <= 0.0 || count == 0 {
            0
        } else if lo >= count {
            count
        } else {
            let end_w = width(ends[lo]);
            let start_w = if lo == 0 { 0.0 } else { width(ends[lo - 1]) };
            if dx - start_w < end_w - dx { lo } else { lo + 1 }
        };
        let before = n.text[..a].chars().count();
        Some(before + inside)
    }

    /// The selection's endpoints in document order, with every text node between them (both
    /// ends included). `None` when there is no selection or an endpoint is gone.
    fn selection_span(&self) -> Option<(crate::hooks::TextPoint, crate::hooks::TextPoint, Vec<NodeId>)> {
        let sel = self.in_root(|| crate::hooks::selection().get_clone_untracked())?;
        let (a, b) = (sel.anchor, sel.head);
        self.tree.node(a.node)?;
        self.tree.node(b.node)?;
        let mut all = Vec::new();
        self.tree.text_nodes(self.frame_root, &mut all);
        let (ia, ib) = (all.iter().position(|&n| n == a.node)?, all.iter().position(|&n| n == b.node)?);
        let (first, last) = if (ia, a.offset) <= (ib, b.offset) { (a, b) } else { (b, a) };
        let (lo, hi) = (ia.min(ib), ia.max(ib));
        Some((first, last, all[lo..=hi].to_vec()))
    }

    /// Recompute the painted highlight of the selection when it, or the layout it sits on, changed.
    fn sync_selection(&mut self) {
        let sel = self.in_root(|| crate::hooks::selection().get_clone_untracked());
        if sel == self.sel_cache && !(self.sel_stale && sel.is_some()) {
            return;
        }
        self.sel_cache = sel;
        self.sel_stale = false;
        let mut hl: std::collections::HashMap<u32, Vec<[f32; 4]>> = std::collections::HashMap::new();
        if let Some((first, last, nodes)) = self.selection_span() {
            for &id in &nodes {
                let Some(node) = self.tree.node(id) else { continue };
                let total = node.text.chars().count();
                let c0 = if id == first.node { first.offset.min(total) } else { 0 };
                let c1 = if id == last.node { last.offset.min(total) } else { total };
                if c0 >= c1 {
                    continue;
                }
                let rects = self.highlight_rects(id, c0, c1);
                if !rects.is_empty() {
                    hl.insert(id.idx, rects);
                }
            }
        }
        if hl != self.tree.sel_hl {
            self.tree.sel_hl = hl;
            self.tree.mark_all_paint();
        }
    }

    /// Rectangles (relative to the node) covering characters `c0..c1` of its text, one per wrapped line.
    fn highlight_rects(&mut self, id: NodeId, c0: usize, c1: usize) -> Vec<[f32; 4]> {
        let Some(lines) = node_lines(&mut self.core, &self.tree, id) else { return Vec::new() };
        let (Some(node), Some(rect)) = (self.tree.node(id), self.tree.abs_rect(id)) else { return Vec::new() };
        let text: &str = &node.text;
        let byte = |c: usize| text.char_indices().nth(c).map_or(text.len(), |(i, _)| i);
        let (b0, b1) = (byte(c0), byte(c1));
        let lh = node.tstyle.line_px();
        let core = &mut self.core;
        let families = &self.tree.families;
        let mut out = Vec::new();
        for (i, rec) in lines.iter().enumerate() {
            let (ls, le) = (rec.start_byte as usize, rec.end_byte as usize);
            let line = text.get(ls..le).map_or("", |l| l.trim_end_matches(['\n', '\r']));
            let le = ls + line.len();
            let (from, to) = (b0.max(ls), b1.min(le));
            if from >= to {
                continue;
            }
            let mut width = |end: usize| if end <= ls { 0.0 } else { text_extent(core, node, families, &text[ls..end], None).0 };
            let (x0, x1) = (width(from), width(to));
            let off = line_offset(&node.tstyle, rect[2], rec.width);
            out.push([off + x0, i as f32 * lh, (x1 - x0).max(0.0), lh]);
        }
        out
    }

    /// The text of the current selection: the selected characters of every text node it spans,
    /// in document order. Text nodes on separate rows are joined with a newline; nodes side by
    /// side on one row are joined directly. A soft wrap inside a node adds nothing.
    pub fn selected_text(&self) -> String {
        let _entered = self.enter();
        let Some((first, last, nodes)) = self.selection_span() else { return String::new() };
        let mut out = String::new();
        let mut prev: Option<[f32; 4]> = None;
        for id in nodes {
            let Some(node) = self.tree.node(id) else { continue };
            let total = node.text.chars().count();
            let c0 = if id == first.node { first.offset.min(total) } else { 0 };
            let c1 = if id == last.node { last.offset.min(total) } else { total };
            if c0 >= c1 {
                continue;
            }
            let rect = self.tree.abs_rect(id).unwrap_or([0.0; 4]);
            if let Some(p) = prev {
                if rect[1] >= p[1] + p[3] - 0.5 {
                    out.push('\n');
                }
            }
            prev = Some(rect);
            out.extend(node.text.chars().skip(c0).take(c1 - c0));
        }
        out
    }

    /// Lay out, paint and read the frame back as RGBA8 without presenting it.
    pub fn render_rgba(&mut self) -> Result<Vec<u8>> {
        let _entered = self.enter();
        self.build_only();
        let target = self.paint_target()?;
        self.draw(target)?;
        let mut pixels = vec![0u8; self.width as usize * self.height as usize * 4];
        self.core.readback_rgba(target, &mut pixels)?;
        Ok(pixels)
    }

    /// The pixels of the target frames are presented from (the retained final target when
    /// partial emission is on), as RGBA8, without drawing anything: what the terminal is
    /// meant to show after the last frame.
    pub fn presented_rgba(&mut self) -> Result<Vec<u8>> {
        let target = self.ensure_target()?;
        let mut pixels = vec![0u8; self.width as usize * self.height as usize * 4];
        self.core.readback_rgba(target, &mut pixels)?;
        Ok(pixels)
    }

    /// Partial emission is on: frames are recomposed and sent by damage (see
    /// [`AppConfig::partial_emit`]), not whole.
    pub fn partial_emission(&self) -> bool {
        self.partial
    }

    /// The draw plan built by the last frame (segments and text items).
    pub fn paint(&self) -> &PaintScratch {
        &self.scratch
    }

    /// Lay out and build the draw segments only (for tests of layout -> commands).
    pub fn build_only(&mut self) {
        self.update();
        {
            let core = &mut self.core;
            self.scratch.build(&self.tree, self.width as f32, self.height as f32, &mut |node, families, text, wrap| text_extent(core, node, families, text, wrap));
        }
        self.tree.finish_frame();
    }

    /// Pixels one wheel tick (and one arrow key) scrolls; the run loop sets the terminal's cell height.
    pub fn set_wheel_step(&mut self, px: f32) {
        self.wheel_step = px.max(1.0);
    }

    /// The node the frame is laid out from (parent of the root element and of portals).
    pub fn frame_root(&self) -> NodeId {
        self.frame_root
    }
}

/// Content size of a text node. The natural (unwrapped) size and the longest-word width come
/// from one engine layout at unlimited width; when the available width is smaller the text
/// is laid out again at that width with the same engine layout that draws it, so measured
/// and rendered lines agree. Results are cached on the node.
pub fn measure_text(
    core: &mut Context,
    node: &mut Node,
    families: &[String],
    known: taffy::Size<Option<f32>>,
    avail: taffy::Size<AvailableSpace>,
) -> taffy::Size<f32> {
    let ts = node.tstyle;
    let lh = ts.line_px();
    let mut names = [""; 8];
    let mut count = 0;
    for f in families[ts.family as usize].split('\0').take(8) {
        names[count] = f;
        count += 1;
    }
    let nowrap = ts.no_wrap();
    let options = ts.layout_options(true);
    if node.tcache.nat_w.is_nan() {
        let m = core
            .layout_measure(&node.text, &names[..count], ts.size, lh, 1.0e6, ts.weight, options, None)
            .unwrap_or_default();
        node.tcache.nat_w = m.total_width.ceil();
        node.tcache.nat_h = m.total_height;
        node.tcache.min_w = if ts.ellipsis {
            0.0
        } else if nowrap {
            node.tcache.nat_w
        } else {
            m.min_content_width.ceil().min(node.tcache.nat_w)
        };
        node.tcache.lim = f32::NAN;
    }
    let (nat_w, nat_h, min_w) = (node.tcache.nat_w, node.tcache.nat_h, node.tcache.min_w);
    let limit = known.width.or(match avail.width {
        AvailableSpace::Definite(w) => Some(w),
        AvailableSpace::MinContent => Some(min_w),
        AvailableSpace::MaxContent => None,
    });
    if ts.ellipsis {
        // Single line that may shrink: as wide as it wants but never wider than what it is given.
        let w = match avail.width {
            AvailableSpace::Definite(a) => nat_w.min(a.max(0.0)),
            AvailableSpace::MinContent => 0.0,
            AvailableSpace::MaxContent => nat_w,
        };
        return taffy::Size { width: known.width.unwrap_or(w), height: known.height.unwrap_or(nat_h) };
    }
    let cap = if ts.max_lines > 0 { f32::from(ts.max_lines) * lh } else { f32::INFINITY };
    let (w, h) = match limit.filter(|&l| !nowrap && l >= 0.0 && nat_w > l + 0.5) {
        Some(limit) => {
            if node.tcache.lim != limit {
                let m = core
                    .layout_measure(&node.text, &names[..count], ts.size, lh, limit, ts.weight, options, None)
                    .unwrap_or_default();
                node.tcache.lim = limit;
                node.tcache.lim_w = m.total_width.ceil().min(limit);
                node.tcache.lim_h = m.total_height;
            }
            (node.tcache.lim_w, node.tcache.lim_h.min(cap))
        }
        None => (nat_w, nat_h.min(cap)),
    };
    taffy::Size { width: known.width.unwrap_or(w), height: known.height.unwrap_or(h) }
}

/// The layout and text queries handlers get through `Event` (see `events::Probe`).
pub(crate) struct TreeProbe<'t, 'c> {
    pub(crate) tree: &'t Tree,
    pub(crate) core: &'c mut Context,
}

impl crate::events::Probe for TreeProbe<'_, '_> {
    fn rect(&self, node: NodeId) -> Option<[f32; 4]> {
        self.tree.abs_rect(node)
    }
    fn char_index(&mut self, row: NodeId, x: f32) -> Option<usize> {
        let core = &mut *self.core;
        self.tree.char_index_in(row, x, &mut |node, families, text, wrap| text_extent(core, node, families, text, wrap))
    }
}

/// Horizontal offset of a laid-out line of width `line` inside a box of width `box_w`, by alignment.
fn line_offset(ts: &crate::style::TextStyle, box_w: f32, line: f32) -> f32 {
    let factor = match ts.align {
        crate::style::TextAlign::Left => 0.0,
        crate::style::TextAlign::Center => 0.5,
        crate::style::TextAlign::Right => 1.0,
    };
    ((box_w - line) * factor).max(0.0)
}

/// The wrapped lines of a text node's content at its current width, as the painter draws them.
fn node_lines(core: &mut Context, tree: &Tree, id: NodeId) -> Option<Vec<vexart_core::LineRecord>> {
    let node = tree.node(id)?;
    let rect = tree.abs_rect(id)?;
    let ts = &node.tstyle;
    let lh = ts.line_px();
    let count = ((rect[3] / lh).round() as usize).max(1);
    let mut names = [""; 8];
    let mut fam = 0;
    for f in tree.families[ts.family as usize].split('\0').take(8) {
        names[fam] = f;
        fam += 1;
    }
    let mut lines = vec![vexart_core::LineRecord::default(); count];
    let limit = if ts.no_wrap() { 1.0e6 } else { rect[2] };
    let m = core.layout_measure(&node.text, &names[..fam], ts.size, lh, limit, ts.weight, ts.layout_options(true), Some(&mut lines)).ok()?;
    lines.truncate((m.line_count as usize).min(count));
    Some(lines)
}

/// `(width, height)` of `text` in the node's font: on one line when `wrap` is `None`, else
/// wrapped at `wrap` pixels.
fn text_extent(core: &mut Context, node: &Node, families: &[String], text: &str, wrap: Option<f32>) -> (f32, f32) {
    let ts = &node.tstyle;
    let mut names = [""; 8];
    let mut count = 0;
    for f in families[ts.family as usize].split('\0').take(8) {
        names[count] = f;
        count += 1;
    }
    let options = ts.layout_options(wrap.is_some());
    core.layout_measure(text, &names[..count], ts.size, ts.line_px(), wrap.unwrap_or(1.0e6), ts.weight, options, None)
        .map_or((0.0, 0.0), |m| (m.total_width.ceil(), m.total_height))
}

impl Drop for App {
    fn drop(&mut self) {
        // Disposing the root runs the cleanups of everything in it (timers, overlays, subscriptions),
        // which reach this app's state through the current context.
        let _entered = crate::ctx::enter(&self.ctx);
        if let Some(root) = self.root.take() {
            root.dispose();
        }
    }
}

#[cfg(all(test, feature = "gpu-tests"))]
mod tests {
    use super::*;
    use crate::reactive::create_signal;
    use crate::{boxed, px, rgba};
    use std::cell::RefCell;

    /// A frame that fails after its footprints became the baseline must not leave that baseline
    /// behind: the next frame repaints whole and the target ends up as a full repaint.
    #[test]
    fn test_failed_frame_does_not_commit_its_damage_baseline() {
        std::thread::spawn(|| {
            let cell = RefCell::new(None);
            let config = AppConfig {
                width: 320,
                height: 192,
                transport: TransportMode::Direct,
                presentation: Presentation::Discard,
                partial_emit: Some(PartialEmit { probe: false, ..PartialEmit::default() }),
                ..AppConfig::default()
            };
            let mut app = App::new(config, || {
                let n = create_signal(0u32);
                *cell.borrow_mut() = Some(n);
                boxed().width(px(320.0)).height(px(192.0)).bg(rgba(0x101820ff)).child(
                    boxed().width(px(40.0)).height(px(40.0)).bg(move || match n.get() { 0 => rgba(0xff0000ff), 1 => rgba(0x0000ffff), _ => rgba(0x00ff00ff) }),
                )
            })
            .expect("adapter");
            let n = cell.borrow().expect("signal");
            assert_eq!(app.frame().expect("first frame").expect("painted").recomposed, Some(Recomposed::Full));
            assert!(app.scene.is_none(), "a whole frame is painted on the presented target: no scene target yet");
            // A patched frame is the first to need the scene target.
            app.in_root(|| n.set(1));
            assert_eq!(app.frame().expect("patched frame").expect("painted").recomposed, Some(Recomposed::Damaged));
            let before = app.presented_rgba().expect("pixels");

            // The scene target vanishes under the app: the frame fails inside `draw`.
            let scene = app.scene.take().expect("scene target");
            app.core.destroy_target(scene).expect("destroy");
            app.scene = Some(scene);
            app.in_root(|| n.set(2));
            assert!(app.frame().is_err(), "the injected failure surfaces");
            assert_eq!(app.presented_rgba().expect("pixels"), before, "nothing was presented");

            // Repair the target; the next frame must show the change although the footprints of
            // the failed frame were the last ones recorded.
            app.scene = None;
            app.tree.mark_all_paint();
            let times = app.frame().expect("recovered frame").expect("painted");
            assert_eq!(times.recomposed, Some(Recomposed::Full), "damage is unknown after a failure");
            let after = app.presented_rgba().expect("pixels");
            assert_ne!(after, before, "the changed tile is repainted");
            let o = (20 * 320 + 20) * 4;
            assert_eq!(&after[o..o + 4], &[0, 0xff, 0, 0xff]);
        })
        .join()
        .expect("scenario thread");
    }

    // ── Backdrop groups: sharing a snapshot must change the cost and nothing else ─────────────

    use crate::paint::Sharing;
    use crate::{text, El};
    use vexart_core::BackdropStats;

    const SCENE_W: u32 = 320;
    const SCENE_H: u32 = 200;

    /// A grid of coloured cells with a label each: something a blur visibly changes.
    fn backdrop_cells() -> Vec<El> {
        (0..40usize)
            .map(|i| {
                let from = [0xe11d48ffu32, 0x2563ebff, 0x16a34aff, 0xf59e0bff][(i + i / 8) % 4];
                boxed()
                    .absolute((i % 8) as f32 * 40.0, (i / 8) as f32 * 40.0)
                    .width(40.0)
                    .height(40.0)
                    .gradient(Some(crate::LinearGradient { from: rgba(from), to: rgba(0x111827ff), angle: 45.0 }))
                    .child(text(format!("c{i}")).size(11.0).color(rgba(0xfafafaff)))
            })
            .collect()
    }

    fn glass(x: f32, y: f32, w: f32, h: f32, radius: f32) -> El {
        boxed().absolute(x, y).width(w).height(h).radius(radius).bg(rgba(0xffffff22)).backdrop_blur(radius.max(6.0)).child(text("glass").size(12.0).color(rgba(0xffffffff)))
    }

    fn backdrop_root(children: Vec<El>) -> El {
        boxed().width(px(SCENE_W as f32)).height(px(SCENE_H as f32)).bg(rgba(0x0b0b10ff)).children(backdrop_cells()).children(children)
    }

    /// Render `scene` under `sharing`: the pixels, the engine's backdrop counters and the number
    /// of groups the plan had.
    fn render_sharing(sharing: Sharing, scene: fn() -> El) -> (Vec<u8>, BackdropStats, usize) {
        std::thread::spawn(move || {
            let config = AppConfig { width: SCENE_W, height: SCENE_H, transport: TransportMode::Direct, presentation: Presentation::Discard, ..AppConfig::default() };
            let mut app = App::new(config, scene).expect("adapter");
            app.scratch.sharing = sharing;
            let pixels = app.render_rgba().expect("render");
            (pixels, app.core.backdrop_stats(), app.scratch.backdrop_groups())
        })
        .join()
        .expect("scene thread")
    }

    fn worst(a: &[u8], b: &[u8]) -> u8 {
        a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0)
    }

    /// Panels that overlap nothing share one snapshot and one set of passes, and look exactly as
    /// they do when each takes its own.
    #[test]
    fn test_panels_that_overlap_nothing_share_one_snapshot() {
        let scene: fn() -> El = || backdrop_root((0..6).map(|i| glass(10.0 + (i % 3) as f32 * 105.0, 12.0 + (i / 3) as f32 * 95.0, 90.0, 80.0, 14.0)).collect());
        let (shared, stats, groups) = render_sharing(Sharing::Exact, scene);
        assert_eq!((groups, stats.captures, stats.snapshots, stats.draws), (1, 1, 1, 6), "{stats:?}");
        // The panels blur 14 px, which runs on a coarser grid: the box average down to it (the
        // target is read as it is), the Gaussian in two passes on it, the upsample: four passes
        // for the six panels.
        assert_eq!(stats.passes, 4);
        let (alone, apart, groups) = render_sharing(Sharing::Never, scene);
        assert_eq!((groups, apart.snapshots), (6, 6));
        assert!(worst(&shared, &alone) <= 1, "shared and separate snapshots differ by {} levels", worst(&shared, &alone));
    }

    /// A panel that overlaps an earlier one must see it blurred: it cannot use the snapshot taken
    /// before that one was drawn. Forcing the share shows what the pixels would be.
    #[test]
    fn test_a_panel_over_an_earlier_panel_sees_it() {
        let scene: fn() -> El = || backdrop_root(vec![glass(20.0, 20.0, 150.0, 120.0, 16.0), glass(100.0, 70.0, 150.0, 110.0, 16.0)]);
        let (exact, stats, groups) = render_sharing(Sharing::Exact, scene);
        assert_eq!((groups, stats.snapshots), (2, 2), "the second panel overlaps the first: {stats:?}");
        let (alone, ..) = render_sharing(Sharing::Never, scene);
        assert_eq!(worst(&exact, &alone), 0, "the rule makes the same choice as never sharing");
        let (wrong, wrong_stats, _) = render_sharing(Sharing::Always, scene);
        assert_eq!(wrong_stats.snapshots, 1);
        assert!(worst(&exact, &wrong) > 8, "sharing across the overlap would show: the check can fail");
    }

    /// Anything painted between two panels that reaches the second one forces a new snapshot: a
    /// shape, a line of text, a picture composited from a surface.
    #[test]
    fn test_content_painted_between_panels_forces_a_new_snapshot_only_where_it_reaches() {
        let cases: [(&str, fn() -> El, usize); 6] = [
            ("shape on the second panel", || backdrop_root(vec![glass(10.0, 10.0, 90.0, 80.0, 12.0), boxed().absolute(210.0, 60.0).width(50.0).height(50.0).bg(rgba(0xfacc15ff)), glass(200.0, 10.0, 100.0, 120.0, 12.0)]), 2),
            ("shape clear of the second panel", || backdrop_root(vec![glass(10.0, 10.0, 90.0, 80.0, 12.0), boxed().absolute(120.0, 150.0).width(50.0).height(30.0).bg(rgba(0xfacc15ff)), glass(200.0, 10.0, 100.0, 120.0, 12.0)]), 1),
            ("text on the second panel", || backdrop_root(vec![glass(10.0, 10.0, 90.0, 80.0, 12.0), text("between the panels").size(14.0).absolute(205.0, 60.0).color(rgba(0xffffffff)), glass(200.0, 10.0, 100.0, 120.0, 12.0)]), 2),
            ("surface on the second panel", || backdrop_root(vec![glass(10.0, 10.0, 90.0, 80.0, 12.0), boxed().absolute(210.0, 60.0).width(50.0).height(50.0).opacity(0.5).bg(rgba(0x22d3eeff)).child(boxed().width(20.0).height(20.0).bg(rgba(0xffffffff))), glass(200.0, 10.0, 100.0, 120.0, 12.0)]), 2),
            ("surface clear of the second panel", || backdrop_root(vec![glass(10.0, 10.0, 90.0, 80.0, 12.0), boxed().absolute(120.0, 150.0).width(50.0).height(30.0).opacity(0.5).bg(rgba(0x22d3eeff)).child(boxed().width(10.0).height(10.0).bg(rgba(0xffffffff))), glass(200.0, 10.0, 100.0, 120.0, 12.0)]), 1),
            // The panel's own content lies inside it: the next panel, clear of it, still shares.
            ("a panel's own content", || backdrop_root(vec![boxed().absolute(10.0, 10.0).width(90.0).height(80.0).radius(12.0).bg(rgba(0xffffff22)).backdrop_blur(10.0).children((boxed().width(30.0).height(30.0).bg(rgba(0x0ea5e9ff)), text("inside").size(14.0).color(rgba(0xffffffff)))), glass(200.0, 10.0, 100.0, 120.0, 12.0)]), 1),
        ];
        for (name, scene, groups) in cases {
            let (exact, stats, found) = render_sharing(Sharing::Exact, scene);
            assert_eq!((found as usize, stats.snapshots as usize), (groups, groups), "{name}: {stats:?}");
            let (alone, ..) = render_sharing(Sharing::Never, scene);
            assert!(worst(&exact, &alone) <= 1, "{name}: shared and separate snapshots differ by {} levels", worst(&exact, &alone));
            if groups == 2 {
                let (wrong, ..) = render_sharing(Sharing::Always, scene);
                assert!(worst(&exact, &wrong) > 8, "{name}: sharing past it would show");
            }
        }
    }

    /// A panel inside an offscreen surface (a group opacity) snapshots that surface; the panels
    /// outside it keep their own group, and what the surface was composited as counts as painted.
    #[test]
    fn test_panels_inside_a_surface_snapshot_the_surface_and_the_composite_counts_as_painted() {
        let scene: fn() -> El = || {
            backdrop_root(vec![
                glass(10.0, 150.0, 100.0, 40.0, 10.0),
                boxed().absolute(20.0, 10.0).width(260.0).height(120.0).opacity(0.8).bg(rgba(0x1e293bff)).children((
                    glass(10.0, 10.0, 90.0, 100.0, 12.0),
                    glass(150.0, 10.0, 90.0, 100.0, 12.0),
                )),
                // After the surface was composited over it, and overlapping it: a new snapshot.
                glass(200.0, 100.0, 100.0, 90.0, 12.0),
                // Clear of everything painted since the first panel: it shares that one's snapshot.
                glass(120.0, 150.0, 70.0, 40.0, 10.0),
            ])
        };
        let (exact, stats, groups) = render_sharing(Sharing::Exact, scene);
        // Outside the surface: {first, last} share, the third panel starts a new group; inside: one.
        assert_eq!((groups, stats.snapshots), (3, 3), "{stats:?}");
        let (alone, ..) = render_sharing(Sharing::Never, scene);
        assert!(worst(&exact, &alone) <= 1, "differ by {} levels", worst(&exact, &alone));
    }

    // ── Surface filters: batching must change the cost and nothing else ───────────────────────

    use crate::surfaces::Grouping;
    use vexart_core::SurfaceFilterStats;

    fn fx(f: impl FnOnce(&mut BackdropFilter)) -> BackdropFilter {
        let mut filter = BackdropFilter::IDENTITY;
        f(&mut filter);
        filter
    }

    /// A box with a filter on its own pixels: a fill, a patch of another colour and a line of text.
    fn filtered(x: f32, y: f32, w: f32, h: f32, filter: BackdropFilter) -> El {
        boxed()
            .absolute(x, y)
            .width(w)
            .height(h)
            .radius(10.0)
            .bg(rgba(0x1f2937ff))
            .filter(Some(filter))
            .child(boxed().absolute(8.0, 8.0).width(w * 0.55).height(h * 0.45).radius(6.0).bg(rgba(0xf97316ff)))
            .child(text("surface").size(12.0).absolute(6.0, h - 22.0).color(rgba(0xfafafaff)))
    }

    /// Render `scene` with `grouping`: the pixels, the engine's surface counters and the number
    /// of groups the plan had.
    fn render_grouping(grouping: Grouping, scene: fn() -> El) -> (Vec<u8>, SurfaceFilterStats, usize) {
        std::thread::spawn(move || {
            let config = AppConfig { width: SCENE_W, height: SCENE_H, transport: TransportMode::Direct, presentation: Presentation::Discard, ..AppConfig::default() };
            let mut app = App::new(config, scene).expect("adapter");
            app.batches.grouping = grouping;
            let pixels = app.render_rgba().expect("render");
            (pixels, app.core.surface_filter_stats(), app.batches.groups())
        })
        .join()
        .expect("scene thread")
    }

    /// Six filtered boxes of every kind (blurs of both grids, colour only, blur and colour) are
    /// filtered in one batch (snapshot, two blur passes, one colour pass), and look as they do
    /// filtered one by one and as they did before surfaces were batched.
    #[test]
    fn test_filtered_surfaces_share_one_batch() {
        let scene: fn() -> El = || {
            backdrop_root(vec![
                filtered(8.0, 8.0, 56.0, 44.0, fx(|f| f.blur = 4.0)),
                filtered(110.0, 8.0, 56.0, 44.0, fx(|f| f.blur = 16.0)),
                filtered(212.0, 8.0, 56.0, 44.0, fx(|f| f.brightness = 140.0)),
                filtered(8.0, 108.0, 56.0, 44.0, fx(|f| f.grayscale = 100.0)),
                filtered(110.0, 108.0, 56.0, 44.0, fx(|f| {
                    f.blur = 10.0;
                    f.saturate = 30.0;
                })),
                filtered(212.0, 108.0, 56.0, 44.0, fx(|f| f.blur = 32.0)),
            ])
        };
        let (batched, stats, groups) = render_grouping(Grouping::Batched, scene);
        assert_eq!((groups, stats.calls, stats.batches, stats.surfaces, stats.draws), (1, 1, 1, 6, 6), "{stats:?}");
        assert_eq!(stats.passes, 6, "snapshot, first blur pass, the Gaussian on the grid in two (blurs of 16 and 32 px), last blur pass, colour: {stats:?}");
        let (alone, apart, groups) = render_grouping(Grouping::Alone, scene);
        assert_eq!((groups, apart.calls, apart.surfaces), (6, 6, 6));
        assert!(worst(&batched, &alone) <= 1, "batched and single surfaces differ by {} levels", worst(&batched, &alone));
        let (before, none, groups) = render_grouping(Grouping::Off, scene);
        assert_eq!((groups, none), (0, SurfaceFilterStats::default()), "the old path is not a surface set");
        assert!(worst(&batched, &before) <= 2, "batched and the per-surface path differ by {} levels", worst(&batched, &before));
    }

    /// The number of passes does not grow with the number of surfaces.
    #[test]
    fn test_the_passes_of_a_batch_do_not_depend_on_how_many_surfaces_it_has() {
        let few: fn() -> El = || backdrop_root((0..2).map(|i| filtered(8.0 + i as f32 * 150.0, 8.0, 56.0, 44.0, fx(|f| f.blur = 12.0))).collect());
        let many: fn() -> El = || backdrop_root((0..6).map(|i| filtered(8.0 + (i % 3) as f32 * 100.0, 8.0 + (i / 3) as f32 * 95.0, 56.0, 44.0, fx(|f| f.blur = 12.0))).collect());
        let (_, two, _) = render_grouping(Grouping::Batched, few);
        let (_, six, _) = render_grouping(Grouping::Batched, many);
        assert_eq!((two.surfaces, six.surfaces), (2, 6));
        assert_eq!((two.passes, six.passes), (4, 4), "box average, the Gaussian on the grid in two, upsample (12 px runs on a coarser grid)");
    }

    /// A group has no size cap: six surfaces that together cover most of the target are one group
    /// (and one batch), and look as they do filtered one by one.
    #[test]
    fn test_a_group_has_no_cap_on_the_area_it_covers() {
        // 90 x 80 = 7200 pixels each, together 43200 of a target of about 60000.
        let scene: fn() -> El = || backdrop_root((0..6).map(|i| filtered(8.0 + (i % 3) as f32 * 100.0, 8.0 + (i / 3) as f32 * 95.0, 90.0, 80.0, fx(|f| f.blur = 12.0))).collect());
        let (batched, stats, groups) = render_grouping(Grouping::Batched, scene);
        assert_eq!((groups, stats.calls, stats.surfaces, stats.draws), (1, 1, 6, 6), "{stats:?}");
        let (before, ..) = render_grouping(Grouping::Off, scene);
        assert!(worst(&batched, &before) <= 2, "differ by {} levels", worst(&batched, &before));
    }

    /// Surfaces that overlap, that fade as a group, that are transformed: grouping is only about
    /// which results are produced together, the quads are still drawn in paint order.
    #[test]
    fn test_overlapping_faded_and_transformed_surfaces_keep_paint_order() {
        let scene: fn() -> El = || {
            backdrop_root(vec![
                filtered(10.0, 10.0, 70.0, 56.0, fx(|f| f.blur = 8.0)),
                // Over the first one, half transparent as a group.
                filtered(50.0, 40.0, 70.0, 56.0, fx(|f| f.blur = 14.0)).opacity(0.6),
                // A plain surface between them, then a rotated filtered one over both.
                boxed().absolute(200.0, 20.0).width(80.0).height(60.0).opacity(0.5).bg(rgba(0x22d3eeff)).child(boxed().width(20.0).height(20.0).bg(rgba(0xffffffff))),
                filtered(70.0, 30.0, 64.0, 50.0, fx(|f| f.blur = 6.0)).transform(Some(crate::Transform { rotate: 12.0, ..crate::Transform::default() })),
            ])
        };
        let (batched, stats, groups) = render_grouping(Grouping::Batched, scene);
        assert_eq!((groups, stats.surfaces, stats.draws), (1, 3, 3), "{stats:?}");
        let (before, ..) = render_grouping(Grouping::Off, scene);
        assert!(worst(&batched, &before) <= 2, "differ by {} levels", worst(&batched, &before));
    }

    /// A filtered surface that holds filtered surfaces: the inner ones are filtered first, in a
    /// group of their own, and the outer one filters what they made.
    #[test]
    fn test_nested_filtered_surfaces_filter_inside_out() {
        let scene: fn() -> El = || {
            backdrop_root(vec![
                boxed()
                    .absolute(10.0, 10.0)
                    .width(100.0)
                    .height(80.0)
                    .bg(rgba(0x0f172aff))
                    .filter(Some(fx(|f| f.blur = 5.0)))
                    .children((
                        filtered(4.0, 4.0, 40.0, 30.0, fx(|f| f.grayscale = 100.0)),
                        filtered(52.0, 4.0, 40.0, 30.0, fx(|f| f.blur = 9.0)),
                        filtered(4.0, 42.0, 40.0, 30.0, fx(|f| f.sepia = 100.0)),
                    )),
                filtered(130.0, 20.0, 40.0, 60.0, fx(|f| f.blur = 6.0)),
            ])
        };
        let (batched, stats, groups) = render_grouping(Grouping::Batched, scene);
        // The inner three, then the outer one with its sibling.
        assert_eq!((groups, stats.calls, stats.surfaces, stats.draws), (2, 2, 5, 5), "{stats:?}");
        let (before, ..) = render_grouping(Grouping::Off, scene);
        assert!(worst(&batched, &before) <= 2, "differ by {} levels", worst(&batched, &before));
    }

    /// Backdrop panels between filtered surfaces (the parent is captured while a group's surfaces
    /// are still to be composited) and surfaces inside a plain offscreen surface.
    #[test]
    fn test_filtered_surfaces_mix_with_backdrop_panels_and_plain_surfaces() {
        let scene: fn() -> El = || {
            backdrop_root(vec![
                filtered(8.0, 8.0, 60.0, 50.0, fx(|f| f.blur = 7.0)),
                glass(40.0, 30.0, 100.0, 90.0, 12.0),
                filtered(108.0, 108.0, 60.0, 50.0, fx(|f| f.contrast = 160.0)),
                boxed().absolute(200.0, 10.0).width(110.0).height(180.0).opacity(0.8).bg(rgba(0x1e293bff)).children((
                    filtered(6.0, 6.0, 60.0, 50.0, fx(|f| f.blur = 11.0)),
                    filtered(6.0, 90.0, 60.0, 50.0, fx(|f| f.invert = 100.0)),
                )),
            ])
        };
        let (batched, stats, groups) = render_grouping(Grouping::Batched, scene);
        // Two on the main surface, two inside the group-opacity surface.
        assert_eq!((groups, stats.surfaces, stats.draws), (2, 4, 4), "{stats:?}");
        let (before, ..) = render_grouping(Grouping::Off, scene);
        assert!(worst(&batched, &before) <= 2, "differ by {} levels", worst(&batched, &before));
    }
}
