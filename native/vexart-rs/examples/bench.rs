//! Rust-only benchmark of the presentation path with a stand-in terminal.
//!
//! cargo run --release -p vexart-rs --features count-alloc --example bench -- [--frames N] [--size WxH] [--json PATH]
//!
//! Runs a scene of the `dashboard` example (`--scene dashboard`, the default: the whole screen
//! changes every frame; `--scene text-heavy`: one line of text changes, the case partial emission
//! is for) once per mode: SHM ring and
//! direct transport, each presenting whole frames and with partial (dirty-region) emission, the
//! engine writing to a stand-in terminal instead of a real one. Needs a GPU adapter.
//!
//! The stand-in consumer runs on its own thread and does what a Kitty terminal does with the byte
//! stream: it parses the graphics commands, counts the bytes and frames, opens each shared-memory
//! segment named in a `t=s` command, reads its size and unlinks it (which is how the engine knows
//! the slot is free), and answers every command with `OK` (which arms partial emission after the
//! engine's capability probe). So the numbers include the real protocol traffic and ring
//! turn-around, with no terminal window needed.
//!
//! Per mode it reports, over the measured frames: producer time per frame (p50 and p95, from the
//! start of the app's `frame()` to its return), bytes written to the terminal per frame, the
//! consumer's frame and shared-memory counts, allocations per frame (with `--features
//! count-alloc`, else 0), and the process RSS and macOS footprint at the end of the run.
//! `--json PATH` also writes the table as JSON. Every mode runs in one process, one after the
//! other in a fresh process (an `App` keeps thread-local reactive state, so one per process), so
//! the footprint figures are per mode. `--only MODE` runs a single mode.

#![allow(dead_code, unused_imports, clippy::duplicate_mod)]

#[path = "dashboard.rs"]
mod dashboard;

use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};
use vexart_core::{PartialEmit, TransportMode};
use vexart_rs::reactive::{batch, create_signal};
use vexart_rs::{sys, App, AppConfig, Presentation};

/// What the stand-in terminal saw.
#[derive(Default)]
struct Seen {
    /// Bytes received on the stream.
    bytes: AtomicU64,
    /// Complete graphics commands (a chunked image counts once per chunk).
    commands: AtomicU64,
    /// Shared-memory segments opened and unlinked.
    segments: AtomicU64,
    /// Bytes of pixel data in those segments.
    segment_bytes: AtomicU64,
    /// Frame edits (`a=f`), which is what a partial update is.
    patches: AtomicU64,
}

/// The `Write` end the engine sends terminal bytes to.
struct Pipe(Sender<Vec<u8>>);

impl Write for Pipe {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let _ = self.0.send(buf.to_vec());
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn b64(s: &[u8]) -> Vec<u8> {
    let val = |c: u8| match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    };
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0);
    for v in s.iter().filter_map(|&c| val(c)) {
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    out
}

/// Take a shared-memory segment the way a terminal does: open it, read its size, unlink it.
fn take_segment(name: &[u8]) -> Option<u64> {
    let mut cname = name.to_vec();
    cname.push(0);
    let c = std::ffi::CStr::from_bytes_with_nul(&cname).ok()?;
    unsafe {
        let fd = libc::shm_open(c.as_ptr(), libc::O_RDONLY, 0);
        if fd < 0 {
            return None;
        }
        let mut st: libc::stat = std::mem::zeroed();
        let size = if libc::fstat(fd, &mut st) == 0 { st.st_size as u64 } else { 0 };
        libc::close(fd);
        libc::shm_unlink(c.as_ptr());
        Some(size)
    }
}

/// The consumer thread: parse `ESC _ G <control> ; <payload> ESC \` commands, free segments, reply.
fn consume(rx: Receiver<Vec<u8>>, replies: Sender<Vec<u8>>, seen: Arc<Seen>) {
    let mut buf: Vec<u8> = Vec::new();
    while let Ok(chunk) = rx.recv() {
        seen.bytes.fetch_add(chunk.len() as u64, Relaxed);
        buf.extend_from_slice(&chunk);
        loop {
            let Some(start) = buf.windows(3).position(|w| w == b"\x1b_G") else {
                buf.clear();
                break;
            };
            let Some(end) = buf[start..].windows(2).position(|w| w == b"\x1b\\") else {
                buf.drain(..start);
                break;
            };
            let cmd = &buf[start + 3..start + end];
            let (control, payload) = cmd.iter().position(|&b| b == b';').map_or((cmd, &cmd[cmd.len()..]), |i| (&cmd[..i], &cmd[i + 1..]));
            let control = String::from_utf8_lossy(control);
            let get = |k: &str| control.split(',').find_map(|kv| kv.strip_prefix(k).and_then(|v| v.strip_prefix('=')));
            seen.commands.fetch_add(1, Relaxed);
            if get("a") == Some("f") && get("i").is_some_and(|i| i.parse::<u32>().is_ok_and(|i| i < 0x5000_0000)) {
                seen.patches.fetch_add(1, Relaxed);
            }
            if get("t") == Some("s") {
                if let Some(size) = take_segment(&b64(payload)) {
                    seen.segments.fetch_add(1, Relaxed);
                    seen.segment_bytes.fetch_add(size, Relaxed);
                }
            }
            let final_chunk = get("m") != Some("1");
            if let (Some(id), true, true) = (get("i"), final_chunk, get("q").is_none_or(|q| q == "0" || q == "1")) {
                let _ = replies.send(format!("\x1b_Gi={id};OK\x1b\\").into_bytes());
            }
            buf.drain(..start + end + 2);
        }
    }
}

