//! Benchmark scenes (TypeScript `frame-breakdown` equivalents) and headless driver.
//!
//! cargo run --release -p vexart-rs --example dashboard -- --frames 200 --transport shm --output discard
//!
//! Flags: --scene dashboard|text-heavy|heavy-bg|long-list|shadows|blur-small|blur-medium|blur-large|blur-regions|surface-blur-4|surface-blur-12|surface-mixed|corners|scatter8|blocks45|scatter  --frames N  --warmup N  --transport shm|direct
//!        --rects K --side S (scene `scatter`: K squares of S pixels)  --rect-ns N --patch-ps N --full-ps N (the `DamagePolicy` constants, to measure them)
//!        --output discard|stdout|ring-sim  --dsr (wait for the consumer's status reply after each frame)
//!        --emit partial|full (default partial: dirty rectangles as `a=f` patches, as a terminal that answers the capability probe gets them; full: every frame whole)
//!        --size WxH|auto  --png PATH [--png-scale N] [--png-tick N]  --json PATH
//!
//! `--output ring-sim` runs the real 3-slot SHM ring (what an app uses) into a sink that emulates the
//! terminal: the sink parses each `t=s` escape and hands the segment name to a child process of this
//! binary (`--shm-consumer`) that maps the segment read-only, copies it out, unmaps and `shm_unlink`s it,
//! as a Kitty terminal does. The child's CPU is kept out of the process figures and printed on stderr.
//!
//! The emission path is the first thing to know about a figure: with `--emit partial` the engine is
//! armed and frames whose damage is small go out as patches, with `--emit full` (or a terminal that
//! never answers the probe) every frame is read back, hashed and copied whole. The JSON says which
//! (`emit`, `arming`: `probe` answered by the emulated terminal, `forced` when `--output discard`
//! has nothing to answer, `none`; `partialStatus` at the end of the run) and splits the frames and
//! bytes of `emitted` into `patch` and `full`.
//!
//! Besides the phase times of `FrameTimes`, the JSON reports the engine's breakdown of the present
//! phase (`presentMs`: GPU readback wait, encode, SHM copy, write) and the CPU time the whole
//! process consumed per frame (`cpu`). `--startup` and `--memcpy` run the probes for the font
//! system's start-up cost and for the cost of copying one frame into shared memory, and exit.

use std::time::Instant;
use vexart_core::{BackdropFilter, DamagePolicy, NativePresentationStats, PartialEmit, TransportMode};
use vexart_rs::reactive::{batch, create_signal, Signal};
use vexart_rs::style::*;
use vexart_rs::term::{self, TermGuard};
use vexart_rs::style::Align;
use vexart_rs::{boxed, sys, text, App, AppConfig, El, Presentation};

// Not under `cfg(test)`: tests/partial_emit.rs includes this file and a binary has one allocator.
#[cfg(all(feature = "count-alloc", not(test)))]
#[global_allocator]
static ALLOC: vexart_rs::alloc_count::Counting = vexart_rs::alloc_count::Counting;

#[cfg(feature = "count-alloc")]
fn allocs() -> u64 {
    vexart_rs::alloc_count::snapshot().0
}
#[cfg(not(feature = "count-alloc"))]
fn allocs() -> u64 {
    0
}

/// A box that stretches its children across the cross axis: the layout default these benchmark
/// scenes were written against (and the one the TypeScript scenes they mirror are measured with
/// for stretched children), kept so the benchmark stays comparable across commits.
fn stretching() -> El {
    boxed().align(Align::Stretch)
}

pub(crate) const TEXT_LINES: usize = 40;
const PHRASES: [&str; 5] = [
    "ok",
    "short status line",
    "a medium length line of log output with a few words",
    "a considerably longer line of text that mixes identifiers like render_graph_paint, layout_compute and walk_tree to vary its width across the row",
    "GET /api/v1/items?limit=50 200 12ms",
];

pub(crate) fn line_value(index: usize, version: usize) -> String {
    format!("{:02} {} #{}", index + 1, PHRASES[index % PHRASES.len()], version)
}

/// TypeScript `DashboardScene` with `tick` (dashboard-animated).
pub(crate) fn dashboard(width: u32, height: u32, tick: Option<Signal<u32>>) -> El {
    let now = move || tick.map_or(0, |t| t.get());
    let card_colors = [0x4eaed0ffu32, 0xa78bfaff, 0x34d399ff, 0xfbbf24ff];
    let rows = if height >= 1000 { 18 } else { 8 };
    let tick_box = stretching().width(220.0).height(64.0).bg(move || rgba(0x1000a0ffu32.wrapping_add(now().wrapping_mul(0x05030100) & 0x7f7f7f00))).radius(12.0).padding(16.0).child(text(move || format!("Frame {}", now())).color(rgba(0xfafafaff)).size(18.0));
    let mut header = stretching()
        .row()
        .gap(16.0)
        .width(pct(100.0))
        .height(64.0)
        .children((
            stretching().width(64.0).height(64.0).bg(rgba(0x4eaed0ff)).radius(32.0).shadow(Some(BoxShadow { dx: 0.0, dy: 4.0, blur: 12.0, color: rgba(0x00000060) })),
            stretching().height(64.0).grow(1.0).bg(rgba(0x262626ff)).radius(12.0).padding(16.0).children((
                text("Vexart 120fps Dashboard Benchmark").color(rgba(0xfafafaff)).size(18.0),
                text(format!("Retained Rust runtime · {width}×{height}")).color(rgba(0xa3a3a3ff)).size(12.0),
            )),
        ));
    if tick.is_some() {
        header = header.child(tick_box);
    }
    let cards = stretching().row().gap(16.0).width(pct(100.0)).children(
        card_colors
            .iter()
            .enumerate()
            .map(|(i, &color)| {
                stretching()
                    .grow(1.0)
                    .height(112.0)
                    .bg(rgba(0x1e1e2eff))
                    .radius(14.0)
                    .padding(18.0)
                    .shadow(Some(BoxShadow { dx: 0.0, dy: 2.0, blur: 8.0, color: rgba(0x00000040) }))
                    .children((
                        stretching().width(32.0).height(32.0).bg(rgba(color)).radius(8.0),
                        text(format!("Metric {}", i + 1)).color(rgba(0xa3a3a3ff)).size(12.0),
                        text(format!("{}%", (i + 1) * 24)).color(rgba(0xfafafaff)).size(18.0),
                    ))
            })
            .collect::<Vec<_>>(),
    );
    let list = stretching()
        .width(pct(100.0))
        .grow(1.0)
        .gradient(Some(LinearGradient { from: rgba(0x1a1a2eff), to: rgba(0x0a0a0fff), angle: 135.0 }))
        .radius(18.0)
        .padding(24.0)
        .column()
        .gap(8.0)
        .children(
            (0..rows)
                .map(|i| {
                    stretching()
                        .row()
                        .width(pct(100.0))
                        .height(34.0)
                        .bg(rgba(if i % 2 == 0 { 0xffffff08 } else { 0 }))
                        .radius(5.0)
                        .padding(8.0)
                        .gap(10.0)
                        .children((
                            text(format!("{:02}", i + 1)).color(rgba(0x6b7280ff)).size(12.0),
                            stretching()
                                .width(move || pct(32.0 + ((i as u32 + now()) % 9) as f32 * 7.0))
                                .height(18.0)
                                .bg(rgba(0x4eaed020))
                                .radius(4.0),
                            text(format!("Pipeline item {}", i + 1)).color(rgba(0xfafafaff)).size(12.0),
                        ))
                })
                .collect::<Vec<_>>(),
        );
    stretching().width(width as f32).height(height as f32).bg(rgba(0x141414ff)).column().gap(18.0).padding(32.0).children((header, cards, list))
}

