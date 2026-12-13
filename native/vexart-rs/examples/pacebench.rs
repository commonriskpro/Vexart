//! Frame pacing benchmark: an always-dirty scene driven through the real run loop
//! ([`runtime::run_headless`]) into the simulated SHM ring (the same consumer process as
//! `dashboard --output ring-sim`).
//!
//! cargo run --release -p vexart-rs --example pacebench -- --pacing 60 --seconds 3
//!
//! Flags: --pacing uncapped|N (frames per second, default 60)  --seconds S  --size WxH
//!        --tick-us N (period of the timer that dirties the scene, default 1)  --anim transition|spring (instead of a timer, dirty the scene with a looping `anim` animation: it retargets itself each time it settles, so something is always moving)  --emit partial|full (default partial: patches behind the probe, as a real terminal gets them; full: every frame whole)  --latency (instead: idle, then change the scene and time the change to the frame)
//!
//! Reports frames per second, CPU seconds per wall second (this process only: the consumer is a
//! child), and the p50/p95 of the deltas between consecutive presented frames (the sink stamps the
//! write that carries each frame, so these are present-time deltas, which track frame-start deltas
//! once the frame time is steady).
#![allow(dead_code, unused_imports, clippy::duplicate_mod)]

#[path = "dashboard.rs"]
mod dashboard;

use std::io::Write;
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use vexart_core::{Color, Gpu, PartialEmit, TransportMode};
use vexart_rs::anim::{create_spring, create_transition, Easing, SpringConfig, TransitionConfig};
use vexart_rs::reactive::{create_effect, create_signal, Signal};
use vexart_rs::style::*;
use vexart_rs::timers::{set_interval, set_timeout};
use vexart_rs::{boxed, host, runtime, sys, text, App, AppConfig, FramePacing, Presentation};

struct Timed {
    inner: dashboard::RingSimSink,
    stamps: Arc<Mutex<Vec<Instant>>>,
}

