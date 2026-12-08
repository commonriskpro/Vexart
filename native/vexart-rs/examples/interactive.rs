//! A small interactive app: a scrollable list, buttons, a text input, a reactive counter and
//! hover states.
//!
//!   cargo run --release -p vexart-rs --example interactive            # real terminal
//!   cargo run --release -p vexart-rs --example interactive -- --tick  # also a 1 s clock timer
//!   cargo run --release -p vexart-rs --example interactive -- --script OUTDIR
//!
//! `--script` is the headless mode: it feeds synthetic input bytes (wheel, click, typing, hover),
//! prints the resulting state and writes small PNGs (initial, scrolled, typed, hover) to OUTDIR.

use std::time::Duration;
use vexart_core::TransportMode;
use vexart_rs::reactive::{create_signal, Signal};
use vexart_rs::style::*;
use vexart_rs::term::TermOptions;
use vexart_rs::{boxed, button, each, runtime, text, text_input, timers, App, AppConfig, El, Presentation};

const BG: u32 = 0x0a0a0aff;
const PANEL: u32 = 0x141414ff;
const LINE: u32 = 0x2a2a2aff;

struct Model {
    count: Signal<i32>,
    selected: Signal<usize>,
    input: Signal<String>,
    clock: Signal<u32>,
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
        .child(
            boxed()
                .width(px(280.0))
                .padding_xy(10.0, 7.0)
                .radius(6.0)
                .bg(rgba(PANEL))
                .border(Border { width: 1.0, color: rgba(0x404040ff) })
                .child(text_input(input, "type here")),
        )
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

fn build(config: AppConfig) -> (App, Model) {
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

fn sgr(button: u32, x: u32, y: u32, press: bool) -> Vec<u8> {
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
    while let Some(a) = args.next() {
        match a.as_str() {
            "--tick" => tick = true,
            "--script" => return script(&args.next().expect("--script OUTDIR")),
            other => panic!("unknown flag {other}"),
        }
    }
    let (mut app, m) = build(AppConfig::default());
    // No timer unless asked: an idle app must not wake up.
    if tick {
        app.in_root(|| {
            let clock = m.clock;
            timers::set_interval(Duration::from_secs(1), move || clock.set(clock.get_clone_untracked() + 1));
        });
    }
    runtime::run(&mut app, TermOptions::interactive()).expect("run");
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