/// TypeScript `TextHeavyScene`.
pub(crate) fn text_heavy(width: u32, height: u32, lines: &[Signal<String>]) -> El {
    stretching().width(width as f32).height(height as f32).bg(rgba(0x101014ff)).column().padding(24.0).gap(4.0).children(
        lines.iter().map(|&line| text(move || line.get_clone()).color(rgba(0xd4d4d4ff)).size(14.0)).collect::<Vec<_>>(),
    )
}

/// A complex static background (rounded cards with shadows, gradients and text) and one animated
/// box over it: what a retained layer for the background would save.
pub(crate) fn heavy_bg(width: u32, height: u32, tick: Signal<u32>) -> El {
    let cols = 16usize;
    let rows = 12usize;
    let cell_w = (width as f32 - 20.0) / cols as f32;
    let cell_h = (height as f32 - 20.0) / rows as f32;
    let cards = (0..rows * cols).map(|i| {
        stretching()
            .absolute(10.0 + (i % cols) as f32 * cell_w, 10.0 + (i / cols) as f32 * cell_h)
            .width(cell_w - 8.0)
            .height(cell_h - 8.0)
            .radius(10.0)
            .padding(8.0)
            .gradient(Some(LinearGradient { from: rgba(0x1e1e2eff), to: rgba(0x2a2a40ff), angle: 120.0 }))
            .shadow(Some(BoxShadow { dx: 0.0, dy: 3.0, blur: 8.0, color: rgba(0x00000070) }))
            .children((text(format!("Card {i}")).size(13.0).color(rgba(0xfafafaff)), text("static content line").size(11.0).color(rgba(0x9ca3afff))))
    });
    let mover = stretching()
        .absolute(0.0, 0.0)
        .width(120.0)
        .height(60.0)
        .radius(12.0)
        .bg(rgba(0xf97316ff))
        .transform(move || Some(Transform { translate: [(tick.get() % 600) as f32 * 2.0, 300.0], ..Transform::default() }));
    stretching().width(width as f32).height(height as f32).bg(rgba(0x0b0b10ff)).children(cards.collect::<Vec<_>>()).child(mover)
}

/// `count` boxes on a grid, each with a soft drop shadow: the cost of the shadow pipeline alone.
pub(crate) fn shadows(width: u32, height: u32, tick: Signal<u32>, count: usize) -> El {
    let cols = ((count as f32 * width as f32 / height as f32).sqrt().ceil() as usize).max(1);
    let rows = count.div_ceil(cols);
    let cell_w = width as f32 / cols as f32;
    let cell_h = height as f32 / rows as f32;
    let boxes = (0..count).map(|i| {
        stretching()
            .absolute((i % cols) as f32 * cell_w + cell_w * 0.15, (i / cols) as f32 * cell_h + cell_h * 0.15)
            .width(cell_w * 0.7)
            .height(cell_h * 0.7)
            .radius(10.0)
            .bg(rgba(0x2a2a40ff))
            .shadow(Some(BoxShadow { dx: 0.0, dy: 6.0, blur: 16.0, color: rgba(0x000000a0) }))
    });
    let mover = stretching().absolute(0.0, 0.0).width(40.0).height(40.0).radius(8.0).bg(rgba(0xf97316ff)).transform(move || Some(Transform { translate: [(tick.get() % 900) as f32 * 2.0, 20.0], ..Transform::default() }));
    stretching().width(width as f32).height(height as f32).bg(rgba(0x0b0b10ff)).children(boxes.collect::<Vec<_>>()).child(mover)
}

/// A static gradient grid with `panels` translucent panels over it, each blurring what is behind
/// it by `radius` pixels (glassmorphism): the cost of the backdrop-blur path.
pub(crate) fn blur(width: u32, height: u32, tick: Signal<u32>, radius: f32, panels: usize) -> El {
    let (cols, rows) = (16usize, 12usize);
    let cell_w = width as f32 / cols as f32;
    let cell_h = height as f32 / rows as f32;
    let cells = (0..cols * rows).map(|i| {
        let from = [0xe11d48ffu32, 0x2563ebff, 0x16a34aff, 0xf59e0bff][(i + i / cols) % 4];
        stretching()
            .absolute((i % cols) as f32 * cell_w, (i / cols) as f32 * cell_h)
            .width(cell_w)
            .height(cell_h)
            .gradient(Some(LinearGradient { from: rgba(from), to: rgba(0x111827ff), angle: 45.0 }))
            .child(text(format!("cell {i}")).size(13.0).color(rgba(0xfafafaff)))
    });
    // Panels on a grid of at most 4 columns, sized so the biggest set still fits the screen.
    let pcols = panels.clamp(1, 4);
    let prows = panels.div_ceil(pcols);
    let (pw, ph) = (width as f32 / pcols as f32 * 0.8, height as f32 / prows as f32 * 0.8);
    let glass = (0..panels).map(|i| {
        stretching()
            .absolute((i % pcols) as f32 * width as f32 / pcols as f32 + pw * 0.125, (i / pcols) as f32 * height as f32 / prows as f32 + ph * 0.125)
            .width(pw)
            .height(ph)
            .radius(16.0)
            .bg(rgba(0xffffff22))
            .backdrop_blur(radius)
            .padding(16.0)
            .child(text(format!("glass {i}")).size(16.0).color(rgba(0xfafafaff)))
    });
    let mover = stretching().absolute(0.0, 0.0).width(60.0).height(40.0).radius(8.0).bg(rgba(0xf97316ff)).transform(move || Some(Transform { translate: [(tick.get() % 900) as f32 * 2.0, 8.0], ..Transform::default() }));
    stretching().width(width as f32).height(height as f32).bg(rgba(0x0b0b10ff)).children(cells.collect::<Vec<_>>()).child(mover).children(glass.collect::<Vec<_>>())
}

