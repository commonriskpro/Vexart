//! Scaling probe: a static tree of N nodes, then the cost of one-signal updates, a full
//! relayout, a hover and a scroll at that size, plus memory per node.
//!
//! cargo run --release -p vexart-rs --features count-alloc --example scale -- 100 10000 100000
//!
//! Frames are producer-only (`Presentation::Discard`, 1920x1080). Prints one JSON object per size.

use std::time::Instant;
use vexart_core::TransportMode;
use vexart_rs::reactive::{create_signal, Signal};
use vexart_rs::style::*;
use vexart_rs::{boxed, sys, text, App, AppConfig, El, Presentation};

#[cfg(feature = "count-alloc")]
#[global_allocator]
static ALLOC: vexart_rs::alloc_count::Counting = vexart_rs::alloc_count::Counting;

fn live() -> i64 {
    #[cfg(feature = "count-alloc")]
    return vexart_rs::alloc_count::live_bytes();
    #[cfg(not(feature = "count-alloc"))]
    0
}

fn allocs() -> u64 {
    #[cfg(feature = "count-alloc")]
    return vexart_rs::alloc_count::snapshot().0;
    #[cfg(not(feature = "count-alloc"))]
    0
}

struct Sigs {
    label: Signal<u32>,
    color: Signal<u32>,
    width: Signal<f32>,
}

const COLS: usize = 10;

/// `rows` rows of `COLS` cells; a cell is a box and a text (2 nodes), a row adds one.
fn scene(rows: usize, s: &Sigs) -> El {
    let (label, color, width) = (s.label, s.color, s.width);
    boxed()
        .width(move || Dim::Px(width.get()))
        .height(1080.0)
        .bg(rgba(0x101014ff))
        .column()
        .scroll_y()
        .children(
            (0..rows)
                .map(|r| {
                    boxed().row().gap(4.0).height(36.0).shrink(0.0).children(
                        (0..COLS)
                            .map(|c| {
                                let first = r == 0 && c == 0;
                                let cell = boxed().width(150.0).height(32.0).radius(4.0).padding(4.0);
                                let cell = if first { cell.hover_bg(rgba(0x3a3a50ff)).bg(move || rgba(0x1a1a2400 | ((color.get() & 0x7f) << 8) | 0xff)) } else { cell.bg(rgba(0x1e1e2eff)) };
                                cell.child(if first {
                                    text(move || format!("cell {}", label.get())).size(14.0).color(rgba(0xe5e5e5ff))
                                } else {
                                    text(format!("c{r}.{c}")).size(14.0).color(rgba(0xe5e5e5ff))
                                })
                            })
                            .collect::<Vec<_>>(),
                    )
                })
                .collect::<Vec<_>>(),
        )
}

fn p50(v: &mut [f64]) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

fn measure(app: &mut App, n: usize, mut change: impl FnMut(&mut App, usize)) -> String {
    let (mut tot, mut lay, mut bld, mut sub) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let al = allocs();
    for k in 0..n {
        change(app, k);
        let t = Instant::now();
        if let Some(ft) = app.frame().unwrap() {
            tot.push(t.elapsed().as_secs_f64() * 1e3);
            lay.push(ft.layout_ns as f64 / 1e6);
            bld.push(ft.build_ns as f64 / 1e6);
            sub.push(ft.submit_ns as f64 / 1e6);
        }
    }
    let allocs = (allocs() - al) as f64 / n as f64;
    if tot.is_empty() {
        return "null".to_string();
    }
    format!("{{\"total\":{:.3},\"layout\":{:.3},\"build\":{:.3},\"submit\":{:.3},\"allocs\":{:.0}}}", p50(&mut tot), p50(&mut lay), p50(&mut bld), p50(&mut sub), allocs)
}