struct Result {
    mode: String,
    emitted: usize,
    skipped: usize,
    p50: f64,
    p95: f64,
    wire_per_frame: f64,
    payload_per_frame: f64,
    segments: u64,
    patches: u64,
    allocs_per_frame: f64,
    rss_mb: f64,
    footprint_mb: f64,
}

fn run(mode: &str, scene: &str, transport: TransportMode, partial: bool, width: u32, height: u32, frames: usize, warmup: usize) -> Result {
    let seen = Arc::new(Seen::default());
    let (tx, rx) = channel();
    let (reply_tx, reply_rx) = channel::<Vec<u8>>();
    let consumer = std::thread::spawn({
        let seen = seen.clone();
        move || consume(rx, reply_tx, seen)
    });
    let tick_cell = std::cell::Cell::new(None);
    let lines_cell = std::cell::RefCell::new(Vec::new());
    let mut app = App::new(
        AppConfig {
            width,
            height,
            transport,
            presentation: Presentation::Writer(Box::new(Pipe(tx))),
            partial_emit: partial.then(PartialEmit::default),
            full_frames_only: !partial,
            ..AppConfig::default()
        },
        || {
            if scene == "text-heavy" {
                let sigs: Vec<_> = (0..dashboard::TEXT_LINES).map(|i| create_signal(dashboard::line_value(i, 0))).collect();
                let el = dashboard::text_heavy(width, height, &sigs);
                *lines_cell.borrow_mut() = sigs;
                return el;
            }
            let tick = create_signal(0u32);
            tick_cell.set(Some(tick));
            dashboard::dashboard(width, height, Some(tick))
        },
    )
    .expect("an adapter");
    let tick = tick_cell.get();
    let lines = lines_cell.into_inner();
    // Wait until the consumer has seen everything written so far and hand its replies to the engine.
    let settle = |app: &mut App, written: &dyn Fn() -> u64| {
        let t = Instant::now();
        while seen.bytes.load(Relaxed) < written() && t.elapsed() < Duration::from_secs(10) {
            std::thread::yield_now();
        }
        while !app.shm_ring_drained() && t.elapsed() < Duration::from_secs(10) {
            std::thread::yield_now();
        }
        for reply in reply_rx.try_iter() {
            app.core().observe_terminal_input(&reply);
        }
    };
    let mutate = |app: &App, n: usize| {
        app.in_root(|| match tick {
            Some(t) => batch(|| t.set(n as u32 + 1)),
            None => {
                let line = n % dashboard::TEXT_LINES;
                lines[line].set(dashboard::line_value(line, n + 1));
            }
        })
    };
    // The consumer is a thread, so "everything written" is approximated by quiescence: wait until
    // the byte count stops moving for a moment.
    let quiesce = |app: &mut App| {
        let mut last = u64::MAX;
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(10) {
            let now = seen.bytes.load(Relaxed);
            if now == last {
                break;
            }
            last = now;
            std::thread::sleep(Duration::from_micros(300));
        }
        settle(app, &|| 0);
    };
    app.frame().expect("frame");
    quiesce(&mut app);
    for n in 1..=warmup {
        mutate(&app, n);
        app.frame().expect("frame");
        quiesce(&mut app);
    }
    let (wire0, seg0, patch0) = (seen.bytes.load(Relaxed), seen.segments.load(Relaxed), seen.patches.load(Relaxed));
    let a0 = alloc_now();
    let (mut times, mut payload, mut emitted, mut skipped) = (Vec::with_capacity(frames), 0u64, 0usize, 0usize);
    for n in 0..frames {
        mutate(&app, warmup + 1 + n);
        let t = Instant::now();
        let ft = app.frame().expect("frame");
        let dt = t.elapsed().as_secs_f64() * 1e3;
        match ft {
            Some(ft) => {
                emitted += 1;
                times.push(dt);
                payload += ft.payload_bytes;
            }
            None => skipped += 1,
        }
        quiesce(&mut app);
    }
    let allocs = alloc_now() - a0;
    let (rss, foot) = sys::memory();
    let wire = seen.bytes.load(Relaxed) - wire0;
    let segments = seen.segments.load(Relaxed) - seg0;
    let patches = seen.patches.load(Relaxed) - patch0;
    drop(app);
    let _ = consumer.join();
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let at = |q: f64| times.get(((times.len().max(1) - 1) as f64 * q).round() as usize).copied().unwrap_or(0.0);
    let n = emitted.max(1) as f64;
    Result {
        mode: mode.to_owned(),
        emitted,
        skipped,
        p50: at(0.5),
        p95: at(0.95),
        wire_per_frame: wire as f64 / n,
        payload_per_frame: payload as f64 / n,
        segments,
        patches,
        allocs_per_frame: allocs as f64 / n,
        rss_mb: rss as f64 / 1048576.0,
        footprint_mb: foot as f64 / 1048576.0,
    }
}

