//! The README's hello world: a counter with a styled button.
//!
//!   cargo run --release -p vexart-rs --example counter

use vexart_rs::framework::{mount, AppOptions};
use vexart_rs::reactive::create_signal;
use vexart_rs::style::*;
use vexart_rs::styled::{button, card, card_content, card_title};
use vexart_rs::{boxed, text, El};

/// The view: a card with the count and a button that increments it.
pub fn view() -> El {
    let count = create_signal(0u32);
    boxed().padding(24.0).child(card().width(px(260.0)).children((
        card_title("Counter"),
        card_content(text(move || format!("clicked {} times", count.get())).size(14.0)),
        card_content(button("Click me").on_press(move || count.set(count.get_untracked() + 1))),
    )))
}

#[allow(dead_code)]
fn main() {
    mount(AppOptions::new("counter"), |_| view()).expect("mount");
}
