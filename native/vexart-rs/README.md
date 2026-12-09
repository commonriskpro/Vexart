# vexart-rs

A pure-Rust frontend for the Vexart terminal UI engine. Same renderer as the TypeScript
frontend (`vexart-core`: WGPU painting, Kitty graphics output), but the scene graph, reactivity,
layout and components are Rust: [sycamore-reactive](https://crates.io/crates/sycamore-reactive)
signals, [taffy](https://crates.io/crates/taffy) flex and grid layout, no JavaScript runtime.

**Status: experimental prototype.** It runs the examples below and passes its test suite, but
the API is not stable and it is not published. See [PARITY.md](PARITY.md) for the exact surface
against the TypeScript packages.

## Hello world

```rust
use vexart_rs::framework::{mount, AppOptions};
use vexart_rs::reactive::create_signal;
use vexart_rs::style::*;
use vexart_rs::styled::{button, card, card_content, card_title};
use vexart_rs::{boxed, text, El};

pub fn view() -> El {
    let count = create_signal(0u32);
    boxed().padding(24.0).child(card().width(px(260.0)).children((
        card_title("Counter"),
        card_content(text(move || format!("clicked {} times", count.get())).size(14.0)),
        card_content(button("Click me").on_press(move || count.set(count.get_untracked() + 1))),
    )))
}

fn main() {
    mount(AppOptions::new("counter"), |_| view()).expect("mount");
}
```

This is `examples/counter.rs`; `tests/example_counter.rs` compiles it and clicks the button.

## Concepts

- **El**: a builder for one node (`boxed()`, `text()`, `image()`). Style methods take plain
  values or closures; a closure becomes a reactive binding that re-runs when its signals change.
- **Signals and effects** drive updates. A change marks only layout or only paint dirty.
- **`show` / `each`**: dynamic regions. Each child is built in its own scope, disposed on removal.
- **headless**: behaviour without looks (inputs, editor, collections, overlays, form, markdown,
  code, diff). **styled**: the Void theme on top, with a theme signal; switching it repaints all.
- **framework**: `router` (nested routes, params, layouts with outlets, redirects, guards, not
  found), `mount` (terminal detection, transport choice, quit keys), `El::class("...")` mapper
  with a parse-once cache. Typed builders are the preferred path; `class` is ergonomic sugar.
- **hooks / data / tasks**: terminal size, input subscription, focus, selection state;
  `use_query` / `use_mutation`; background work with a wake fd polled by the run loop.

## Examples

`cargo run --release -p vexart-rs --example <name>`: `counter`, `hello`, `dashboard`,
`interactive`, `gallery`, `showcase` (six Void tabs), `app` (router app), `memprobe`.
`showcase` and `app` take `--script DIR` to render PNGs headlessly.

## Features

| Feature | Contents | Default |
|---|---|---|
| `headless` | components without styling | via `framework` |
| `markdown` | markdown parser for the markdown component | via `styled` |
| `styled` | Void theme and styled components | yes |
| `framework` | router, mount, class mapper | yes |
| `gpu-tests` | tests that need a GPU | off |
| `count-alloc` | counting allocator and per-frame allocation counters | off |

## Terminal requirements

A terminal with the Kitty graphics protocol (Kitty, Ghostty, WezTerm, Herdr) and a GPU adapter
for WGPU. Local terminals use shared-memory transport, SSH uses direct. Inside tmux the frame goes
direct (the TypeScript placeholder transport is not wired here). Non-TTY stdout is refused unless
`AppOptions::allow_non_tty`.

## Performance and memory

Earlier measurements on the development machine (not re-run for this document): about 41 MB
footprint for the showcase, and a steady hover frame costing 255 to 559 allocations (dashboard
243), mostly in taffy and wgpu rather than in this crate. Treat these as a baseline, not a
guarantee; the `count-alloc` feature and `examples/memprobe.rs` reproduce them.

## Known gaps against the TypeScript frontend

Font registration (needs a native API), particles, canvas commands beyond rect, circle and
line, painted and mouse-driven text selection, plugins, `keepAlive` routes, tmux placeholder
transport, hot reload. Full list with reasons: [PARITY.md](PARITY.md). Relation to the
TypeScript frontend: [docs/RUST-FRONTEND.md](../../docs/RUST-FRONTEND.md).