#[cfg(feature = "count-alloc")]
fn alloc_now() -> u64 {
    vexart_rs::alloc_count::snapshot().0
}
#[cfg(not(feature = "count-alloc"))]
fn alloc_now() -> u64 {
    0
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (mut frames, mut warmup, mut size) = (200usize, 10usize, "1920x1080".to_owned());
    let (mut json, mut only, mut scene) = (None::<String>, None::<String>, "dashboard".to_owned());
    while let Some(a) = args.next() {
        let mut val = || args.next().expect("flag needs a value");
        match a.as_str() {
            "--frames" => frames = val().parse().unwrap(),
            "--warmup" => warmup = val().parse().unwrap(),
            "--size" => size = val(),
            "--json" => json = Some(val()),
            "--only" => only = Some(val()),
            "--scene" => scene = val(),
            other => panic!("unknown flag {other} (--frames N --warmup N --size WxH --json PATH --only MODE --scene dashboard|text-heavy)"),
        }
    }
    let (w, h) = size.split_once('x').expect("--size WxH");
    let (w, h): (u32, u32) = (w.parse().unwrap(), h.parse().unwrap());
    let modes = [("shm-whole", TransportMode::Shm, false), ("shm-partial", TransportMode::Shm, true), ("direct-whole", TransportMode::Direct, false), ("direct-partial", TransportMode::Direct, true)];
    // One mode per process: an `App` owns thread-local reactive state, so a second one on the same
    // thread would hit the first one's disposed signals. The parent re-runs itself per mode.
    if let Some(mode) = &only {
        let &(m, t, p) = modes.iter().find(|(m, _, _)| m == mode).expect("--only shm-whole|shm-partial|direct-whole|direct-partial");
        let r = run(m, &scene, t, p, w, h, frames, warmup);
        println!("ROW\t{}\t{}", row(&r), row_json(&r));
        return;
    }
    let exe = std::env::current_exe().expect("exe");
    let mut rows = Vec::new();
    for (m, _, _) in modes {
        let out = std::process::Command::new(&exe).args(["--only", m, "--frames", &frames.to_string(), "--warmup", &warmup.to_string(), "--size", &size, "--scene", &scene]).output().expect("run the mode");
        let text = String::from_utf8_lossy(&out.stdout);
        let Some(line) = text.lines().find_map(|l| l.strip_prefix("ROW\t")) else {
            eprintln!("{m}: failed\n{}", String::from_utf8_lossy(&out.stderr));
            std::process::exit(1);
        };
        rows.push(line.split_once('\t').map(|(a, b)| (a.to_owned(), b.to_owned())).expect("row"));
    }
    println!("{scene} {w}x{h}, {frames} frames (warmup {warmup}); producer = frame() wall time; one process per mode");
    println!("{:<15} {:>7} {:>7} {:>9} {:>9} {:>12} {:>12} {:>9} {:>8} {:>8} {:>9}", "mode", "frames", "p50 ms", "p95 ms", "skipped", "wire B/frame", "payload B/fr", "shm segs", "patches", "allocs/f", "footprint");
    rows.iter().for_each(|(r, _)| println!("{r}"));
    if let Some(path) = json {
        let body: Vec<&str> = rows.iter().map(|(_, j)| j.as_str()).collect();
        std::fs::write(path, format!("[{}]\n", body.join(","))).expect("write --json");
    }
}

fn row(r: &Result) -> String {
    format!(
        "{:<15} {:>7} {:>7.2} {:>9.2} {:>9} {:>12.0} {:>12.0} {:>9} {:>8} {:>8.0} {:>7.0}MB (rss {:.0})",
        r.mode, r.emitted, r.p50, r.p95, r.skipped, r.wire_per_frame, r.payload_per_frame, r.segments, r.patches, r.allocs_per_frame, r.footprint_mb, r.rss_mb
    )
}

fn row_json(r: &Result) -> String {
    format!(
        "{{\"mode\":\"{}\",\"frames\":{},\"skipped\":{},\"p50_ms\":{:.3},\"p95_ms\":{:.3},\"wire_bytes_per_frame\":{:.0},\"payload_bytes_per_frame\":{:.0},\"shm_segments\":{},\"patches\":{},\"allocs_per_frame\":{:.1},\"rss_mb\":{:.1},\"footprint_mb\":{:.1}}}",
        r.mode, r.emitted, r.skipped, r.p50, r.p95, r.wire_per_frame, r.payload_per_frame, r.segments, r.patches, r.allocs_per_frame, r.rss_mb, r.footprint_mb
    )
}
