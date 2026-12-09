//! Terminal resize: the target is replaced, the scene reflows, nothing accumulates.
//! Needs an adapter: `cargo test -p vexart-rs --features gpu-tests`.
#![cfg(feature = "gpu-tests")]

use vexart_core::TransportMode;
use vexart_rs::{boxed, pct, rgba, text, App, AppConfig, Presentation};

fn make(w: u32, h: u32) -> App {
    App::new(
        AppConfig { width: w, height: h, transport: TransportMode::Direct, presentation: Presentation::Discard, ..AppConfig::default() },
        || boxed().column().width(pct(100.0)).height(pct(100.0)).bg(rgba(0x204060ff)).padding(4.0).child(boxed().height(10.0).stretch().bg(rgba(0xff0000ff))).child(text("resize me")),
    )
    .expect("adapter")
}

fn px(buf: &[u8], w: usize, x: usize, y: usize) -> [u8; 4] {
    let o = (y * w + x) * 4;
    [buf[o], buf[o + 1], buf[o + 2], buf[o + 3]]
}

#[test]
fn test_resize_reflows_and_redraws_at_the_new_size() {
    let mut app = make(120, 80);
    let a = app.render_rgba().unwrap();
    assert_eq!(a.len(), 120 * 80 * 4);
    assert_eq!(px(&a, 120, 60, 8), [0xff, 0, 0, 0xff]);
    assert_eq!(px(&a, 120, 118, 78), [0x20, 0x40, 0x60, 0xff]);
    app.resize(300, 200).unwrap();
    let b = app.render_rgba().unwrap();
    assert_eq!(b.len(), 300 * 200 * 4);
    // The root follows the new size: the red bar spans the new width, the background the new height.
    assert_eq!(px(&b, 300, 290, 8), [0xff, 0, 0, 0xff]);
    assert_eq!(px(&b, 300, 150, 195), [0x20, 0x40, 0x60, 0xff]);
    assert_eq!(app.size(), (300, 200));
    // Shrinking works too, and a frame after a resize presents.
    app.resize(64, 40).unwrap();
    assert!(app.frame().unwrap().is_some(), "a resize forces a repaint");
    assert!(app.frame().unwrap().is_none());
}

#[test]
fn test_resize_storm_keeps_one_target_and_flat_memory() {
    let mut app = make(200, 100);
    app.frame().unwrap();
    let sizes = [(200u32, 100u32), (640, 360), (90, 50), (1280, 720), (333, 222), (1024, 768), (80, 24)];
    // Warm up so pools and caches reach their steady state before measuring.
    for round in 0..40 {
        let (w, h) = sizes[round % sizes.len()];
        app.resize(w, h).unwrap();
        app.frame().unwrap();
    }
    let (rss0, foot0) = vexart_rs::sys::memory();
    for round in 0..400 {
        let (w, h) = sizes[round % sizes.len()];
        app.resize(w, h).unwrap();
        app.frame().unwrap().expect("repainted");
        let stats = app.core().resource_stats().unwrap();
        assert_eq!(stats.target_count, 1);
        assert!(
            stats.current_usage <= (1280 * 720 * 4) as u64 + 4096,
            "only the current target is resident, got {} bytes after {w}x{h}",
            stats.current_usage
        );
    }
    let (rss1, foot1) = vexart_rs::sys::memory();
    let grew = foot1.saturating_sub(foot0) as f64 / 1048576.0;
    eprintln!("resize storm: rss {:.1} -> {:.1} MB, footprint {:.1} -> {:.1} MB", rss0 as f64 / 1048576.0, rss1 as f64 / 1048576.0, foot0 as f64 / 1048576.0, foot1 as f64 / 1048576.0);
    assert!(grew < 24.0, "footprint grew {grew:.1} MB over 400 resizes");
    assert_eq!(app.tree().len(), app.tree().layout_node_count());
}