/// `panels` boxes that each carry a filter on their own rendered pixels (the surface filter path:
/// every panel is an offscreen surface filtered when it is composited), over a gradient grid, plus
/// one moving box. `mixed` gives the panels different filter kinds and radii instead of one blur.
pub(crate) fn surface_filters(width: u32, height: u32, tick: Signal<u32>, panels: usize, mixed: bool) -> El {
    let (cols, rows) = (16usize, 12usize);
    let (cell_w, cell_h) = (width as f32 / cols as f32, height as f32 / rows as f32);
    let cells = (0..cols * rows).map(|i| {
        let from = [0xe11d48ffu32, 0x2563ebff, 0x16a34aff, 0xf59e0bff][(i + i / cols) % 4];
        stretching()
            .absolute((i % cols) as f32 * cell_w, (i / cols) as f32 * cell_h)
            .width(cell_w)
            .height(cell_h)
            .gradient(Some(LinearGradient { from: rgba(from), to: rgba(0x111827ff), angle: 45.0 }))
            .child(text(format!("cell {i}")).size(13.0).color(rgba(0xfafafaff)))
    });
    let pcols = panels.clamp(1, 4);
    let prows = panels.div_ceil(pcols);
    let (pw, ph) = (width as f32 / pcols as f32 * 0.8, height as f32 / prows as f32 * 0.8);
    let kind = |i: usize| -> BackdropFilter {
        let id = BackdropFilter::IDENTITY;
        if !mixed {
            return BackdropFilter { blur: 16.0, ..id };
        }
        match i % 6 {
            0 => BackdropFilter { blur: 4.0, ..id },
            1 => BackdropFilter { blur: 16.0, brightness: 130.0, ..id },
            2 => BackdropFilter { grayscale: 100.0, ..id },
            3 => BackdropFilter { blur: 32.0, ..id },
            4 => BackdropFilter { blur: 8.0, contrast: 120.0, saturate: 150.0, ..id },
            _ => BackdropFilter { sepia: 80.0, ..id },
        }
    };
    let filtered = (0..panels).map(|i| {
        stretching()
            .absolute((i % pcols) as f32 * width as f32 / pcols as f32 + pw * 0.125, (i / pcols) as f32 * height as f32 / prows as f32 + ph * 0.125)
            .width(pw)
            .height(ph)
            .radius(16.0)
            .bg(rgba(0x1f2937ff))
            .filter(Some(kind(i)))
            .padding(16.0)
            .child(text(format!("filtered {i}")).size(16.0).color(rgba(0xfafafaff)))
            .child(stretching().absolute(24.0, 48.0).width(pw * 0.5).height(ph * 0.4).radius(12.0).gradient(Some(LinearGradient { from: rgba(0xf97316ff), to: rgba(0x8b5cf6ff), angle: 30.0 })))
    });
    let mover = stretching().absolute(0.0, 0.0).width(60.0).height(40.0).radius(8.0).bg(rgba(0xf97316ff)).transform(move || Some(Transform { translate: [(tick.get() % 900) as f32 * 2.0, 8.0], ..Transform::default() }));
    stretching().width(width as f32).height(height as f32).bg(rgba(0x0b0b10ff)).children(cells.collect::<Vec<_>>()).child(mover).children(filtered.collect::<Vec<_>>())
}

/// A dark page with small boxes whose colour changes every frame: each box is one rectangle of
/// damage, nothing else changes. The scenes of scattered damage are lists of these.
pub(crate) fn widgets(width: u32, height: u32, tick: Signal<u32>, boxes: &[(u32, u32, u32, u32)]) -> El {
    let now = move || tick.get();
    let boxed_widgets = boxes.iter().enumerate().map(|(i, &(x, y, w, h))| {
        stretching()
            .absolute(x as f32, y as f32)
            .width(w as f32)
            .height(h as f32)
            .radius(10.0)
            .bg(move || rgba(0x1000a0ffu32.wrapping_add((now() + i as u32 * 7).wrapping_mul(0x05030100) & 0x7f7f7f00)))
    });
    stretching().width(width as f32).height(height as f32).bg(rgba(0x141414ff)).children(boxed_widgets.collect::<Vec<_>>())
}

/// The boxes of a named scattered-damage scene on a `width` x `height` frame.
pub(crate) fn scattered_boxes(scene: &str, width: u32, height: u32, rects: usize, side: u32) -> Vec<(u32, u32, u32, u32)> {
    match scene {
        // Two small widgets in opposite corners.
        "corners" => vec![(32, 32, 240, 140), (width - 272, height - 172, 240, 140)],
        // Eight small widgets scattered over the frame.
        "scatter8" => (0..8u32)
            .map(|i| (60 + (i % 4) * (width - 320) / 3 + (i / 4) * 90, 90 + (i / 4) * (height - 330) + (i % 3) * 40, 200, 120))
            .collect(),
        // About 45% of the pixels in three large disjoint blocks.
        "blocks45" => {
            let (w, h) = (width * 540 / 1920, height * 576 / 1080);
            vec![(width * 40 / 1920, height * 40 / 1080, w, h), (width * 700 / 1920, height * 470 / 1080, w, h), (width * 1340 / 1920, height * 40 / 1080, w, h)]
        }
        // `rects` squares of `side` pixels on a regular grid with gaps: the calibration scene.
        _ => {
            let cols = (((rects as f32) * width as f32 / height as f32).sqrt().ceil() as u32).max(1);
            let rows = (rects as u32).div_ceil(cols);
            let (cw, ch) = (width / cols, height / rows);
            (0..rects as u32).map(|i| ((i % cols) * cw + (cw.saturating_sub(side)) / 2, (i / cols) * ch + (ch.saturating_sub(side)) / 2, side.min(cw), side.min(ch))).collect()
        }
    }
}

