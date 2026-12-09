//! The frame loop: queued changes -> tree -> layout -> command buffer -> GPU -> Kitty.
//!
//! Nothing runs unless something is dirty. A frame with no change returns `None` without
//! touching the GPU or the terminal.

use crate::events::Input;
use crate::input::{MouseCoords, Parser};
use crate::paint::PaintScratch;
use crate::reactive::{self, create_root, Pending, RootHandle};
use crate::style::*;
use crate::tree::{Change, Node, NodeId, Tree};
use crate::ui::El;
use std::time::Instant;
use taffy::AvailableSpace;
use vexart_core::{
    Color, Context, ContextConfig, Gpu, LayoutOptions, LoadMode, Output, Result, ShmHandle, Sink, TargetId,
    TransportMode, WhiteSpaceMode, WordBreakMode,
};

/// Where Kitty bytes go.
pub enum Presentation {
    /// To the process's stdout.
    Stdout,
    /// Nowhere (frames are still read back and encoded).
    Discard,
    Writer(Sink),
}

pub struct AppConfig {
    /// Target size in pixels.
    pub width: u32,
    pub height: u32,
    pub transport: TransportMode,
    pub presentation: Presentation,
    pub budget_bytes: u64,
    pub clear: Color,
    pub kitty_image_id: u32,
    /// `Gpu::Lazy` builds no device until something is drawn: input, focus, layout and tree
    /// logic run without an adapter (headless tests).
    pub gpu: Gpu,
    /// Pixels one wheel tick scrolls.
    pub wheel_step: f32,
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
            wheel_step: 48.0,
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
    pub applied: u32,
    pub batches: u32,
    /// Draw segments (scissor/z-order boundaries): 1 in the common case.
    pub segments: u32,
    pub glyphs: u32,
    pub payload_bytes: u64,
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

pub struct App {
    pub(crate) core: Context,
    pub(crate) tree: Tree,
    pub(crate) root: Option<RootHandle>,
    scratch: PaintScratch,
    pending: Vec<Pending>,
    target: Option<TargetId>,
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
        let core = Context::new(ContextConfig {
            budget_bytes: config.budget_bytes,
            transport: config.transport,
            output,
            gpu: config.gpu,
            ..ContextConfig::default()
        })?;
        let mut tree = Tree::new();
        let mut scene = None;
        let root = create_root(|| {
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
        Ok(App {
            core,
            tree,
            root: Some(root),
            scratch: PaintScratch::default(),
            pending: Vec::new(),
            target: None,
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
        })
    }

    /// Run `f` with the app's reactive root current: signal writes from outside the scene
    /// closure (timers, input handlers) must happen inside it.
    pub fn in_root<T>(&self, f: impl FnOnce() -> T) -> T {
        match &self.root {
            Some(root) => root.run_in(f),
            None => f(),
        }
    }

    pub fn tree(&self) -> &Tree {
        &self.tree
    }

    /// Direct tree access (scroll offsets, tests). Property writes from application code
    /// should go through signals instead.
    pub fn tree_mut(&mut self) -> &mut Tree {
        &mut self.tree
    }

    pub fn core(&mut self) -> &mut Context {
        &mut self.core
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Whether presentation uses the SHM ring (a consumer must drain it).
    pub fn uses_shm_ring(&self) -> bool {
        self.transport == TransportMode::Shm && !self.discard
    }

    pub fn shm_ring_drained(&self) -> bool {
        self.core.shm_ring_is_drained()
    }

    /// Drain queued changes and structural operations into the tree (new nodes queue their
    /// own initial values, so this runs until quiet) and lay it out. Returns
    /// `(applied, layout_ran)`.
    pub fn update(&mut self) -> (u32, bool) {
        let mut applied = 0;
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
                }
            }
        }
        self.fix_stale_interaction();
        let core = &mut self.core;
        let ran = self.tree.compute_layout(self.width as f32, self.height as f32, &mut |node, families, known, avail| {
            measure_text(core, node, families, known, avail)
        });
        (applied, ran)
    }

    fn ensure_target(&mut self) -> Result<TargetId> {
        if let Some(t) = self.target {
            return Ok(t);
        }
        let t = self.core.create_target(self.width, self.height)?;
        self.target = Some(t);
        Ok(t)
    }

    /// Draw the built segments onto the target (no presentation).
    fn draw(&mut self) -> Result<u32> {
        let target = self.ensure_target()?;
        self.core.begin_layer(target, LoadMode::Clear(self.clear))?;
        let mut glyphs = 0;
        let mut scissored = false;
        let mut result = Ok(());
        for i in 0..self.scratch.segments().len() {
            let seg = &self.scratch.segments()[i];
            if seg.commands.is_empty() && seg.texts.is_empty() {
                continue;
            }
            match seg.scissor {
                Some([x, y, w, h]) => {
                    if let Err(e) = self.core.set_scissor(target, x, y, w, h) {
                        result = Err(e);
                        break;
                    }
                    scissored = true;
                }
                None if scissored => {
                    if let Err(e) = self.core.reset_scissor(target) {
                        result = Err(e);
                        break;
                    }
                    scissored = false;
                }
                None => {}
            }
            if let Err(e) = self.core.submit(target, &self.scratch.segments()[i].commands) {
                result = Err(e);
                break;
            }
            let runs = self.scratch.runs(i, &self.tree, &mut self.core);
            let drawn = self.core.render_text_batch(target, &runs);
            self.scratch.finish_runs(runs);
            match drawn {
                Ok(n) => glyphs += n,
                Err(e) => {
                    result = Err(e);
                    break;
                }
            }
        }
        if scissored {
            let _ = self.core.reset_scissor(target);
        }
        result?;
        self.core.end_layer(target)?;
        Ok(glyphs)
    }

