//! Presentation/readback probe: draws a 1080p dashboard-like scene that changes every frame,
//! presents it through `Context::emit_frame*`, and reports the per-stage time of
//! `NativePresentationStats`, allocation counts and the process footprint.
//!
//! cargo run --release -p vexart-core --example present_probe -- [--transport shm|direct]
//!     [--frames N] [--warmup N] [--size WxH] [--ring] [--pipe] [--idle-ms N]
//!
//! Output is discarded (or, with `--ring`, SHM segments are unlinked as a terminal would; with
//! `--pipe`, a thread drains a pipe), so these are producer-only numbers.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use vexart_core::*;

struct Counting;
static ALLOCS: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Relaxed);
        BYTES.fetch_add(layout.size() as u64, Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCS.fetch_add(1, Relaxed);
        BYTES.fetch_add(new_size as u64, Relaxed);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}
/// A stand-in terminal sink: unlinks the SHM segments named in `t=s` escapes the way a terminal
/// does after reading them, and otherwise swallows the stream.
struct UnlinkSink;
impl std::io::Write for UnlinkSink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        use base64::Engine as _;
        let mut rest = buf;
        while let Some(at) = rest.windows(3).position(|w| w == b"t=s") {
            rest = &rest[at..];
            let Some(semi) = rest.iter().position(|b| *b == b';') else { break };
            let Some(end) = rest[semi..].iter().position(|b| *b == 0x1b) else { break };
            if let Ok(name) = base64::engine::general_purpose::STANDARD.decode(&rest[semi + 1..semi + end]) {
                if let Ok(cname) = std::ffi::CString::new(name) {
                    unsafe { libc::shm_unlink(cname.as_ptr()) };
                }
            }
            rest = &rest[semi + end..];
        }
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A pipe whose far end a thread drains, so every frame pays the real write syscalls.
fn pipe_sink() -> Sink {
    use std::io::Read;
    let (mut reader, writer) = std::io::pipe().unwrap();
    std::thread::spawn(move || {
        let mut buf = vec![0u8; 1 << 20];
        while reader.read(&mut buf).map(|n| n > 0).unwrap_or(false) {}
    });
    Box::new(writer)
}

#[global_allocator]
static ALLOC: Counting = Counting;

/// `(resident_size, phys_footprint)` in bytes via mach `task_info` (macOS only).
#[cfg(target_os = "macos")]
fn memory() -> (u64, u64) {
    #[repr(C)]
    #[derive(Default)]
    struct TaskVmInfo {
        virtual_size: u64,
        region_count: i32,
        page_size: i32,
        resident_size: u64,
        resident_size_peak: u64,
        device: u64,
        device_peak: u64,
        internal: u64,
        internal_peak: u64,
        external: u64,
        external_peak: u64,
        reusable: u64,
        reusable_peak: u64,
        purgeable_volatile_pmap: u64,
        purgeable_volatile_resident: u64,
        purgeable_volatile_virtual: u64,
        compressed: u64,
        compressed_peak: u64,
        compressed_lifetime: u64,
        phys_footprint: u64,
        _rest: [u64; 24],
    }
    let mut info = TaskVmInfo::default();
    let mut count = (std::mem::size_of::<TaskVmInfo>() / 4) as u32;
    #[allow(deprecated)]
    let kr = unsafe { libc::task_info(libc::mach_task_self(), 22, &mut info as *mut _ as *mut i32, &mut count) };
    if kr != 0 { (0, 0) } else { (info.resident_size, info.phys_footprint) }
}
#[cfg(not(target_os = "macos"))]
fn memory() -> (u64, u64) {
    (0, 0)
}

fn fp(label: &str) {
    let (rss, foot) = memory();
    eprintln!("{label:<30} rss {:>6.1} MB  footprint {:>6.1} MB", rss as f64 / 1048576.0, foot as f64 / 1048576.0);
}

fn present(core: &mut Context, t: TargetId, mode: TransportMode, ring: bool) -> NativePresentationStats {
    if mode == TransportMode::Shm && !ring {
        let (handle, stats) = core.emit_frame_shm_owned(t, 1).unwrap();
        core.shm_release(handle, true).unwrap();
        stats
    } else if mode == TransportMode::Shm {
        core.emit_frame_shm_ring(t, 1).unwrap()
    } else {
        core.emit_frame(t, 1).unwrap()
    }
}

fn pct(sorted: &[u64], p: f64) -> f64 {
    sorted[((sorted.len() - 1) as f64 * p) as usize] as f64 / 1000.0
}

