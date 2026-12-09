//! A small app that runs without a terminal and serves the devtools socket: the fixture the
//! devtools tests drive, and a way to try `vexart inspect` without a Kitty terminal.
//!
//!   VEXART_DEVTOOLS=1 cargo run --release -p vexart-rs --features devtools --example devtools_app
//!   vexart inspect tree

use vexart_core::{Gpu, TransportMode};
use vexart_rs::reactive::create_signal;
use vexart_rs::style::*;
use vexart_rs::styled::{button, card, card_content, card_title};
use vexart_rs::{boxed, runtime, text, App, AppConfig, Presentation};

fn main() {
    let config = AppConfig {
        width: 640,
        height: 360,
        gpu: Gpu::Eager,
        transport: TransportMode::Direct,
        presentation: Presentation::Discard,
        ..AppConfig::default()
    };
    let mut app = App::new(config, || {
        let count = create_signal(0u32);
        vexart_rs::devtools::expose_signal("count", *count);
        boxed().padding(24.0).child(card().width(px(260.0)).children((
            card_title("Counter"),
            card_content(text(move || format!("clicked {} times", count.get())).size(14.0)),
            card_content(button("Click me").on_press(move || count.set(count.get_untracked() + 1))),
        )))
    })
    .expect("an adapter is needed to render");
    runtime::run_headless(&mut app).expect("run");
}