/// A 1000-row list scrolled a few pixels per frame.
pub(crate) fn long_list(width: u32, height: u32, tick: Signal<u32>) -> El {
    stretching()
        .width(width as f32)
        .height(height as f32)
        .bg(rgba(0x101014ff))
        .column()
        .scroll_y()
        .scroll_offset(move || [0.0, tick.get() as f32 * 3.0])
        .children(
            (0..1000)
                .map(|i| {
                    stretching()
                        .row()
                        .gap(12.0)
                        .height(36.0)
                        .shrink(0.0)
                        .padding_xy(12.0, 8.0)
                        .bg(rgba(if i % 2 == 0 { 0x1a1a24ff } else { 0x15151cff }))
                        .radius(6.0)
                        .children((
                            stretching().width(20.0).height(20.0).radius(10.0).bg(rgba(0x4eaed0ff)),
                            text(format!("List item {i} with some text")).size(14.0).color(rgba(0xe5e5e5ff)),
                        ))
                })
                .collect::<Vec<_>>(),
        )
}

#[derive(Default)]
struct Stat {
    v: Vec<f64>,
}

impl Stat {
    fn new(cap: usize) -> Self {
        Self { v: Vec::with_capacity(cap) }
    }
    fn json(&mut self) -> String {
        if self.v.is_empty() {
            return "null".into();
        }
        self.v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let at = |q: f64| self.v[((self.v.len() - 1) as f64 * q).round() as usize];
        format!("{{\"min\":{:.3},\"p50\":{:.3},\"p95\":{:.3},\"max\":{:.3}}}", self.v[0], at(0.5), at(0.95), self.v[self.v.len() - 1])
    }
}

/// What the frames of one emission path wrote: how many, pixel bytes, escape bytes.
#[derive(Default)]
struct EmitTotals {
    frames: u64,
    payload: u64,
    kitty: u64,
}

impl EmitTotals {
    fn add(&mut self, stats: &NativePresentationStats) {
        self.frames += 1;
        self.payload += stats.payload_bytes;
        self.kitty += stats.kitty_bytes_emitted;
    }

    /// `frames` is the measured frame count, the divisor of the per-frame figures (a frame that
    /// emitted nothing counts as zero bytes, which is what it cost the terminal).
    fn json(&self, frames: usize) -> String {
        format!(
            "{{\"frames\":{},\"payloadBytes\":{},\"kittyBytes\":{},\"payloadBytesPerFrame\":{:.0},\"payloadBytesPerPathFrame\":{:.0}}}",
            self.frames,
            self.payload,
            self.kitty,
            self.payload as f64 / frames as f64,
            self.payload as f64 / self.frames.max(1) as f64
        )
    }
}

fn png(path: &str, rgba: &[u8], w: usize, h: usize, scale: usize) {
    use std::io::Write;
    let (ow, oh) = (w / scale, h / scale);
    let mut raw = Vec::with_capacity((ow * 4 + 1) * oh);
    for y in 0..oh {
        raw.push(0);
        for x in 0..ow {
            let mut acc = [0u32; 4];
            for dy in 0..scale {
                for dx in 0..scale {
                    let o = ((y * scale + dy) * w + x * scale + dx) * 4;
                    for c in 0..4 {
                        acc[c] += rgba[o + c] as u32;
                    }
                }
            }
            raw.extend(acc.iter().map(|&a| (a / (scale * scale) as u32) as u8));
        }
    }
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    z.write_all(&raw).unwrap();
    let data = z.finish().unwrap();
    let mut crc_table = [0u32; 256];
    for (n, slot) in crc_table.iter_mut().enumerate() {
        let mut c = n as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xedb88320 ^ (c >> 1) } else { c >> 1 };
        }
        *slot = c;
    }
    let crc = |bytes: &[u8]| !bytes.iter().fold(!0u32, |c, &b| crc_table[((c ^ b as u32) & 0xff) as usize] ^ (c >> 8));
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8; 4], body: &[u8]| {
        out.extend((body.len() as u32).to_be_bytes());
        let mut b = kind.to_vec();
        b.extend(body);
        out.extend(&b);
        out.extend(crc(&b).to_be_bytes());
    };
    let mut ihdr = Vec::new();
    ihdr.extend((ow as u32).to_be_bytes());
    ihdr.extend((oh as u32).to_be_bytes());
    ihdr.extend([8, 6, 0, 0, 0]);
    chunk(b"IHDR", &ihdr);
    chunk(b"IDAT", &data);
    chunk(b"IEND", &[]);
    std::fs::write(path, out).unwrap();
}

/// Cost of building the font system: `Context::new`, the first text measure (which scans the
/// system fonts into the font database), and a second measure of other text (warm). Run it in a
/// fresh process per sample. Pipeline warm-up happens on a background thread after `Context::new`.
fn startup_probe_json() -> String {
    use vexart_core::{Context, ContextConfig, Output};
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1e3;
    let t = Instant::now();
    let mut core = Context::new(ContextConfig { transport: TransportMode::Direct, output: Output::Discard, ..ContextConfig::default() }).expect("an adapter");
    let context_new = ms(t);
    let t = Instant::now();
    let _ = core.measure_text("hello", &["sans-serif"], 14.0, 400, false);
    let first_measure = ms(t);
    let t = Instant::now();
    let _ = core.measure_text("a second, different string", &["sans-serif"], 16.0, 700, false);
    let second_measure = ms(t);
    format!("{{\"contextNewMs\":{context_new:.2},\"firstMeasureTextMs\":{first_measure:.2},\"secondMeasureTextMs\":{second_measure:.2}}}")
}