#[derive(Default)]
struct Series {
    total: Vec<u64>,
    readback: Vec<u64>,
    encode: Vec<u64>,
    compress: Vec<u64>,
    shm: Vec<u64>,
    write: Vec<u64>,
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut idle_ms = 0u64;
    let (mut transport, mut frames, mut warmup, mut w, mut h) = ("shm".to_string(), 300usize, 30usize, 1920u32, 1080u32);
    let mut ring = false;
    let mut pipe = false;
    let mut still = false;
    let mut trim = false;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--transport" => transport = args.next().unwrap(),
            "--frames" => frames = args.next().unwrap().parse().unwrap(),
            "--warmup" => warmup = args.next().unwrap().parse().unwrap(),
            // Sleep after every frame, outside the timed stages: a consumer paced at display rate leaves the GPU idle between frames.
            "--idle-ms" => idle_ms = args.next().unwrap().parse().unwrap(),
            "--ring" => ring = true,
            "--pipe" => pipe = true,
            "--static" => still = true,
            "--trim" => trim = true,
            "--size" => {
                let v = args.next().unwrap();
                let (a, b) = v.split_once('x').unwrap();
                w = a.parse().unwrap();
                h = b.parse().unwrap();
            }
            other => panic!("unknown flag {other}"),
        }
    }
    let mode = if transport == "direct" { TransportMode::Direct } else { TransportMode::Shm };
    fp("process start");
    let mut core = Context::new(ContextConfig { transport: mode, output: if ring { Output::Writer(Box::new(UnlinkSink)) } else if pipe { Output::Writer(pipe_sink()) } else { Output::Discard }, ..ContextConfig::default() }).unwrap();
    fp("Context::new");
    if std::env::var("PROBE_PAUSE").as_deref() == Ok("new") { std::thread::sleep(std::time::Duration::from_secs(4)); }
    let t = core.create_target(w, h).unwrap();
    fp("create_target");

    let (wf, hf) = (w as f32, h as f32);
    let rect = |x: f32, y: f32, rw: f32, rh: f32, c: Color, r: f32| ShapeRect {
        rect: Rect::from_pixels(x as f64, y as f64, rw as f64, rh as f64, wf as f64, hf as f64),
        size: Size { w: rw, h: rh },
        radii: Radii::Uniform(r),
        fill: c,
        stroke: Color::TRANSPARENT,
        stroke_width: 0.0,
        emulated_clip: false,
    };
    let mut texts: Vec<String> = Vec::new();
    let mut series = Series::default();
    let mut a0 = (0u64, 0u64);
    let mut peak_foot = 0u64;
    let mut phase = [0u64; 3];
    for frame in 0..(frames + warmup) {
        if idle_ms > 0 && frame > 0 {
            std::thread::sleep(std::time::Duration::from_millis(idle_ms));
        }
        if still && frame > 0 {
            // Re-present the same pixels: isolates readback + transport from painting.
            let stats = present(&mut core, t, mode, ring);
            if frame >= warmup {
                series.total.push(stats.total_us);
                series.readback.push(stats.readback_us);
                series.encode.push(stats.encode_us);
                series.compress.push(stats.compress_us);
                series.shm.push(stats.shm_prepare_us);
                series.write.push(stats.write_us);
            }
            peak_foot = peak_foot.max(memory().1);
            continue;
        }
        let mut cmds = CommandBuffer::new();
        cmds.push_shape_rect(&rect(0.0, 0.0, wf, hf, Color::rgba(10, 10, 10, 255), 0.0)).unwrap();
        for i in 0..4 {
            let c = [Color::rgba(0x4e, 0xae, 0xd0, 255), Color::rgba(0xa7, 0x8b, 0xfa, 255), Color::rgba(0x34, 0xd3, 0x99, 255), Color::rgba(0xfb, 0xbf, 0x24, 255)][i];
            cmds.push_shape_rect(&rect(20.0 + i as f32 * 470.0, 90.0, 450.0, 160.0, c, 12.0)).unwrap();
        }
        for row in 0..18 {
            let shade = 30 + (row % 2) * 8;
            cmds.push_shape_rect(&rect(20.0, 280.0 + row as f32 * 42.0, 1880.0, 38.0, Color::rgba(shade as u8, shade as u8, shade as u8, 255), 6.0)).unwrap();
        }
        let tick = (frame as u32).wrapping_mul(7);
        cmds.push_shape_rect(&rect(20.0, 20.0, 220.0, 64.0, Color::rgba(16 + (tick & 0x7f) as u8, (tick >> 3 & 0x7f) as u8, 160, 255), 12.0)).unwrap();
        let c0 = ALLOCS.load(Relaxed);
        core.begin_layer(t, LoadMode::Clear(Color::rgba(0, 0, 0, 255))).unwrap();
        core.submit(t, &cmds).unwrap();
        core.end_layer(t).unwrap();
        let c1 = ALLOCS.load(Relaxed);
        if frame == 0 {
            fp("frame0 after shapes");
            if std::env::var("PROBE_PAUSE").as_deref() == Ok("shapes") { std::thread::sleep(std::time::Duration::from_secs(4)); }
        }

        texts.clear();
        for i in 0..40 {
            texts.push(format!("{:02} GET /api/v1/items?limit=50 200 {}ms frame {}", i, 12 + i, frame));
        }
        let runs: Vec<TextRun> = texts
            .iter()
            .enumerate()
            .map(|(i, text)| TextRun {
                x: 30.0,
                y: 285.0 + i as f32 * 18.0,
                font_size: 14.0,
                line_height: 17.0,
                max_width: 900.0,
                color: Color::rgba(250, 250, 250, 255),
                weight: 400,
                italic: false,
                families: "sans-serif",
                text,
            })
            .collect();
        let c2 = ALLOCS.load(Relaxed);
        core.begin_layer(t, LoadMode::Load).unwrap();
        core.render_text_batch(t, &runs).unwrap();
        core.end_layer(t).unwrap();
        let c3 = ALLOCS.load(Relaxed);
        if frame == 0 {
            fp("frame0 after text");
            if std::env::var("PROBE_PAUSE").as_deref() == Ok("text") { std::thread::sleep(std::time::Duration::from_secs(4)); }
        }
        if frame == warmup {
            a0 = (ALLOCS.load(Relaxed), BYTES.load(Relaxed));
        }

        let stats = present(&mut core, t, mode, ring);
        let c4 = ALLOCS.load(Relaxed);
        if frame >= warmup {
            phase[0] += c1 - c0;
            phase[1] += c3 - c2;
            phase[2] += c4 - c3;
        }
        if frame == 0 {
            fp("first frame");
            if std::env::var("PROBE_PAUSE").as_deref() == Ok("present") { std::thread::sleep(std::time::Duration::from_secs(4)); }
        }
        peak_foot = peak_foot.max(memory().1);
        if frame >= warmup {
            series.total.push(stats.total_us);
            series.readback.push(stats.readback_us);
            series.encode.push(stats.encode_us);
            series.compress.push(stats.compress_us);
            series.shm.push(stats.shm_prepare_us);
            series.write.push(stats.write_us);
        }
        if frame + 1 == warmup {
            fp("after warmup");
        }
    }
    let a1 = (ALLOCS.load(Relaxed), BYTES.load(Relaxed));
    fp("end");
    if trim {
        // What an idle application does: give the frame-cost memory back, then draw again and
        // see what the first frame after it costs.
        let t0 = std::time::Instant::now();
        let released = core.trim();
        let trim_us = t0.elapsed().as_micros();
        std::thread::sleep(std::time::Duration::from_millis(300));
        fp(&format!("after trim ({:.1} MB gpu released, {} us)", released as f64 / 1048576.0, trim_us));
        if std::env::var("PROBE_PAUSE").as_deref() == Ok("trim") { std::thread::sleep(std::time::Duration::from_secs(5)); }
        let mut after = Vec::new();
        for _ in 0..6 {
            let t1 = std::time::Instant::now();
            let mut cmds = CommandBuffer::new();
            cmds.push_shape_rect(&rect(0.0, 0.0, wf, hf, Color::rgba(10, 10, 10, 255), 0.0)).unwrap();
            cmds.push_shape_rect(&rect(20.0, 20.0, 220.0, 64.0, Color::rgba(200, 40, 40, 255), 12.0)).unwrap();
            core.begin_layer(t, LoadMode::Clear(Color::rgba(0, 0, 0, 255))).unwrap();
            core.submit(t, &cmds).unwrap();
            core.end_layer(t).unwrap();
            let _ = present(&mut core, t, mode, ring);
            after.push(t1.elapsed().as_micros());
        }
        println!("  frames after trim (us, draw+present): {after:?}");
        fp("after frames post-trim");
    }
    if std::env::var("PROBE_PAUSE").as_deref() == Ok("end") { std::thread::sleep(std::time::Duration::from_secs(5)); }
    for v in [&mut series.total, &mut series.readback, &mut series.encode, &mut series.compress, &mut series.shm, &mut series.write] {
        v.sort_unstable();
    }
    let n = frames as f64;
    println!(
        "transport={transport} {w}x{h} frames={frames} producer-only(no consumer) allocs/frame={:.1} bytes/frame={:.0} peakFootprintMB={:.1}",
        (a1.0 - a0.0) as f64 / n,
        (a1.1 - a0.1) as f64 / n,
        peak_foot as f64 / 1048576.0
    );
    println!("  allocs/frame by phase: shapes {:.1}  text {:.1}  present {:.1}", phase[0] as f64 / n, phase[1] as f64 / n, phase[2] as f64 / n);
    for (name, v) in [("total", &series.total), ("readback", &series.readback), ("encode(hash+shm+write|compress)", &series.encode), ("compress", &series.compress), ("shm_prepare", &series.shm), ("write", &series.write)] {
        println!("  {name:<34} p50 {:.3} ms  p95 {:.3} ms", pct(v, 0.5), pct(v, 0.95));
    }
}