    /// Run one frame. `None` when nothing was dirty (no GPU or terminal work happened).
    pub fn frame(&mut self) -> Result<Option<FrameTimes>> {
        let t0 = Instant::now();
        let a0 = allocs();
        let (applied, _) = self.update();
        if !self.tree.needs_paint() {
            return Ok(None);
        }
        let t1 = Instant::now();
        let a1 = allocs();
        self.scratch.build(&self.tree, self.width as f32, self.height as f32);
        self.tree.finish_frame();
        let t2 = Instant::now();
        let a2 = allocs();
        let glyphs = self.draw()?;
        let t3 = Instant::now();
        let a3 = allocs();
        let payload = self.present()?;
        let t4 = Instant::now();
        let a4 = allocs();
        Ok(Some(FrameTimes {
            layout_ns: (t1 - t0).as_nanos() as u64,
            build_ns: (t2 - t1).as_nanos() as u64,
            submit_ns: (t3 - t2).as_nanos() as u64,
            present_ns: (t4 - t3).as_nanos() as u64,
            applied,
            batches: self.scratch.batch_count() as u32,
            segments: self.scratch.segments().len() as u32,
            glyphs,
            payload_bytes: payload,
            allocs: [(a1 - a0) as u32, (a2 - a1) as u32, (a3 - a2) as u32, (a4 - a3) as u32],
        }))
    }

    fn present(&mut self) -> Result<u64> {
        let id = self.image_id;
        let target = self.ensure_target()?;
        match self.transport {
            TransportMode::Direct => Ok(self.core.emit_frame(target, id)?.payload_bytes),
            TransportMode::Shm if self.discard => {
                // No consumer will unlink ring slots: use a private segment and release it.
                let (handle, stats): (ShmHandle, _) = self.core.emit_frame_shm_owned(target, id)?;
                self.core.shm_release(handle, true)?;
                Ok(stats.payload_bytes)
            }
            TransportMode::Shm => Ok(self.core.emit_frame_shm_ring(target, id)?.payload_bytes),
        }
    }

    /// Resize the target to `width` x `height` pixels: the old target is destroyed (its GPU
    /// memory returns to the pool), the next frame creates the new one and lays out again.
    pub fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        let (width, height) = (width.max(1), height.max(1));
        if (width, height) == (self.width, self.height) {
            return Ok(());
        }
        if let Some(t) = self.target.take() {
            self.core.destroy_target(t)?;
        }
        self.width = width;
        self.height = height;
        self.tree.apply(self.frame_root, Change::Width(Dim::Px(width as f32)));
        self.tree.apply(self.frame_root, Change::Height(Dim::Px(height as f32)));
        // Repaint even if the scene's own layout does not depend on the size.
        self.tree.mark_all_paint();
        Ok(())
    }

    /// Lay out, paint and read the frame back as RGBA8 without presenting it.
    pub fn render_rgba(&mut self) -> Result<Vec<u8>> {
        self.build_only();
        self.draw()?;
        let target = self.ensure_target()?;
        let mut pixels = vec![0u8; self.width as usize * self.height as usize * 4];
        self.core.readback_rgba(target, &mut pixels)?;
        Ok(pixels)
    }

    pub fn paint(&self) -> &PaintScratch {
        &self.scratch
    }

    /// Lay out and build the draw segments only (for tests of layout -> commands).
    pub fn build_only(&mut self) {
        self.update();
        self.scratch.build(&self.tree, self.width as f32, self.height as f32);
        self.tree.finish_frame();
    }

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
    let options = LayoutOptions {
        italic: ts.italic,
        white_space: if ts.nowrap { WhiteSpaceMode::NoWrap } else { WhiteSpaceMode::Normal },
        word_break: WordBreakMode::Normal,
    };
    if node.tcache.nat_w.is_nan() {
        let m = core
            .layout_measure(&node.text, &names[..count], ts.size, lh, 1.0e6, ts.weight, options, None)
            .unwrap_or_default();
        node.tcache.nat_w = m.total_width.ceil();
        node.tcache.nat_h = m.total_height;
        node.tcache.min_w = if ts.nowrap { node.tcache.nat_w } else { m.min_content_width.ceil().min(node.tcache.nat_w) };
        node.tcache.lim = f32::NAN;
    }
    let (nat_w, nat_h, min_w) = (node.tcache.nat_w, node.tcache.nat_h, node.tcache.min_w);
    let limit = known.width.or(match avail.width {
        AvailableSpace::Definite(w) => Some(w),
        AvailableSpace::MinContent => Some(min_w),
        AvailableSpace::MaxContent => None,
    });
    let (w, h) = match limit.filter(|&l| !ts.nowrap && l >= 0.0 && nat_w > l + 0.5) {
        Some(limit) => {
            if node.tcache.lim != limit {
                let m = core
                    .layout_measure(&node.text, &names[..count], ts.size, lh, limit, ts.weight, options, None)
                    .unwrap_or_default();
                node.tcache.lim = limit;
                node.tcache.lim_w = m.total_width.ceil().min(limit);
                node.tcache.lim_h = m.total_height;
            }
            (node.tcache.lim_w, node.tcache.lim_h)
        }
        None => (nat_w, nat_h),
    };
    taffy::Size { width: known.width.unwrap_or(w), height: known.height.unwrap_or(h) }
}

impl Drop for App {
    fn drop(&mut self) {
        if let Some(root) = self.root.take() {
            root.dispose();
        }
    }
}
