//! A small interactive app: a scrollable list, buttons, a text input, a reactive counter and
//! hover states.
//!
//!   cargo run --release -p vexart-rs --example interactive            # real terminal
//!   cargo run --release -p vexart-rs --example interactive -- --tick  # also a 1 s clock timer
//!   cargo run --release -p vexart-rs --example interactive -- --script OUTDIR
//!
//! `--script` is the headless mode: it feeds synthetic input bytes (wheel, click, typing, hover),
//! prints the resulting state and writes small PNGs (initial, scrolled, typed, hover) to OUTDIR.

#[path = "common/png.rs"]
mod png_out;
use png_out::png;
use std::time::Duration;
use vexart_core::TransportMode;
use vexart_rs::reactive::{create_signal, Signal};
use vexart_rs::style::*;
use vexart_rs::term::TermOptions;
use vexart_rs::{boxed, button, each, runtime, text, text_input, timers, App, AppConfig, El, Presentation};

const BG: u32 = 0x0a0a0aff;
const PANEL: u32 = 0x141414ff;
const LINE: u32 = 0x2a2a2aff;

pub(crate) struct Model {
    pub(crate) count: Signal<i32>,
    pub(crate) selected: Signal<usize>,
    pub(crate) input: Signal<String>,
    pub(crate) clock: Signal<u32>,
}

fn item(i: usize, selected: Signal<usize>) -> El {
    boxed()
        .row()
        .height(px(28.0))
        .padding_xy(10.0, 0.0)
        .align(Align::Center)
        .radius(4.0)
        .bg(move || if selected.get() == i { rgba(0x1d4ed8ff) } else { rgba(0x00000000) })
        .hover_bg(rgba(0x262626ff))
        .on_press(move |_| selected.set(i))
        .child(text(format!("item {:03}", i)).color(rgba(0xe5e5e5ff)))
}

fn view(m: &Model) -> El {
    let (count, selected, input, clock) = (m.count, m.selected, m.input, m.clock);
    let list = boxed()
        .width(px(280.0))
        .height(Dim::Pct(100.0))
        .column()
        .padding(6.0)
        .bg(rgba(PANEL))
        .border(Border { width: 1.0, color: rgba(LINE) })
        .radius(8.0)
        .scroll_y()
        .scrollbar(rgba(0x525252ff))
        .child(each(|| (0..200).collect::<Vec<usize>>(), |i| *i, move |i| item(i, selected)).column());
    let side = boxed()
        .column()
        .gap(12.0)
        .width(px(300.0))
        .child(text(move || format!("count: {}", count.get())).size(20.0).weight(700).color(rgba(0xffffffff)))
        .child(
            boxed()
                .row()
                .gap(8.0)
                .child(button("-", move || count.set(count.get_untracked() - 1)))
                .child(button("+", move || count.set(count.get_untracked() + 1)))
                .child(button("reset", move || count.set(0))),
        )
        .child(text("name").size(12.0).color(rgba(0x737373ff)))
        .child(text_input(input, "type here").width(px(280.0)))
        .child(text(move || format!("hello, {}", input.get_clone())).color(rgba(0xa3a3a3ff)))
        .child(text(move || format!("selected: item {:03}", selected.get())).color(rgba(0xa3a3a3ff)))
        .child(text(move || format!("clock: {} s", clock.get())).color(rgba(0x737373ff)));
    boxed()
        .column()
        .width(Dim::Pct(100.0))
        .height(Dim::Pct(100.0))
        .padding(16.0)
        .gap(12.0)
        .bg(rgba(BG))
        .child(text("vexart-rs interactive").size(18.0).weight(700).color(rgba(0xffffffff)))
        .child(boxed().row().gap(16.0).height(Dim::Pct(100.0)).child(list).child(side))
}

pub(crate) fn build(config: AppConfig) -> (App, Model) {
    let mut slot = None;
    let app = App::new(config, || {
        let m = Model { count: create_signal(0), selected: create_signal(0), input: create_signal(String::new()), clock: create_signal(0) };
        let v = view(&m);
        slot = Some(m);
        v
    })
    .expect("app");
    (app, slot.unwrap())
}

