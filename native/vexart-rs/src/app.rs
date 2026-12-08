//! The frame loop: queued changes -> tree -> layout -> command buffer -> GPU -> Kitty.
//!
//! Nothing runs unless something is dirty. A frame with no change returns `None` without
//! touching the GPU or the terminal.

use crate::paint::{PaintScratch, FAMILY};
use crate::reactive::{self, create_root, RootHandle};
use crate::tree::{Change, NodeId, Tree};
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
    core: Context,
    tree: Tree,
    root: Option<RootHandle>,
    scratch: PaintScratch,
    pending: Vec<(NodeId, Change)>,
    target: TargetId,
    clear: Color,
    width: u32,
    height: u32,
    transport: TransportMode,
    discard: bool,
    image_id: u32,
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
        let mut core = Context::new(ContextConfig {
            budget_bytes: config.budget_bytes,
            transport: config.transport,
            output,
            gpu: Gpu::Eager,
        })?;
        let target = core.create_target(config.width, config.height)?;
        let mut tree = Tree::new();
        let mut root_id = None;
        let root = create_root(|| {
            let el = build();
            root_id = Some(tree.mount(el));
        });
        if let Some(id) = root_id {
            tree.set_root(id);
        }
        Ok(App {
            core,
            tree,
            root: Some(root),
            scratch: PaintScratch::default(),
            pending: Vec::new(),
            target,
            clear: config.clear,
            width: config.width,
            height: config.height,
            transport: config.transport,
            discard,
            image_id: config.kitty_image_id,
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

    /// Drain queued changes into the tree and lay it out. Returns `(applied, layout_ran)`.
    fn update(&mut self) -> (u32, bool) {
        reactive::take_pending(&mut self.pending);
        let applied = self.pending.len() as u32;
        for (id, change) in self.pending.drain(..) {
            self.tree.apply(id, change);
        }
        let core = &mut self.core;
        let ran = self.tree.compute_layout(self.width as f32, self.height as f32, &mut |node, known, avail| {
            measure_text(core, node, known, avail)
        });
        (applied, ran)
    }

    /// Draw the built commands and text onto the target (no presentation).
    fn draw(&mut self) -> Result<u32> {
        self.core.begin_layer(self.target, LoadMode::Clear(self.clear))?;
        self.core.submit(self.target, &self.scratch.commands)?;
        let runs = self.scratch.runs(&self.tree);
        let glyphs = self.core.render_text_batch(self.target, &runs);
        self.scratch.finish_runs(runs);
        let glyphs = glyphs?;
        self.core.end_layer(self.target)?;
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
            batches: self.scratch.commands.batch_count() as u32,
            glyphs,
            payload_bytes: payload,
            allocs: [(a1 - a0) as u32, (a2 - a1) as u32, (a3 - a2) as u32, (a4 - a3) as u32],
        }))
    }

    fn present(&mut self) -> Result<u64> {
        let id = self.image_id;
        match self.transport {
            TransportMode::Direct => Ok(self.core.emit_frame(self.target, id)?.payload_bytes),
            TransportMode::Shm if self.discard => {
                // No consumer will unlink ring slots: use a private segment and release it.
                let (handle, stats): (ShmHandle, _) = self.core.emit_frame_shm_owned(self.target, id)?;
                self.core.shm_release(handle, true)?;
                Ok(stats.payload_bytes)
            }
            TransportMode::Shm => Ok(self.core.emit_frame_shm_ring(self.target, id)?.payload_bytes),
        }
    }

    /// Lay out, paint and read the frame back as RGBA8 without presenting it.
    pub fn render_rgba(&mut self) -> Result<Vec<u8>> {
        self.build_only();
        self.draw()?;
        let mut pixels = vec![0u8; self.width as usize * self.height as usize * 4];
        self.core.readback_rgba(self.target, &mut pixels)?;
        Ok(pixels)
    }

    pub fn commands(&self) -> &vexart_core::CommandBuffer {
        &self.scratch.commands
    }

    /// Lay out and build the command buffer only (for tests of layout -> commands).
    pub fn build_only(&mut self) {
        self.update();
        self.scratch.build(&self.tree, self.width as f32, self.height as f32);
        self.tree.finish_frame();
    }
}

/// Content size of a text node: the unwrapped width (cached on the node) unless a definite
/// width is smaller, in which case the text is wrapped with vexart-core's layout.
pub fn measure_text(
    core: &mut Context,
    node: &mut crate::tree::Node,
    known: taffy::Size<Option<f32>>,
    avail: taffy::Size<AvailableSpace>,
) -> taffy::Size<f32> {
    let size = node.tstyle.size;
    let weight = node.tstyle.weight;
    let line_h = (size * 1.2).ceil();
    let natural = match node.natural_width() {
        Some(w) => w,
        None => {
            let w = core.measure_text(&node.text, &[FAMILY], size, weight, false).0.ceil();
            node.set_natural_width(w);
            w
        }
    };
    let lines = 1 + node.text.bytes().filter(|&b| b == b'\n').count() as u32;
    let limit = known.width.or(match avail.width {
        AvailableSpace::Definite(w) => Some(w),
        _ => None,
    });
    if let Some(limit) = limit.filter(|&l| l > 0.0 && natural > l + 0.5) {
        let options = LayoutOptions { italic: false, white_space: WhiteSpaceMode::Normal, word_break: WordBreakMode::Normal };
        if let Ok(m) = core.layout_measure(&node.text, &[FAMILY], size, line_h, limit, weight, options, None) {
            return taffy::Size {
                width: known.width.unwrap_or(m.total_width.ceil().min(limit)),
                height: known.height.unwrap_or(m.total_height),
            };
        }
    }
    taffy::Size { width: known.width.unwrap_or(natural), height: known.height.unwrap_or(lines as f32 * line_h) }
}

impl Drop for App {
    fn drop(&mut self) {
        if let Some(root) = self.root.take() {
            root.dispose();
        }
    }
}
