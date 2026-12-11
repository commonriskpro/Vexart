//! The run loop's frame pacing, driven through the real [`runtime::run_headless`] loop: a scene
//! that stays dirty must not render faster than the cap, the first frame after idle must not wait,
//! and an uncapped loop must not be slowed down.
//!
//! The probe is the presentation sink: every presented frame starts with one write that begins
//! with the cursor-save escape, and the sink stamps it. Needs an adapter (frames are really
//! painted): `cargo test -p vexart-rs --features gpu-tests --test frame_pacing`.
#![cfg(feature = "gpu-tests")]

use std::io::Write;
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use vexart_core::{Gpu, TransportMode};
use vexart_rs::reactive::{create_signal, Signal};
use vexart_rs::timers::{set_interval, set_timeout};
use vexart_rs::{boxed, host, runtime, text, App, AppConfig, FramePacing, Presentation};

/// Stamps the instant each presented frame is written.
struct Stamps(Arc<Mutex<Vec<Instant>>>);

impl Write for Stamps {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        // One frame is one write that opens with "save cursor" (ESC 7).
        if buf.starts_with(b"\x1b7") {
            self.0.lock().expect("stamps").push(Instant::now());
        }
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Run the loop under `pacing` for `run_for`; `script` gets the signal that repaints the scene and
/// runs inside the app's root (it schedules timers). Returns the frame stamps and the start time.
fn run_loop(pacing: FramePacing, run_for: Duration, script: impl FnOnce(Signal<u32>)) -> (Vec<Instant>, Instant) {
    let stamps = Arc::new(Mutex::new(Vec::new()));
    let config = AppConfig {
        width: 200,
        height: 100,
        gpu: Gpu::Eager,
        transport: TransportMode::Direct,
        presentation: Presentation::Writer(Box::new(Stamps(stamps.clone()))),
        frame_pacing: pacing,
        ..AppConfig::default()
    };
    let mut counter = None;
    let mut app = App::new(config, || {
        let n = create_signal(0u32);
        counter = Some(n);
        boxed().child(text(move || format!("{}", n.get())))
    })
    .expect("app");
    let n = counter.expect("signal");
    let start = Instant::now();
    app.in_root(|| {
        script(n);
        set_timeout(run_for, host::request_quit);
    });
    runtime::run_headless(&mut app).expect("run");
    let stamps = stamps.lock().expect("stamps").clone();
    (stamps, start)
}

fn fps(n: u32) -> FramePacing {
    FramePacing::fps(NonZeroU32::new(n).expect("non-zero"))
}

#[test]
fn a_scene_that_stays_dirty_is_held_to_the_cap() {
    // A timer writes a signal every millisecond: dirty on every wake, at most ~1000 frames a second.
    let (frames, _) = run_loop(fps(10), Duration::from_millis(1000), |set| {
        let mut n = 0;
        set_interval(Duration::from_millis(1), move || {
            n += 1;
            set.set(n);
        });
    });
    // 10 fps for a second is 10 frames, plus the first.
    assert!((3..=12).contains(&frames.len()), "{} frames in a second at a 10 fps cap", frames.len());
    // No two presented frames much closer than the interval. The stamp is the present, not the start
    // of the frame, so a slow frame followed by a fast one narrows the gap: the first frames carry
    // the one-time pipeline compilation, and they are skipped.
    for w in frames[2..].windows(2) {
        let gap = w[1] - w[0];
        assert!(gap >= Duration::from_millis(60), "frames {gap:?} apart at a 10 fps cap");
    }
}

#[test]
fn uncapped_is_not_slowed_down() {
    let (paced, _) = run_loop(fps(10), Duration::from_millis(500), |set| {
        let mut n = 0;
        set_interval(Duration::from_millis(1), move || {
            n += 1;
            set.set(n);
        });
    });
    let (free, _) = run_loop(FramePacing::Uncapped, Duration::from_millis(500), |set| {
        let mut n = 0;
        set_interval(Duration::from_millis(1), move || {
            n += 1;
            set.set(n);
        });
    });
    assert!(free.len() > paced.len() * 4, "uncapped {} frames, 10 fps cap {}", free.len(), paced.len());
}

#[test]
fn the_first_frame_after_idle_does_not_wait() {
    // 5 fps is a 200 ms interval. The scene is idle from the first frame until 600 ms, when a
    // timer changes it: that frame must come at once, not at some point of a 200 ms grid.
    let changed = Arc::new(Mutex::new(None::<Instant>));
    let mark = changed.clone();
    let (frames, _) = run_loop(fps(5), Duration::from_millis(900), move |set| {
        set_timeout(Duration::from_millis(600), move || {
            *mark.lock().expect("mark") = Some(Instant::now());
            set.set(1);
        });
    });
    let changed = changed.lock().expect("mark").expect("the timer ran");
    let next = frames.iter().find(|&&t| t >= changed).expect("a frame after the change");
    let latency = *next - changed;
    assert!(latency < Duration::from_millis(100), "first frame after idle came {latency:?} after the change");
}