/// `build` with an `error_boundary` whose timer panics after `ms` milliseconds (see `--contained-panic-after`).
fn contained(config: AppConfig, ms: u64) -> (App, Model) {
    use vexart_rs::error::{error_boundary, set_reporter};
    let mut slot = None;
    let app = App::new(config, || {
        let m = Model { count: create_signal(0), selected: create_signal(0), input: create_signal(String::new()), clock: create_signal(0) };
        set_reporter(|info| {
            // Stderr is the terminal here: a line the pty test can look for.
            eprint!("CONTAINED-PANIC {} (panicked: {})\r\n", info.message, info.panicked);
        });
        let guarded = error_boundary(
            move || {
                timers::set_timeout(Duration::from_millis(ms), || panic!("deliberate panic inside a boundary"));
                Ok::<_, std::convert::Infallible>(text("guarded"))
            },
            |info, _retry| text(format!("failed: {}", info.message)),
        );
        let v = boxed().column().width(Dim::Pct(100.0)).height(Dim::Pct(100.0)).child(guarded).child(view(&m));
        slot = Some(m);
        v
    })
    .expect("app");
    (app, slot.unwrap())
}

pub(crate) fn sgr(button: u32, x: u32, y: u32, press: bool) -> Vec<u8> {
    format!("\x1b[<{};{};{}{}", button, x + 1, y + 1, if press { 'M' } else { 'm' }).into_bytes()
}

fn script(dir: &str) {
    std::fs::create_dir_all(dir).unwrap();
    let (w, h) = (640u32, 400u32);
    let (mut app, m) = build(AppConfig { width: w, height: h, transport: TransportMode::Direct, presentation: Presentation::Discard, ..AppConfig::default() });
    let shot = |app: &mut App, name: &str| {
        let rgba = app.render_rgba().unwrap();
        png(&format!("{}/{}.png", dir, name), &rgba, w as usize, h as usize, 1);
    };
    shot(&mut app, "1-initial");
    for _ in 0..3 {
        app.feed(&sgr(65, 100, 200, true));
    }
    shot(&mut app, "2-scrolled");
    for _ in 0..3 {
        app.feed(&sgr(0, 372, 96, true));
        app.feed(&sgr(0, 372, 96, false));
    }
    app.frame().unwrap();
    println!("count after 3 clicks on +: {}", m.count.get_clone_untracked());
    app.feed(&sgr(0, 400, 190, true));
    app.feed(&sgr(0, 400, 190, false));
    app.feed(b"vexart");
    shot(&mut app, "3-typed");
    println!("input value: {:?} focused: {:?}", m.input.get_clone_untracked(), app.focused());
    app.feed(&sgr(35, 100, 100, true));
    shot(&mut app, "4-hover");
    println!("selected: {}", m.selected.get_clone_untracked());
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut tick = false;
    let mut panic_after = None::<u64>;
    let mut contained_panic_after = None::<u64>;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--tick" => tick = true,
            // Test hook (tests/pty_lifecycle.rs): panic inside the run loop after N milliseconds,
            // to check that the terminal is restored on a panic.
            "--panic-after" => panic_after = Some(args.next().and_then(|v| v.parse().ok()).expect("--panic-after MILLIS")),
            // Test hook: the same panic, in a timer inside an `error_boundary`: it must be contained
            // (reported, the fallback shown), the app keeps running and the terminal is not restored.
            "--contained-panic-after" => contained_panic_after = Some(args.next().and_then(|v| v.parse().ok()).expect("--contained-panic-after MILLIS")),
            "--script" => return script(&args.next().expect("--script OUTDIR")),
            other => panic!("unknown flag {other}"),
        }
    }
    let (mut app, m) = match contained_panic_after {
        Some(ms) => contained(AppConfig::from_env(), ms),
        None => build(AppConfig::from_env()),
    };
    // No timer unless asked: an idle app must not wake up.
    if tick {
        app.in_root(|| {
            let clock = m.clock;
            timers::set_interval(Duration::from_secs(1), move || clock.set(clock.get_clone_untracked() + 1));
        });
    }
    if let Some(ms) = panic_after {
        app.in_root(|| {
            timers::set_timeout(Duration::from_millis(ms), || panic!("--panic-after: deliberate panic for the terminal-restore test"));
        });
    }
    runtime::run(&mut app, TermOptions::interactive()).expect("run");
}