/// Cost of copying one `width` x `height` RGBA frame (what the mapped GPU buffer -> SHM step does),
/// `frames` times each: heap to heap, into one reused shared-memory mapping, and into a fresh
/// segment per frame (shm_open, ftruncate, mmap, copy, munmap, unlink).
fn memcpy_probe_json(width: u32, height: u32, frames: usize) -> String {
    let len = width as usize * height as usize * 4;
    let src = vec![0xABu8; len];
    let stat = |f: &mut dyn FnMut()| {
        let mut s = Stat::new(frames);
        (0..frames + 5).for_each(|i| {
            let t = Instant::now();
            f();
            if i >= 5 {
                s.v.push(t.elapsed().as_secs_f64() * 1e3);
            }
        });
        s.json()
    };
    let mut heap = vec![0u8; len];
    let heap_json = stat(&mut || heap.copy_from_slice(&src));
    let name = std::ffi::CString::new(format!("/vexart-memcpy-{}", std::process::id())).expect("no NUL");
    // SAFETY: plain POSIX calls on a segment this function creates, sizes, maps for `len` bytes and unlinks.
    let map = |name: &std::ffi::CStr| unsafe {
        let fd = libc::shm_open(name.as_ptr(), libc::O_CREAT | libc::O_RDWR, 0o600);
        assert!(fd >= 0 && libc::ftruncate(fd, len as libc::off_t) == 0, "shm segment");
        let ptr = libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, fd, 0);
        assert!(ptr != libc::MAP_FAILED, "mmap");
        libc::close(fd);
        ptr as *mut u8
    };
    let ptr = map(&name);
    // SAFETY: `ptr` maps `len` writable bytes until the munmap below.
    let reused_json = stat(&mut || unsafe { std::ptr::copy_nonoverlapping(src.as_ptr(), ptr, len) });
    // SAFETY: unmaps the mapping created above, once, and removes the segment (a segment can be
    // sized only once on macOS, so the fresh runs below need the name free).
    unsafe {
        libc::munmap(ptr as *mut _, len);
        libc::shm_unlink(name.as_ptr());
    }
    let fresh_json = stat(&mut || {
        let ptr = map(&name);
        // SAFETY: `ptr` maps `len` writable bytes until the munmap that follows.
        unsafe {
            std::ptr::copy_nonoverlapping(src.as_ptr(), ptr, len);
            libc::munmap(ptr as *mut _, len);
            libc::shm_unlink(name.as_ptr());
        }
    });
    format!("{{\"bytes\":{len},\"frames\":{frames},\"heapToHeapMs\":{heap_json},\"reusedShmMs\":{reused_json},\"freshShmMs\":{fresh_json}}}")
}

/// The terminal's side of a `t=s` transfer, run as `--shm-consumer`: for each segment name read
/// from stdin, map it read-only, copy its bytes out, unmap, close and unlink it.
pub(crate) fn shm_consumer() {
    use std::io::BufRead;
    let mut copy = Vec::<u8>::new();
    for line in std::io::stdin().lock().lines() {
        let Ok(name) = line else { return };
        let Ok(name) = std::ffi::CString::new(name) else { continue };
        // SAFETY: plain POSIX calls on a descriptor and a mapping this loop owns and releases
        // before the next iteration; the copy stays within the `fstat` size of the mapping.
        unsafe {
            let fd = libc::shm_open(name.as_ptr(), libc::O_RDONLY, 0);
            if fd < 0 {
                continue;
            }
            let mut st: libc::stat = std::mem::zeroed();
            if libc::fstat(fd, &mut st) == 0 && st.st_size > 0 {
                let len = st.st_size as usize;
                let map = libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_SHARED, fd, 0);
                if map != libc::MAP_FAILED {
                    copy.resize(len, 0);
                    std::ptr::copy_nonoverlapping(map.cast::<u8>(), copy.as_mut_ptr(), len);
                    libc::munmap(map, len);
                }
            }
            libc::close(fd);
            libc::shm_unlink(name.as_ptr());
        }
    }
}

/// Patch escapes (`a=f` edits asking for no reply) the emulated terminal has seen: how many
/// rectangles the engine sent.
pub(crate) static PATCH_ESCAPES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// A `Write` sink standing in for the terminal: it finds the `t=s` Kitty escapes in what the
/// engine writes and forwards each segment name to the consumer process.
pub(crate) struct RingSimSink {
    pub(crate) pending: Vec<u8>,
    pub(crate) consumer: std::process::ChildStdin,
    /// What the emulated terminal answers (see `Replies`); the benchmark feeds it to the engine
    /// the way the run loop feeds what a terminal sends on stdin.
    pub(crate) replies: Replies,
}

/// The bytes an emulated terminal has answered and the engine has not read yet.
pub(crate) type Replies = std::sync::Arc<std::sync::Mutex<Vec<u8>>>;

/// A terminal answers a graphics command that asks for replies (`q` absent or 0) with
/// `ESC _ G i=<id> ; OK ESC \`; the capability probe is such a command (an `a=f` frame edit), the
/// patches that follow it are sent with `q=1` and get no answer. Only `a=f` is answered here: it is
/// the one command whose support is in question, and the frames' own `a=T` would otherwise fill the
/// reply buffer for nothing.
fn terminal_reply(header: &[u8]) -> Option<Vec<u8>> {
    let key = |name: &[u8]| header.split(|&c| c == b',').find_map(|kv| kv.strip_prefix(name)?.strip_prefix(b"="));
    let quiet = key(b"q").unwrap_or(b"0");
    if key(b"a") != Some(b"f") || quiet != b"0" {
        return None;
    }
    let id = key(b"i")?;
    let mut reply = b"\x1b_Gi=".to_vec();
    reply.extend_from_slice(id);
    reply.extend_from_slice(b";OK\x1b\\");
    Some(reply)
}

fn b64_decode(text: &[u8]) -> Vec<u8> {
    let val = |c: u8| match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    };
    let (mut out, mut acc, mut bits) = (Vec::new(), 0u32, 0u32);
    for v in text.iter().filter_map(|&c| val(c)) {
        acc = acc << 6 | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    out
}

