//! Partial-emission cost sweep: what a frame costs when only part of it changed, as patches
//! and as a full frame, per transport. Producer-only (no terminal): the sink is a drained pipe
//! (direct) or an unlinking sink (shm ring), so the numbers are the producer's cost of
//! recomposing, reading back, compressing and writing, not what a terminal pays to decode and
//! upload. Use it to measure the constants of the damage policy (`DamagePolicy`: the cost of a
//! rectangle and of a pixel, as patches and as a whole frame; see `docs/NATIVE-ENGINE.md` 6.5).
//!
//! cargo run --release -p vexart-core --example partial_sweep -- [--transport direct|shm]
//!     [--size WxH] [--reps N] [--rect-ns N] [--patch-ps N]
//!
//! One line per damage pattern: median frame time (recompose + emit, wall clock) of the patch
//! path, of the full frame, their ratio (below 1.0 patching wins), the bytes written per
//! frame for each, and the readback share of the patch path.

use vexart_core::*;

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

fn pipe_sink() -> Sink {
    use std::io::Read;
    let (mut reader, writer) = std::io::pipe().unwrap();
    std::thread::spawn(move || {
        let mut buf = vec![0u8; 1 << 20];
        while reader.read(&mut buf).map(|n| n > 0).unwrap_or(false) {}
    });
    Box::new(writer)
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(|a, b| a.partial_cmp(b).unwrap());
    values[values.len() / 2]
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (mut transport, mut w, mut h, mut reps) = ("shm".to_string(), 1920u32, 1080u32, 15usize);
    // The sweep patches whatever the damage is (the whole frame costs nothing in the plan), so
    // every pattern is measured as patches; rectangles are merged by the default constants.
    let mut policy = DamagePolicy { full_pixel_ps: u32::MAX, ..DamagePolicy::default() };
    while let Some(a) = args.next() {
        match a.as_str() {
            "--transport" => transport = args.next().unwrap(),
            "--reps" => reps = args.next().unwrap().parse().unwrap(),
            "--rect-ns" => policy.rect_ns = args.next().unwrap().parse().unwrap(),
            "--patch-ps" => policy.patch_pixel_ps = args.next().unwrap().parse().unwrap(),
            "--size" => {
                let v = args.next().unwrap();
                let (a, b) = v.split_once('x').unwrap();
                w = a.parse().unwrap();
                h = b.parse().unwrap();
            }
            other => panic!("unknown flag {other}"),
        }
    }
    let ring = transport == "shm";
    let mode = if ring { TransportMode::Shm } else { TransportMode::Direct };
    let mut core = Context::new(ContextConfig {
        transport: mode,
        output: Output::Writer(if ring { Box::new(UnlinkSink) } else { pipe_sink() }),
        partial_emit: Some(PartialEmit { policy, probe: false }),
        ..ContextConfig::default()
    })
    .unwrap();
    let source = core.create_target(w, h).unwrap();
    let target = core.create_target(w, h).unwrap();
    let (wf, hf) = (w as f32, h as f32);
    let rect = |x: u32, y: u32, rw: u32, rh: u32, c: Color| ShapeRect {
        rect: Rect::from_pixels(x as f64, y as f64, rw as f64, rh as f64, wf as f64, hf as f64),
        size: Size { w: rw as f32, h: rh as f32 },
        radii: Radii::Uniform(3.0),
        fill: c,
        stroke: Color::TRANSPARENT,
        stroke_width: 0.0,
        emulated_clip: false,
    };
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    // Paint `region` of the source with a grid of small, differently coloured cells: content
    // that compresses like UI, not like a flat fill.
    let paint = |core: &mut Context, region: PixelRect, rng: &mut Rng| {
        let mut cmds = CommandBuffer::new();
        let cell = 12u32;
        for y in (region.y..region.bottom()).step_by(cell as usize) {
            for x in (region.x..region.right()).step_by(cell as usize) {
                let r = rng.next();
                let c = Color::rgba(40 + (r & 0x3f) as u8, 40 + (r >> 8 & 0x3f) as u8, 60 + (r >> 16 & 0x7f) as u8, 255);
                cmds.push_shape_rect(&rect(x, y, cell.min(region.right() - x), cell.min(region.bottom() - y), c)).unwrap();
            }
        }
        core.begin_layer(source, LoadMode::Load).unwrap();
        core.submit(source, &cmds).unwrap();
        core.end_layer(source).unwrap();
    };
    let whole = PixelRect::whole(w, h);
    core.begin_layer(source, LoadMode::Clear(Color::rgba(0, 0, 0, 255))).unwrap();
    core.end_layer(source).unwrap();
    paint(&mut core, whole, &mut rng);
    let layers = [LayerQuad::rect(source, whole, w, h, 1.0)];
    let present = |core: &mut Context, damage: Option<&[PixelRect]>| -> (f64, NativePresentationStats) {
        // A full ring (the consumer has not released segments yet) is waited out, not timed.
        loop {
            let t0 = std::time::Instant::now();
            core.recompose(target, &layers, damage).unwrap();
            let stats = if ring { core.emit_frame_shm_ring(target, 1) } else { core.emit_frame(target, 1) };
            match stats {
                Ok(stats) => return (t0.elapsed().as_secs_f64() * 1000.0, stats),
                Err(Error::ShmRingFull) => std::thread::sleep(std::time::Duration::from_millis(20)),
                Err(error) => panic!("{error}"),
            }
        }
    };
    present(&mut core, None);
    present(&mut core, None);

    // A rectangle of `percent` of the frame area at the frame's aspect, anchored at (fx, fy) in 0..1.
    let at = |percent: f64, fx: f64, fy: f64| {
        let scale = (percent / 100.0).sqrt();
        let (rw, rh) = (((w as f64 * scale) as u32).max(8), ((h as f64 * scale) as u32).max(8));
        PixelRect::new(((w - rw) as f64 * fx) as u32, ((h - rh) as f64 * fy) as u32, rw, rh)
    };
    let mut patterns: Vec<(String, Vec<PixelRect>)> = Vec::new();
    for percent in [0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 20.0, 30.0, 40.0, 50.0, 60.0, 80.0] {
        patterns.push((format!("1 rect {percent:>5}%"), vec![at(percent, 0.4, 0.4)]));
    }
    for percent in [1.0, 5.0, 10.0, 25.0] {
        patterns.push((format!("2 far rects, {percent:>4}% total"), vec![at(percent / 2.0, 0.0, 0.0), at(percent / 2.0, 1.0, 1.0)]));
    }
    for percent in [1.0, 5.0, 10.0, 25.0] {
        patterns.push((format!("2 near rects, {percent:>4}% total"), vec![at(percent / 2.0, 0.40, 0.4), at(percent / 2.0, 0.55, 0.4)]));
    }
    // Two 0.5% rectangles on a diagonal, the second moved by a growing share of the frame: the
    // box around them wastes more and more.
    for step in [0.1, 0.25, 0.4, 0.5, 0.6, 0.75, 1.0] {
        patterns.push((format!("2 rects diagonal {:>3.0}%", step * 100.0), vec![at(0.5, 0.0, 0.0), at(0.5, step, step)]));
    }
    for count in [2usize, 3, 4, 6, 8] {
        let rects = (0..count).map(|i| at(1.0, (i % 4) as f64 / 3.0, (i / 4) as f64 / 1.5)).collect();
        patterns.push((format!("{count} rects of 1% each"), rects));
    }

    println!("transport={transport} {w}x{h} reps={reps} rect_ns={} patch_ps={}  (ms: recompose+emit wall clock; KB: bytes written per frame)", policy.rect_ns, policy.patch_pixel_ps);
    println!("{:<30} {:>9} {:>9} {:>6} {:>9} {:>9} {:>11}", "pattern", "patch ms", "full ms", "ratio", "patch KB", "full KB", "readback ms");
    for (name, damage) in &patterns {
        let (mut patch_ms, mut full_ms, mut patch_kb, mut full_kb, mut readback) = (vec![], vec![], vec![], vec![], vec![]);
        for _ in 0..reps {
            for rect in damage {
                paint(&mut core, *rect, &mut rng);
            }
            let (ms, stats) = present(&mut core, Some(damage));
            patch_ms.push(ms);
            patch_kb.push(stats.kitty_bytes_emitted as f64 / 1024.0);
            readback.push(stats.readback_us as f64 / 1000.0);
            for rect in damage {
                paint(&mut core, *rect, &mut rng);
            }
            let (ms, stats) = present(&mut core, None);
            full_ms.push(ms);
            full_kb.push(stats.kitty_bytes_emitted as f64 / 1024.0);
        }
        let (p, f) = (median(&mut patch_ms), median(&mut full_ms));
        println!("{name:<30} {p:>9.2} {f:>9.2} {:>6.2} {:>9.0} {:>9.0} {:>11.2}", p / f, median(&mut patch_kb), median(&mut full_kb), median(&mut readback));
    }
}
