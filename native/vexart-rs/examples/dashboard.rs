//! Benchmark scenes (TypeScript `frame-breakdown` equivalents) and headless driver.
//!
//! cargo run --release -p vexart-rs --example dashboard -- --frames 200 --transport shm --output discard
//!
//! Flags: --scene dashboard|text-heavy  --frames N  --warmup N  --transport shm|direct
//!        --output discard|stdout  --dsr (wait for the consumer's status reply after each frame)
//!        --size WxH|auto  --png PATH [--png-scale N] [--png-tick N]  --json PATH

use std::time::Instant;
use vexart_core::TransportMode;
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

fn main() {
    let t_start = Instant::now();
    let mut args = std::env::args().skip(1);
    let (mut frames, mut warmup) = (300usize, 10usize);
    let (mut transport, mut output, mut scene) = ("shm".to_string(), "discard".to_string(), "dashboard".to_string());
    let mut size = "1920x1080".to_string();
    let (mut png_path, mut json_path, mut png_scale) = (None, None, 2usize);
    let mut dsr = false;
    let mut png_tick = None::<u32>;
    while let Some(a) = args.next() {
        let mut val = || args.next().expect("flag needs a value");
        match a.as_str() {
            "--frames" => frames = val().parse().unwrap(),
            "--warmup" => warmup = val().parse().unwrap(),
            "--transport" => transport = val(),
            "--output" => output = val(),
            "--scene" => scene = val(),
            "--size" => size = val(),
            "--png" => png_path = Some(val()),
            "--png-scale" => png_scale = val().parse().unwrap(),
            "--json" => json_path = Some(val()),
            "--png-tick" => png_tick = Some(val().parse().unwrap()),
            "--dsr" => dsr = true,
            other => panic!("unknown flag {other}"),
        }
    }
    let stdout_mode = output == "stdout";
    let (width, height) = if size == "auto" {
        let s = term::size().expect("no terminal size");
        (s.px_width.max(1), s.px_height.max(1))
    } else {
        let (w, h) = size.split_once('x').expect("--size WxH");
        (w.parse().unwrap(), h.parse().unwrap())
    };
    let _guard = stdout_mode.then(TermGuard::enter);

    let tick_cell = std::cell::Cell::new(None::<Signal<u32>>);
    let lines_cell = std::cell::RefCell::new(Vec::<Signal<String>>::new());
    let mut app = App::new(
        AppConfig {
            width,
            height,
            transport: if transport == "direct" { TransportMode::Direct } else { TransportMode::Shm },
            presentation: if stdout_mode { Presentation::Stdout } else { Presentation::Discard },
            // Partial emission follows VEXART_PARTIAL_EMIT: on by default, 0|false|off opt out, force skips the probe.
            ..AppConfig::from_env()
        },
        || match scene.as_str() {
            "text-heavy" => {
                let sigs: Vec<Signal<String>> = (0..TEXT_LINES).map(|i| create_signal(line_value(i, 0))).collect();
                let el = text_heavy(width, height, &sigs);
                *lines_cell.borrow_mut() = sigs;
                el
            }
            "heavy-bg" | "long-list" => {
                let tick = create_signal(0u32);
                tick_cell.set(Some(tick));
                if scene == "heavy-bg" { heavy_bg(width, height, tick) } else { long_list(width, height, tick) }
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
    let drain = |app: &App| {
        if !ring {
            return;
        }
        let deadline = Instant::now();
        while !app.shm_ring_drained() {
            assert!(deadline.elapsed().as_secs() < 10, "shm ring did not drain");
            std::thread::yield_now();
        }
    };

    // First frame: process start (after arg parsing) to the first presented frame.
    let first = app.frame().expect("frame").expect("first frame must draw");
    if dsr {
        roundtrip(&mut app);
    }
    drain(&app);
    let startup_ms = t_start.elapsed().as_secs_f64() * 1e3;
    let mem_first = sys::memory();

    for n in 1..=warmup {
        mutate(&app, n);
        app.frame().expect("frame");
        if dsr {
            roundtrip(&mut app);
        }
        drain(&app);
    }
    let mem_warm = sys::memory();

    let (mut s_total, mut s_layout, mut s_build, mut s_submit, mut s_present, mut s_e2e) =
        (Stat::new(frames), Stat::new(frames), Stat::new(frames), Stat::new(frames), Stat::new(frames), Stat::new(frames));
    let (mut batches, mut glyphs, mut payload) = (0u32, 0u32, 0u64);
    let mut segments = 0u32;
    let mut phase_allocs = [0u64; 4];
    let (mut emitted, mut skipped) = (0usize, 0usize);
    let allocs_before = allocs();
    #[cfg(feature = "count-alloc")]
    let trace = std::env::var_os("VEXART_ALLOC_TRACE").is_some();
    #[cfg(feature = "count-alloc")]
    vexart_rs::alloc_count::trace_arm(trace);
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
    }
    let allocs_per_frame = (allocs() - allocs_before) as f64 / frames as f64;
    #[cfg(feature = "count-alloc")]
    if trace {
        vexart_rs::alloc_count::trace_arm(false);
        vexart_rs::alloc_count::trace_report(&scene, frames as u64, 25);
    }
    let mem_end = sys::memory();
    let peak = sys::peak_rss();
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
\"scope\":\"{}\",\"frames\":{frames},\"warmup\":{warmup},\"framesEmitted\":{emitted},\"framesSkipped\":{skipped},\"nodes\":{nodes},\
\"startupToFirstFrameMs\":{startup_ms:.1},\"firstFrameMs\":{{\"layout\":{:.2},\"build\":{:.2},\"submit\":{:.2},\"present\":{:.2}}},\
\"frameMs\":{{\"total\":{},\"layout\":{},\"build\":{},\"submit\":{},\"present\":{},\"e2e\":{}}},\
\"batches\":{batches},\"segments\":{segments},\"glyphs\":{glyphs},\"payloadBytes\":{payload},\
\"allocsPerFrame\":{allocs_per_frame:.1},\"allocsPerFramePhases\":{{\"layout\":{:.1},\"build\":{:.1},\"submit\":{:.1},\"present\":{:.1}}},\
\"rssMb\":{{\"afterInit\":{:.0},\"afterFirstFrame\":{:.0},\"afterWarmup\":{:.0},\"end\":{:.0},\"peak\":{:.0}}},\
\"footprintMb\":{{\"afterInit\":{:.0},\"afterFirstFrame\":{:.0},\"afterWarmup\":{:.0},\"end\":{:.0}}},\
\"gpuResources\":{resources}}}",
        if dsr { "end-to-end (consumer status reply)" } else { "producer-only (no consumer)" },
        first.layout_ns as f64 / 1e6, first.build_ns as f64 / 1e6, first.submit_ns as f64 / 1e6, first.present_ns as f64 / 1e6,
        s_total.json(), s_layout.json(), s_build.json(), s_submit.json(), s_present.json(), s_e2e.json(),
        phase_allocs[0] as f64 / frames as f64, phase_allocs[1] as f64 / frames as f64, phase_allocs[2] as f64 / frames as f64, phase_allocs[3] as f64 / frames as f64,
        mb(mem_init.0), mb(mem_first.0), mb(mem_warm.0), mb(mem_end.0), mb(peak),
        mb(mem_init.1), mb(mem_first.1), mb(mem_warm.1), mb(mem_end.1),
    );
    drop(app);
    match json_path {
        Some(p) => std::fs::write(p, json).unwrap(),
        None if stdout_mode => eprintln!("VEXART_RS_JSON {json}"),
        None => println!("{json}"),
    }
}