impl std::io::Write for RingSimSink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.pending.extend_from_slice(buf);
        while let Some(start) = self.pending.windows(3).position(|w| w == b"\x1b_G") {
            let Some(end) = self.pending[start..].windows(2).position(|w| w == b"\x1b\\").map(|e| start + e) else { break };
            let body = &self.pending[start + 3..end];
            if let Some(semi) = body.iter().position(|&c| c == b';') {
                let (header, payload) = (&body[..semi], &body[semi + 1..]);
                if header.split(|&c| c == b',').any(|kv| kv == b"a=f") && header.split(|&c| c == b',').any(|kv| kv == b"q=1") {
                    PATCH_ESCAPES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
                if let Some(reply) = terminal_reply(header) {
                    self.replies.lock().expect("replies").extend_from_slice(&reply);
                }
                if header.split(|&c| c == b',').any(|kv| kv == b"t=s") {
                    let mut name = b64_decode(payload);
                    name.push(b'\n');
                    self.consumer.write_all(&name)?;
                }
            }
            self.pending.drain(..end + 2);
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// How a run reaches the terminal: `--emit partial` (the default) is what a real terminal gets once
/// it has answered the capability probe (dirty rectangles as `a=f` patches), `--emit full` sends
/// every frame whole (what a terminal that does not answer gets). The environment's
/// `VEXART_PARTIAL_EMIT` does not apply here: the flag decides.
///
/// The probe is honest where something can answer it: with `--output ring-sim` the emulated
/// terminal (`RingSimSink`) replies like a terminal and the benchmark feeds the reply to the engine
/// as the run loop does with stdin; with `--output stdout` the real terminal answers. With
/// `--output discard` nothing is there to answer, so the mode is armed through the supported
/// override (`VEXART_PARTIAL_EMIT=force`: no probe).
fn emit_config(emit: &str, output: &str, policy: DamagePolicy) -> AppConfig {
    let mut config = AppConfig::from_env();
    config.partial_emit = (emit == "partial").then_some(PartialEmit { probe: output != "discard", policy });
    // tmux is a property of the terminal that is there: a headless run has none.
    config.full_frames_only &= output == "stdout";
    config
}

/// How the engine came to send patches (or not): `none` for `--emit full`, `probe` when a terminal
/// (real or emulated) answered the capability probe, `forced` when the probe was skipped.
fn arming(emit: &str, output: &str) -> &'static str {
    match (emit, output) {
        ("full", _) => "none",
        (_, "discard") => "forced",
        _ => "probe",
    }
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--shm-consumer") {
        return shm_consumer();
    }
    let t_start = Instant::now();
    let mut args = std::env::args().skip(1);
    let (mut frames, mut warmup) = (300usize, 10usize);
    let (mut transport, mut output, mut scene) = ("shm".to_string(), "discard".to_string(), "dashboard".to_string());
    let mut size = "1920x1080".to_string();
    let (mut png_path, mut json_path, mut png_scale) = (None, None, 2usize);
    let mut dsr = false;
    let mut png_tick = None::<u32>;
    let (mut startup_probe, mut memcpy_probe_flag) = (false, false);
    let mut emit = "partial".to_string();
    let mut policy = DamagePolicy::default();
    let (mut rects, mut side) = (8usize, 128u32);
    while let Some(a) = args.next() {
        let mut val = || args.next().expect("flag needs a value");
        match a.as_str() {
            "--frames" => frames = val().parse().unwrap(),
            "--warmup" => warmup = val().parse().unwrap(),
            "--transport" => transport = val(),
            "--output" => output = val(),
            "--emit" => emit = val(),
            "--scene" => scene = val(),
            "--size" => size = val(),
            "--png" => png_path = Some(val()),
            "--png-scale" => png_scale = val().parse().unwrap(),
            "--json" => json_path = Some(val()),
            "--png-tick" => png_tick = Some(val().parse().unwrap()),
            "--dsr" => dsr = true,
            "--startup" => startup_probe = true,
            "--memcpy" => memcpy_probe_flag = true,
            "--rects" => rects = val().parse().unwrap(),
            "--side" => side = val().parse().unwrap(),
            "--rect-ns" => policy.rect_ns = val().parse().unwrap(),
            "--patch-ps" => policy.patch_pixel_ps = val().parse().unwrap(),
            "--full-ps" => policy.full_pixel_ps = val().parse().unwrap(),
            other => panic!("unknown flag {other}"),
        }
    }
    let stdout_mode = output == "stdout";
    assert!(matches!(emit.as_str(), "partial" | "full"), "--emit takes partial|full, not {emit}");
    if startup_probe || memcpy_probe_flag {
        let (w, h) = size.split_once('x').expect("--size WxH");
        let (w, h): (u32, u32) = (w.parse().expect("width"), h.parse().expect("height"));
        println!("{}", if startup_probe { startup_probe_json() } else { memcpy_probe_json(w, h, frames) });
        return;
    }
    let (width, height) = if size == "auto" {
        let s = term::size().expect("no terminal size");
        (s.px_width.max(1), s.px_height.max(1))
    } else {
        let (w, h) = size.split_once('x').expect("--size WxH");
        (w.parse().unwrap(), h.parse().unwrap())
    };
    let _guard = stdout_mode.then(TermGuard::enter);
    let mut consumer_child = None;
    let replies = Replies::default();
    let presentation = if stdout_mode {
        Presentation::Stdout
    } else if output == "ring-sim" {
        let mut child = std::process::Command::new(std::env::current_exe().expect("current exe"))
            .arg("--shm-consumer")
            .stdin(std::process::Stdio::piped())
            .spawn()
            .expect("spawn the shm consumer");
        let consumer = child.stdin.take().expect("consumer stdin");
        consumer_child = Some(child);
        Presentation::Writer(Box::new(RingSimSink { pending: Vec::new(), consumer, replies: replies.clone() }))
    } else {
        Presentation::Discard
    };

    let tick_cell = std::cell::Cell::new(None::<Signal<u32>>);
    let lines_cell = std::cell::RefCell::new(Vec::<Signal<String>>::new());
    let mut app = App::new(
        AppConfig {
            width,
            height,
            transport: if transport == "direct" { TransportMode::Direct } else { TransportMode::Shm },
            presentation,
            ..emit_config(&emit, &output, policy)
        },
        || match scene.as_str() {
            "text-heavy" => {
                let sigs: Vec<Signal<String>> = (0..TEXT_LINES).map(|i| create_signal(line_value(i, 0))).collect();
                let el = text_heavy(width, height, &sigs);
                *lines_cell.borrow_mut() = sigs;
                el
            }
            "corners" | "scatter8" | "blocks45" | "scatter" => {
                let tick = create_signal(0u32);
                tick_cell.set(Some(tick));
                widgets(width, height, tick, &scattered_boxes(&scene, width, height, rects, side))
            }
            "heavy-bg" | "long-list" | "shadows" | "blur-small" | "blur-medium" | "blur-large" | "blur-regions" | "surface-blur-4" | "surface-blur-12" | "surface-mixed" => {
                let tick = create_signal(0u32);
                tick_cell.set(Some(tick));
                match scene.as_str() {
                    "heavy-bg" => heavy_bg(width, height, tick),
                    "long-list" => long_list(width, height, tick),
                    "shadows" => shadows(width, height, tick, 400),
                    "blur-small" => blur(width, height, tick, 4.0, 4),
                    "blur-medium" => blur(width, height, tick, 16.0, 4),
                    "blur-large" => blur(width, height, tick, 48.0, 4),
                    "surface-blur-4" => surface_filters(width, height, tick, 4, false),
                    "surface-blur-12" => surface_filters(width, height, tick, 12, false),
                    "surface-mixed" => surface_filters(width, height, tick, 12, true),
                    _ => blur(width, height, tick, 16.0, 12),
                }
            }
            // Dirty every frame but pixel-identical: a fully transparent box changes size with the
            // tick, so each frame is laid out, painted and read back, and no pixel differs. With
            // `--emit full` that is the frame an identical-payload skip exists for.
            "dashboard-identical" => {
                let tick = create_signal(0u32);
                tick_cell.set(Some(tick));
                dashboard(width, height, None).child(
                    stretching().absolute(0.0, 0.0).width(move || pct(10.0 + (tick.get() % 2) as f32)).height(8.0).bg(rgba(0)),
                )
            }
            _ => {
                let tick = (scene != "dashboard-static").then(|| create_signal(0u32));
                tick_cell.set(tick);
                dashboard(width, height, tick)
            }
        },
    )
    .expect("app");
    let lines = lines_cell.into_inner();
    let tick = tick_cell.get();
    let mem_init = sys::memory();

    let mutate = |app: &App, n: usize| app.in_root(|| {
        if scene == "text-heavy" {
            let line = n % TEXT_LINES;
            lines[line].set(line_value(line, n + 1));
        } else if let Some(tick) = tick {
            batch(|| tick.set(n as u32 + 1));
        }
    });

    // The status reply wait reads the terminal's input; the engine must still see what else the
    // terminal says (the partial-emission probe answer), as the run loop does.
    let roundtrip = |app: &mut App| {
        let mut input = Vec::new();
        assert!(term::dsr_roundtrip_observing(10_000, &mut input), "no status reply");
        app.core().observe_terminal_input(&input);
    };
    let ring = app.uses_shm_ring();
    let sim = output == "ring-sim";
    let drain = |app: &App| {
        if !ring {
            return;
        }
        let deadline = Instant::now();
        while !app.shm_ring_drained() {
            assert!(deadline.elapsed().as_secs() < 10, "shm ring did not drain");
            // A consumer in another process unlinks on its own schedule; sleeping keeps this wait
            // from burning the CPU the figures count.
            if sim {
                std::thread::sleep(std::time::Duration::from_micros(20));
            } else {
                std::thread::yield_now();
            }
        }
    };

    // What the emulated terminal answered (the probe's reply) reaches the engine the way the run
    // loop hands it what a terminal sends on stdin.
    let pump = |app: &mut App| {
        let bytes = std::mem::take(&mut *replies.lock().expect("replies"));
        if !bytes.is_empty() {
            app.core().observe_terminal_input(&bytes);
        }
    };

    // First frame: process start (after arg parsing) to the first presented frame.
    let first = app.frame().expect("frame").expect("first frame must draw");
    if dsr {
        roundtrip(&mut app);
    }
    drain(&app);
    pump(&mut app);
    let startup_ms = t_start.elapsed().as_secs_f64() * 1e3;
    let mem_first = sys::memory();

    for n in 1..=warmup {
        mutate(&app, n);
        app.frame().expect("frame");
        if dsr {
            roundtrip(&mut app);
        }
        drain(&app);
        pump(&mut app);
    }
    let mem_warm = sys::memory();

    let (mut s_total, mut s_layout, mut s_build, mut s_submit, mut s_present, mut s_e2e) =
        (Stat::new(frames), Stat::new(frames), Stat::new(frames), Stat::new(frames), Stat::new(frames), Stat::new(frames));
    let (mut s_readback, mut s_encode, mut s_shm, mut s_write) = (Stat::new(frames), Stat::new(frames), Stat::new(frames), Stat::new(frames));
    let (mut batches, mut glyphs, mut payload) = (0u32, 0u32, 0u64);
    let mut segments = 0u32;
    let mut phase_allocs = [0u64; 4];
    let (mut emitted, mut skipped) = (0usize, 0usize);
    // Frames sent as patches and frames sent whole: how many, and the pixel bytes and escape bytes each wrote.
    let (mut patch, mut whole) = (EmitTotals::default(), EmitTotals::default());
    let (mut s_payload, mut s_kitty) = (Stat::new(frames), Stat::new(frames));
    let allocs_before = allocs();
    #[cfg(feature = "count-alloc")]
    let trace = std::env::var_os("VEXART_ALLOC_TRACE").is_some();
    #[cfg(feature = "count-alloc")]
    vexart_rs::alloc_count::trace_arm(trace);
    let escapes0 = PATCH_ESCAPES.load(std::sync::atomic::Ordering::Relaxed);
    let (cpu0, wall0) = (sys::cpu_times(), Instant::now());
    let gpu0 = app.core().gpu_stats();
    for n in 0..frames {
        let t = Instant::now();
        mutate(&app, warmup + 1 + n);
        match app.frame().expect("frame") {
            Some(ft) => {
                emitted += 1;
                let total = t.elapsed().as_secs_f64() * 1e3;
                s_total.v.push(total);
                s_layout.v.push(ft.layout_ns as f64 / 1e6);
                s_build.v.push(ft.build_ns as f64 / 1e6);
                s_submit.v.push(ft.submit_ns as f64 / 1e6);
                s_present.v.push(ft.present_ns as f64 / 1e6);
                let stats = app.last_present_stats();
                s_readback.v.push(stats.readback_us as f64 / 1e3);
                s_encode.v.push(stats.encode_us as f64 / 1e3);
                s_shm.v.push(stats.shm_prepare_us as f64 / 1e3);
                s_write.v.push(stats.write_us as f64 / 1e3);
                s_payload.v.push(stats.payload_bytes as f64);
                s_kitty.v.push(stats.kitty_bytes_emitted as f64);
                let path = if stats.mode == NativePresentationStats::MODE_REGION { &mut patch } else { &mut whole };
                path.add(&stats);
                (batches, glyphs, payload) = (ft.batches, ft.glyphs, ft.payload_bytes);
                segments = ft.segments;
                for (acc, a) in phase_allocs.iter_mut().zip(ft.allocs) {
                    *acc += a as u64;
                }
                if dsr {
                    roundtrip(&mut app);
                    s_e2e.v.push(t.elapsed().as_secs_f64() * 1e3);
                }
            }
            None => skipped += 1,
        }
        drain(&app);
        pump(&mut app);
    }
    let (cpu1, wall) = (sys::cpu_times(), wall0.elapsed().as_secs_f64());
    let gpu = app.core().gpu_stats().since(gpu0);
    let per_frame = |n: u64| n as f64 / frames as f64;
    let (cpu_user, cpu_sys) = (cpu1.0 - cpu0.0, cpu1.1 - cpu0.1);
    let allocs_per_frame = (allocs() - allocs_before) as f64 / frames as f64;
    #[cfg(feature = "count-alloc")]
    if trace {
        vexart_rs::alloc_count::trace_arm(false);
        vexart_rs::alloc_count::trace_report(&scene, frames as u64, 25);
    }
    let mem_end = sys::memory();
    let peak = sys::peak_rss();
    let status = format!("{:?}", app.core().partial_emit_status());
    let resources = app.core().resource_stats().map(|r| r.to_json()).unwrap_or_default();

    if let Some(path) = &png_path {
        if let (Some(n), Some(tick)) = (png_tick, tick) {
            app.in_root(|| tick.set(n));
        }
        let pixels = app.render_rgba().expect("render");
        png(path, &pixels, width as usize, height as usize, png_scale);
    }
    if std::env::var_os("VEXART_SEGDUMP").is_some() {
        for (i, seg) in app.paint().segments().iter().enumerate() {
            let kinds: Vec<(u16, u32)> = seg.commands.commands().map(|c| (c.kind, c.count)).collect();
            eprintln!("segment {i}: scissor {:?} texts {} batches {:?}", seg.scissor, seg.texts.len(), kinds);
        }
    }
    let nodes = app.tree().len();

    let mb = |b: u64| b as f64 / 1048576.0;
    let json = format!(
        "{{\"frontend\":\"vexart-rs\",\"scene\":\"{scene}\",\"size\":\"{width}x{height}\",\"transport\":\"{transport}\",\"output\":\"{output}\",\"endToEnd\":{dsr},\
\"scope\":\"{}\",\"frames\":{frames},\"warmup\":{warmup},\"emit\":\"{emit}\",\"arming\":\"{}\",\"partialStatus\":\"{status}\",\"framesEmitted\":{emitted},\"framesSkipped\":{skipped},\"nodes\":{nodes},\
\"startupToFirstFrameMs\":{startup_ms:.1},\"firstFrameMs\":{{\"layout\":{:.2},\"build\":{:.2},\"submit\":{:.2},\"present\":{:.2}}},\
\"frameMs\":{{\"total\":{},\"layout\":{},\"build\":{},\"submit\":{},\"present\":{},\"e2e\":{}}},\
\"presentMs\":{{\"readback\":{},\"encode\":{},\"shmPrepare\":{},\"write\":{}}},\
\"cpu\":{{\"msPerFrame\":{:.3},\"userMsPerFrame\":{:.3},\"sysMsPerFrame\":{:.3},\"wallMsPerFrame\":{:.3},\"cores\":{:.3}}},\
\"emitted\":{{\"patch\":{},\"full\":{},\"payloadBytes\":{},\"kittyBytes\":{}}},\
\"batches\":{batches},\"segments\":{segments},\"glyphs\":{glyphs},\"payloadBytes\":{payload},\
\"allocsPerFrame\":{allocs_per_frame:.1},\"allocsPerFramePhases\":{{\"layout\":{:.1},\"build\":{:.1},\"submit\":{:.1},\"present\":{:.1}}},\
\"rssMb\":{{\"afterInit\":{:.0},\"afterFirstFrame\":{:.0},\"afterWarmup\":{:.0},\"end\":{:.0},\"peak\":{:.0}}},\
\"footprintMb\":{{\"afterInit\":{:.0},\"afterFirstFrame\":{:.0},\"afterWarmup\":{:.0},\"end\":{:.0}}},\
\"gpuPerFrame\":{{\"submits\":{:.2},\"renderPasses\":{:.2},\"computePasses\":{:.2},\"uploads\":{:.2},\"uploadBytes\":{:.0}}},\
\"gpuResources\":{resources}}}",
        if dsr { "end-to-end (consumer status reply)" } else { "producer-only (no consumer)" },
        arming(&emit, &output),
        first.layout_ns as f64 / 1e6, first.build_ns as f64 / 1e6, first.submit_ns as f64 / 1e6, first.present_ns as f64 / 1e6,
        s_total.json(), s_layout.json(), s_build.json(), s_submit.json(), s_present.json(), s_e2e.json(),
        s_readback.json(), s_encode.json(), s_shm.json(), s_write.json(),
        (cpu_user + cpu_sys) * 1e3 / frames as f64, cpu_user * 1e3 / frames as f64, cpu_sys * 1e3 / frames as f64, wall * 1e3 / frames as f64, (cpu_user + cpu_sys) / wall,
        patch.json(frames), whole.json(frames), s_payload.json(), s_kitty.json(),
        phase_allocs[0] as f64 / frames as f64, phase_allocs[1] as f64 / frames as f64, phase_allocs[2] as f64 / frames as f64, phase_allocs[3] as f64 / frames as f64,
        mb(mem_init.0), mb(mem_first.0), mb(mem_warm.0), mb(mem_end.0), mb(peak),
        mb(mem_init.1), mb(mem_first.1), mb(mem_warm.1), mb(mem_end.1),
        per_frame(gpu.submits), per_frame(gpu.render_passes), per_frame(gpu.compute_passes), per_frame(gpu.uploads), per_frame(gpu.upload_bytes),
    );
    drop(app);
    if let Some(mut child) = consumer_child {
        let _ = child.wait();
        // SAFETY: `getrusage` fills the zeroed struct it is given.
        let usage = unsafe {
            let mut usage: libc::rusage = std::mem::zeroed();
            libc::getrusage(libc::RUSAGE_CHILDREN, &mut usage);
            usage
        };
        let ms = |t: libc::timeval| (t.tv_sec as f64 * 1e3 + t.tv_usec as f64 / 1e3) / (frames + warmup + 1) as f64;
        eprintln!("consumer (emulated terminal) cpu per frame: user {:.3} ms, sys {:.3} ms", ms(usage.ru_utime), ms(usage.ru_stime));
        let escapes = PATCH_ESCAPES.load(std::sync::atomic::Ordering::Relaxed) - escapes0;
        eprintln!("patch escapes (rectangles) per patch frame: {:.2}", escapes as f64 / patch.frames.max(1) as f64);
    }
    match json_path {
        Some(p) => std::fs::write(p, json).unwrap(),
        None if stdout_mode => eprintln!("VEXART_RS_JSON {json}"),
        None => println!("{json}"),
    }
}