fn main() {
    let sizes: Vec<usize> = std::env::args().skip(1).filter_map(|a| a.parse().ok()).collect();
    for want in sizes {
        let rows = (want / (1 + 2 * COLS)).max(1);
        let sigs = std::cell::Cell::new(None::<(Signal<u32>, Signal<u32>, Signal<f32>)>);
        let (foot0, live0, a0) = (sys::memory().1, live(), allocs());
        let t = Instant::now();
        let mut app = App::new(
            AppConfig { width: 1920, height: 1080, transport: TransportMode::Direct, presentation: Presentation::Discard, ..AppConfig::default() },
            || {
                let s = Sigs { label: create_signal(0), color: create_signal(0), width: create_signal(1920.0) };
                sigs.set(Some((s.label, s.color, s.width)));
                scene(rows, &s)
            },
        )
        .expect("app");
        let (label, color, width) = sigs.get().unwrap();
        let build_ms = t.elapsed().as_secs_f64() * 1e3;
        let nodes = app.tree().len();
        let (live1, a1) = (live(), allocs());
        let tf = Instant::now();
        let first = app.frame().expect("frame").expect("first frame");
        let first_ms = tf.elapsed().as_secs_f64() * 1e3;
        let (foot1, live2) = (sys::memory().1, live());

        for k in 0..20 {
            app.in_root(|| label.set(k));
            app.frame().unwrap();
        }
        // Profiling aid: SCALE_LOOP=text|relayout repeats one case for SCALE_SECS seconds.
        if let Ok(which) = std::env::var("SCALE_LOOP") {
            let secs: f64 = std::env::var("SCALE_SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(8.0);
            let t0 = Instant::now();
            let mut k = 0u32;
            while t0.elapsed().as_secs_f64() < secs {
                k += 1;
                if which == "text" {
                    app.in_root(|| label.set(5000 + k));
                } else {
                    app.in_root(|| width.set(if k.is_multiple_of(2) { 1900.0 } else { 1920.0 }));
                }
                app.frame().unwrap();
            }
            return;
        }
        let text_update = measure(&mut app, 100, move |app, k| app.in_root(|| label.set(1000 + k as u32)));
        let paint_update = measure(&mut app, 100, move |app, k| app.in_root(|| color.set(k as u32)));
        let relayout = measure(&mut app, 40, move |app, k| app.in_root(|| width.set(if k.is_multiple_of(2) { 1900.0 } else { 1920.0 })));
        let hover = measure(&mut app, 100, |app, k| {
            let (x, y) = if k % 2 == 0 { (50, 20) } else { (400, 20) };
            app.feed(format!("\x1b[<35;{};{}M", x + 1, y + 1).as_bytes());
        });
        let scroll = measure(&mut app, 100, |app, k| {
            app.feed(format!("\x1b[<{};{};{}M", if k % 2 == 0 { 65 } else { 64 }, 50, 50).as_bytes());
        });
        let (rss, foot) = sys::memory();
        println!(
            "{{\"requested\":{want},\"nodes\":{nodes},\"buildMs\":{build_ms:.1},\"firstFrameMs\":{first_ms:.1},\"firstFrame\":{{\"layout\":{:.1},\"build\":{:.2},\"submit\":{:.2}}},\
\"heapBytesPerNode\":{:.0},\"heapAfterFirstFramePerNode\":{:.0},\"allocsPerNode\":{:.1},\"footprintMb\":{{\"beforeTree\":{:.1},\"afterFirstFrame\":{:.1},\"end\":{:.1}}},\"rssMb\":{:.1},\
\"textUpdate\":{text_update},\"paintUpdate\":{paint_update},\"fullRelayout\":{relayout},\"hover\":{hover},\"scroll\":{scroll}}}",
            first.layout_ns as f64 / 1e6, first.build_ns as f64 / 1e6, first.submit_ns as f64 / 1e6,
            (live1 - live0) as f64 / nodes as f64, (live2 - live0) as f64 / nodes as f64, (a1 - a0) as f64 / nodes as f64,
            foot0 as f64 / 1048576.0, foot1 as f64 / 1048576.0, foot as f64 / 1048576.0, rss as f64 / 1048576.0,
        );
        drop(app);
    }
}
