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

Measured on an Apple Silicon Mac (Metal), release build with fat LTO, 1920x1080, `--output discard`
(**producer only**: layout, build, GPU submit, readback and Kitty encode, no terminal consumer),
three interleaved runs per binary, p50 of 300 frames, `uptime` load average 1.5 to 6 (round 2
of three was disturbed by other work on the machine and is not used). `count-alloc` binaries for all
three versions. Commit `d476080` is the first benchmarkable state, `36d9e2e` the tip before the
allocation and memory work.

| Case (p50 total ms, allocations per frame) | d476080 | 36d9e2e | now |
|---|---|---|---|
| dashboard | 1.65 ms, 243 | 1.65 ms, 243 | 1.65 ms, 223 |
| text-heavy (40 lines, one changes) | 1.40 ms, 139 | 1.39 ms, 139 | 1.39 ms, 123 |
| long-list (1000 rows scrolled) | n/a | 1.54 ms, 117 | 1.55 ms, 111 |
| showcase steady hover, 6 tabs | n/a | 1.09 to 1.52 ms, 255 to 559 | 1.04 to 1.45 ms, 147 to 425 |
| showcase tab switch, 6 tabs | n/a | 1.47 to 2.07 ms, 1.6k to 3.5k | 1.31 to 1.87 ms, 1.0k to 2.6k |

What the milliseconds are made of (dashboard): layout 0.03, tree walk 0.006, GPU submit 0.08,
readback + Kitty encode 1.53. The frontend itself is about 0.12 ms of a 1.65 ms frame; the rest is
`vexart-core`'s presentation, which this crate does not own. A steady frame allocates about 220
times, and almost all of it is outside this crate (attribution below).

Allocation attribution (`count-alloc` plus a backtrace recorder; see `alloc_count::trace_arm`,
set `VEXART_ALLOC_TRACE=1` for `dashboard` and `showcase --bench`, build with
`CARGO_PROFILE_RELEASE_STRIP=none` to have symbols). Per frame, after the work:

| Case | wgpu/Metal | taffy | vexart-core | sycamore-reactive | vexart-rs |
|---|---|---|---|---|---|
| dashboard | 108 | 92 | 21 | 1 | 1 |
| text-heavy | 92 | 6 | 21 | 0 | 1 |
| long-list | 94 | 0 | 16 | 1 | 0 |
| showcase hover (inputs tab) | 242 | 0 | 17 | 0 | 4.5 |
| showcase tab switch (inputs tab, builds 150 nodes) | 200 | 684 | 47 | 193 | 788 |

The `vexart-rs` allocations of the dashboard are the scene's own `format!` for the frame counter; of
the showcase hover, the tabs effect re-run (sycamore tracks dependencies in a `SmallVec` with one
inline slot, so an effect reading two signals allocates on every re-run). The `vexart-core`
remainder is Kitty/readback (not touched here). `taffy` is about two allocations per dirty flex
container (its item and line lists): the dashboard changes 18 widths a frame. Before this work
`vexart-core` cost 127 to 218 allocations a hover frame (font face lookup, family lists, line
vectors per measure); it is 15 to 21 now (`query_face` memoised, scratch buffers kept).

### Memory

Footprint (`phys_footprint`) under a pty at 1280x800 with shared-memory transport, idle: counter
30 MB, `app` 30 MB, showcase 32 MB (31 MB for `36d9e2e`). A bare `Context` with one text batch and
one readback is 42 MB with the direct transport (`memprobe`, `vmmap`): about 15 MB of GPU textures
(target 8.3 MB, atlas 4 MB), 10 MB of Metal driver state, 10 MB of heap; the tree of a 150-node
showcase tab is under 1 MB. Idle CPU of the showcase over 10 s: 0.00 %.

Per node (`examples/scale.rs`, static grid of cells: one box and one text per cell):
`Node` 568 -> 360 bytes and `Style` 412 -> 196 (gradient, shadows, glow, transform and filters
moved to a boxed `Fx`, allocated only for boxes that use them). The rest of a node is taffy's
own copy of the style (552 bytes), its layout cache (408) and two layouts (184).

| Nodes | heap bytes/node (36d9e2e -> now) | footprint MB | RSS MB | build ms | first frame ms |
|---|---|---|---|---|---|
| 86 | 6493 -> 5993 (fixed costs dominate) | 44.4 -> 44.0 | n/a | 20.6 -> 19.6 | 59.6 -> 34.1 |
| 9,998 | 3260 -> 2915 | 79.5 -> 72.0 | n/a | 18.3 -> 17.6 | 60.8 -> 42.5 |
| 99,983 | 2542 -> 2280 | 245.4 -> 253.4 | 376 -> 305 | 70.4 -> 58.9 | 381.9 -> 203.9 |

(Footprint at 100k went up 3 % while heap and RSS went down 10 % and 19 %: not explained; the
number is reproducible.) Frame times of the scale probe, p50 ms (before -> now), producer only:

| Nodes | one text change | one paint change | hover | scroll | full relayout (root width) |
|---|---|---|---|---|---|
| 9,998 | 2.74 -> 2.30 | 1.47 -> 1.46 | 1.46 -> 1.46 | 1.46 -> 1.45 | 4.09 -> 3.84 |
| 99,983 | 14.2 -> 9.2 | 1.47 -> 1.48 | 1.45 -> 1.47 | 1.45 -> 1.46 | 30.4 -> 27.7 |

A paint-only change (hover, colour, scroll) never runs layout (0.001 ms) and costs the same at
100 and 100,000 nodes: the paint walk only visits what is visible. A one-leaf text change is
linear in the siblings along its path: `Tree::update_reach` was a whole-tree walk and is now
incremental (it took half of the layout time at 100k); what remains is taffy's `round_layout`
over every node (5.8 ms at 100k) and its flex pass over a 10k-row container. Removing that
needs the layout tree owned by this crate (taffy's traits implemented on `Tree`: no per-node
`taffy::Style` copy, about 600 bytes a node less, and rounding of only the changed subtrees).

### Class mapper

`El::class` on a 12-token string (`examples/classbench.rs`): typed builder 52 ns per node and one
allocation; class string already parsed 575 ns and 8 allocations (the theme-token closures and the
hover state box are allocated per node); parsed for the first time 868 ns and 9 allocations.

## Known gaps against the TypeScript frontend

Particles, canvas commands beyond rect, circle and
line, painted and mouse-driven text selection, plugins, `keepAlive` routes, tmux placeholder
transport, hot reload. Full list with reasons: [PARITY.md](PARITY.md). Relation to the
TypeScript frontend: [docs/RUST-FRONTEND.md](../../docs/RUST-FRONTEND.md).