impl Write for Timed {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if buf.starts_with(b"\x1b7") {
            self.stamps.lock().expect("stamps").push(Instant::now());
        }
        self.inner.write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    sorted[((sorted.len() - 1) as f64 * p).round() as usize]
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--shm-consumer") {
        return dashboard::shm_consumer();
    }
    let mut args = std::env::args().skip(1);
    let (mut pacing, mut seconds, mut size, mut latency, mut tick_us) = (FramePacing::default(), 3.0f64, (960u32, 540u32), false, 1u64);
    let mut anim_kind = None::<String>;
    let mut emit = "partial".to_string();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--pacing" => {
                let v = args.next().expect("--pacing needs a value");
                pacing = if v == "uncapped" { FramePacing::Uncapped } else { FramePacing::fps(v.parse::<NonZeroU32>().expect("a non-zero fps")) };
            }
            "--seconds" => seconds = args.next().expect("value").parse().expect("seconds"),
            "--size" => {
                let v = args.next().expect("value");
                let (w, h) = v.split_once('x').expect("WxH");
                size = (w.parse().expect("width"), h.parse().expect("height"));
            }
            "--tick-us" => tick_us = args.next().expect("value").parse().expect("microseconds"),
            "--anim" => anim_kind = Some(args.next().expect("transition|spring")),
            "--latency" => latency = true,
            "--emit" => emit = args.next().expect("partial|full"),
            other => panic!("unknown flag {other}"),
        }
    }

    let mut child = std::process::Command::new(std::env::current_exe().expect("current exe"))
        .arg("--shm-consumer")
        .stdin(std::process::Stdio::piped())
        .spawn()
        .expect("spawn the shm consumer");
    let consumer = child.stdin.take().expect("consumer stdin");
    let stamps = Arc::new(Mutex::new(Vec::new()));
    let replies = dashboard::Replies::default();
    let sink = Timed { inner: dashboard::RingSimSink { pending: Vec::new(), consumer, replies: replies.clone() }, stamps: stamps.clone() };
    let config = AppConfig {
        width: size.0,
        height: size.1,
        gpu: Gpu::Eager,
        transport: TransportMode::Shm,
        presentation: Presentation::Writer(Box::new(sink)),
        frame_pacing: pacing,
        // The path a real terminal takes: patches, behind the probe the emulated terminal answers
        // (below), unless `--emit full`.
        partial_emit: (emit == "partial").then(PartialEmit::default),
        ..AppConfig::default()
    };
    let mut counter = None::<Signal<u32>>;
    let mut app = App::new(config, || {
        let n = create_signal(0u32);
        counter = Some(n);
        let mut root = boxed().column().gap(6.0).padding(16.0).width(pct(100.0)).height(pct(100.0)).bg(Color::rgba(16, 24, 32, 255));
        root = root.child(text(move || format!("frame {}", n.get())).size(28.0).color(Color::rgba(255, 255, 255, 255)));
        for i in 0..24u32 {
            root = root.child(boxed().row().gap(8.0).child(boxed().width(px(120.0)).height(px(14.0)).bg(Color::rgba(32, 96, 160, 255)).radius(7.0)).child(text(move || format!("row {i}: {}", n.get() % 10)).size(14.0).color(Color::rgba(192, 200, 208, 255))));
        }
        root
    })
    .expect("app");
    let n = counter.expect("signal");

    let change_at = Arc::new(Mutex::new(None::<Instant>));
    let marks = change_at.clone();
    let before = (sys::cpu_times(), Instant::now());
    let (start, cpu0);
    {
        // The first frame (pipeline compilation) is outside the measured window: the timers start
        // after it, and the window is the run loop from there.
        app.frame().expect("first frame");
        // The first frame carried the probe; the emulated terminal's answer reaches the engine the
        // way the run loop hands it what a terminal sends on stdin.
        let answer = std::mem::take(&mut *replies.lock().expect("replies"));
        app.feed(&answer);
        start = Instant::now();
        cpu0 = sys::cpu_times();
        app.in_root(|| {
            if latency {
                // Idle for longer than any interval, then change the scene once.
                set_timeout(Duration::from_millis(500), move || {
                    *marks.lock().expect("mark") = Some(Instant::now());
                    n.set(1);
                });
                set_timeout(Duration::from_millis(900), host::request_quit);
            } else if let Some(kind) = &anim_kind {
                // A looping animation: each time it settles on its target the effect sends it
                // back, so the scene is dirty on every frame the loop runs.
                let anim = match kind.as_str() {
                    "transition" => create_transition(0.0, TransitionConfig { duration: Duration::from_millis(400), easing: Easing::Linear, ..Default::default() }),
                    "spring" => create_spring(0.0, SpringConfig::default()),
                    other => panic!("--anim takes transition|spring, not {other}"),
                };
                create_effect(move || {
                    let v = anim.get();
                    n.set((v * 1000.0) as u32);
                    if v == anim.target() {
                        anim.set(1.0 - v.round());
                    }
                });
                set_timeout(Duration::from_secs_f64(seconds), host::request_quit);
            } else {
                // A 1 microsecond period is due on every turn of the loop, so the scene is dirty
                // all the time. (A zero period is due at every pass too, but would have no period to speak of.)
                let mut i = 0;
                set_interval(Duration::from_micros(tick_us.max(1)), move || {
                    i += 1;
                    n.set(i);
                });
                set_timeout(Duration::from_secs_f64(seconds), host::request_quit);
            }
        });
    }
    stamps.lock().expect("stamps").clear();
    runtime::run_headless(&mut app).expect("run");
    let wall = start.elapsed().as_secs_f64();
    let cpu1 = sys::cpu_times();
    let _ = before;
    let status = format!("{:?}", app.core().partial_emit_status());
    drop(app);
    let _ = child.kill();
    let _ = child.wait();

    let stamps = stamps.lock().expect("stamps").clone();
    if latency {
        let at = change_at.lock().expect("mark").expect("the change ran");
        let next = stamps.iter().find(|&&t| t >= at).expect("a frame after the change");
        println!("{{\"pacing\":\"{pacing:?}\",\"emit\":\"{emit}\",\"partialStatus\":\"{status}\",\"idleToFrameMs\":{:.2}}}", (*next - at).as_secs_f64() * 1e3);
        return;
    }
    let mut deltas: Vec<f64> = stamps.windows(2).map(|w| (w[1] - w[0]).as_secs_f64() * 1e3).collect();
    deltas.sort_by(|a, b| a.total_cmp(b));
    let cpu = (cpu1.0 - cpu0.0) + (cpu1.1 - cpu0.1);
    println!(
        "{{\"pacing\":\"{pacing:?}\",\"emit\":\"{emit}\",\"partialStatus\":\"{status}\",\"frames\":{},\"wallSec\":{wall:.2},\"fps\":{:.1},\"cores\":{:.3},\"deltaMs\":{{\"p50\":{:.2},\"p95\":{:.2},\"min\":{:.2}}}}}",
        stamps.len(),
        stamps.len() as f64 / wall,
        cpu / wall,
        percentile(&deltas, 0.5),
        percentile(&deltas, 0.95),
        deltas.first().copied().unwrap_or(0.0)
    );
}
