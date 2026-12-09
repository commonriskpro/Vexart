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

### Partial emission (opt-in)

`AppConfig::partial_emit` (or `VEXART_PARTIAL_EMIT=1|force` through `AppConfig::from_env()`, or
`AppOptions::partial_emission`) makes the frontend send only what changed. A frame is still painted
whole, on a scene target; the paint walk records the *footprint* of every draw (pixel bounds with
shadow, glow, ring and text overhang, plus a hash of the exact instance bytes, scissor, text and
style), the target is cut into 32 px tiles that each keep an order-dependent hash of the footprints over
them, and the tiles whose hash changed are the damage. That damage goes to `Context::recompose`
(`Full`, `Nothing`, or `Rects`), and the engine reads back and sends only those rectangles as Kitty
`a=f` patches. A frame whose footprints did not change draws nothing and sends nothing. Moves,
removals, restyles, stacking order, portals, scroll, transforms, filters and backdrop filters are all
covered because the old and new footprints are both in the tiles; a backdrop filter folds a digest of
the tiles under it into its own hash, and a surface (transform, rounded clip, group opacity) is one
footprint, its composited quad. Default frames are unchanged (the field is `None`). The terminal must
answer the capability probe first (`force` skips it); until then frames stay whole. Inside tmux partial
emission is never armed, `force` included (`AppConfig::full_frames_only`, set by `AppConfig::from_env` and by
`build_app` from the same tmux test the TypeScript compositor uses for `fullFramesOnly`): frames always go out
whole there.

`tests/partial_emit.rs` runs the dashboard scenes, `interactive`, `showcase` and an effects stress scene
(shadow, glow, rotation, filter, group opacity, rounded scroll clip, canvas, z-order flips, hidden nodes,
backdrop blur) once with whole frames and once partially and requires the presented target to be
byte-identical after every step (with the probe disabled; a mutation that shrinks a footprint makes
it fail). It also checks that an unchanged frame writes nothing and a change writes `a=f` patches.

Measured on 2026-12-09 on an Apple Silicon Mac (Metal), release build, 1920x1080, 300 frames after 40
warm-up, three interleaved runs, medians (the runs agreed within 2 %), `VEXART_PARTIAL_EMIT=force`
(no probe), load average 1.7 to 4.2, other work on the machine. Producer only (`--output discard`,
`count-alloc` binary, so the allocation column is exact):

| Scene, transport | whole p50 / p95 ms | partial p50 / p95 ms | allocs / frame | footprint MB | payload B / frame |
|---|---|---|---|---|---|
| dashboard (about 45 % of the pixels change), direct | 1.75 / 1.80 | 2.11 / 2.15 | 247 -> 297 | 47 -> 59 | 204,821 (whole in both: over the 50 % policy limit once merged) |
| text-heavy (one of 40 lines changes), direct | 1.41 / 1.52 | 1.04 / 1.15 | 137 -> 226 | 48 -> 70 | 250,542 -> 11,418 |
| heavy-bg (a few cells change), direct | 2.51 / 2.56 | 1.92 / 1.99 | 604 -> 678 | 59 -> 75 | 332,588 -> 6,270 |
| dashboard, shm | 1.64 / 1.71 | 1.99 / 2.06 | 223 -> 273 | 42 -> 53 | 8,294,400 (both) |
| text-heavy, shm | 1.40 / 1.47 | 1.48 / 1.55 | 123 -> 185 | 43 -> 59 | 8,294,400 (both) |

Limits of the producer-only rows: with `--output discard` the shm transport uses a private segment per
frame (`emit_frame_shm_owned`), which the engine never patches, so the shm rows show only the cost of
partial mode (about 0.1 to 0.35 ms: the scene target, the footprint hashing, the recomposition and the
patch base the engine keeps) and none of the benefit. The shm benefit needs a consumer draining the ring,
which is the end-to-end table. The extra memory is the scene target (8 MB) plus the engine's patch base.

End to end behind the stand-in consumer (`scripts/terminal-standin.ts` on a pty: a stand-in, not a
terminal; it reads and unlinks shm segments and inflates direct images, and answers the DSR query after
each frame), same scenes, p50 / p95 ms from the start of the frame until the consumer has processed
it; TypeScript rows are `scripts/frame-breakdown.tsx --consumer=builtin` with `VEXART_PARTIAL_EMIT=1`
for the partial column (`dashboard-1080p-animated`, `text-heavy-40`):

| Scene, transport | Rust whole | Rust partial | TypeScript whole | TypeScript partial |
|---|---|---|---|---|
| dashboard, shm | 2.70 / 3.13 | 3.07 / 3.47 | 4.10 / 4.80 | 4.21 / 4.88 |
| dashboard, direct | 7.24 / 7.46 | 7.59 / 7.75 | 8.54 / 8.97 | 8.69 / 9.26 |
| text-heavy, shm | 2.47 / 2.88 | 1.00 / 1.12 | 3.53 / 4.27 | 1.56 / 2.26 |
| text-heavy, direct | 7.25 / 7.61 | 1.53 / 1.83 | 8.30 / 8.76 | 1.85 / 2.61 |
| heavy-bg, shm | 3.40 / 3.82 | 1.87 / 1.95 | n/a | n/a |
| heavy-bg, direct | 9.84 / 10.07 | 2.10 / 2.19 | n/a | n/a |

Rust RSS at the end of the run, whole -> partial: dashboard 32 -> 33 MB shm, 37 -> 38 direct; text-heavy
33 -> 37 shm, 38 -> 44 direct. What this does and does not say: partial emission pays when little of the
screen changes (1.8 to 4.7 times less end-to-end time on the small-change scenes, and 95 to 98 % fewer bytes on direct),
costs 0.1 to 0.4 ms when most of it changes each frame (the dashboard), and costs 11 to 22 MB of footprint (1 to 6 MB of RSS). The stand-in
is not a terminal: no real terminal was measured, and the mode is NOT validated on a real terminal
(`docs/packages/native-wgpu-boundary.md` has the commands to do so). One machine, one scene family, a
shared machine.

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

Footprint at 100k (245 -> 253 MB while heap and RSS fell): not a regression. Footprint is the
heap (2351 B x 99,983 nodes = 235 MB) plus about 22 MB of fixed GPU and driver state, and the two
runs now reproduce at 255 to 257 MB. The older baseline reported *less* footprint than its own
live heap (2542 B x 99,983 = 254 MB against 245 MB), which is only possible when the OS had
compressed part of the heap at the time of that measurement (`phys_footprint` counts compressed
pages at their compressed size), so the baseline number was the outlier; the heap bytes are the
reliable series. Heap per node is 2312 B at this tip (2351 after the first frame; +21 B from the
incremental-rounding fields below).

Frame times of the scale probe, p50 ms, producer only (`layout` is the layout pass inside it):

| Nodes | one text change | one paint change | hover | scroll | full relayout (root width) |
|---|---|---|---|---|---|
| 9,998 before | 2.25 (layout 0.63) | 1.44 | 1.41 | 1.42 | 3.28 (1.57) |
| 9,998 now | 1.68 (0.12) | 1.44 | 1.43 | 1.43 | 2.54 (0.99) |
| 99,983 before | 9.55 (7.66) | 1.46 | 1.43 | 1.43 | 18.7 (16.9) |
| 99,983 now | 3.43 (1.61) | 1.43 | 1.40 | 1.42 | 12.9 (11.1) |

A paint-only change (hover, colour, scroll) never runs layout (0.001 ms) and costs the same at
100 and 100,000 nodes: the paint walk only visits what is visible.

### Layout tree ownership (decision)

The measured cost of a one-leaf text change at 100k nodes was 7.7 ms of layout, of which 6.0 ms
was `round_pass` (our own pixel snapping, a walk over every node). That part did not need a tree
owned by this crate: `round_pass` is now incremental. A node is visited when its parent was
visited and it is on the path from a node marked for layout to the root, or its unrounded
absolute box differs from the one last seen (`Node::ab`, 16 bytes, plus a flag). A layout depends
only on a node's box and on the dirty nodes below it, so a node that kept its box keeps its
subtree's layout. The text change fell from 7.7 to 1.6 ms of layout (9.5 to 3.4 ms a frame), the
full relayout from 16.9 to 11.1 ms. `tests/props.rs` checks every node rectangle against a fresh
layout after each of eight changes (and fails if the path rule is removed).

Implementing taffy's low-level traits (`LayoutPartialTree`, `CacheTree`, the flex / grid / block
container traits) on `Tree` was evaluated and **not done**. What it would still buy: about 550
bytes a node (taffy's copy of the style, 552 B, would be computed on demand from `Style`) and
the removal of the second tree. What it costs: taffy's traits make the node store, the child
lists, the cache and the style views all ours to implement for three layout algorithms, the
`adapt_to_parent` rules (which rewrite a child's taffy style from its parent's) would have to
move into the style view, and the ellipsis/measure and grid-area paths all talk to
`TaffyTree` directly. That is a rewrite of the layout core with no change in what the user sees,
and the remaining time cost it targeted (rounding) is gone. Per node, the heap is 2.3 KB of
which the layout style and cache are about 1 KB: worth doing when memory per node becomes the
limit (a 1M-node scene), not before.

### Final guard (producer-only, `--output discard`)

Dashboard 1920x1080, shm transport, 400 frames after 40 warm-up, p50 ms of the frame, four
interleaved runs of the starting tip `c022614` and of this tip (release builds, bench lock held,
load average 2.3 to 3.3, so these are shared-machine numbers and say nothing end to end):

| | total | layout | build | submit | present | allocs / frame | footprint |
|---|---|---|---|---|---|---|---|
| `c022614` | 1.634 to 1.644 | 0.030 | 0.006 | 0.074 | 1.52 to 1.53 | 223.1 | 42 MB |
| this tip | 1.637 to 1.643 | 0.029 | 0.006 | 0.074 | 1.52 to 1.53 | 223.1 | 42 MB |

Footprint under a pty at 1280x800, idle: counter 28 MB and 28 MB, showcase 31 to 32 MB and 32 MB.
Release example binaries: counter 4,231,968 and 4,232,016 bytes, showcase 4,977,840 and 4,994,432.

### Class mapper

`El::class` on a 12-token string (`examples/classbench.rs`): typed builder 52 ns per node and one
allocation; class string already parsed 575 ns and 8 allocations (the theme-token closures and the
hover state box are allocated per node); parsed for the first time 868 ns and 9 allocations.

## Known gaps against the TypeScript frontend

Plugins, `keepAlive` routes, tmux placeholder transport, hot reload, `TextareaHandle`,
multi-node and wrapped-line text selection, more than one `App` per thread. Full list with reasons: [PARITY.md](PARITY.md). Relation to the
TypeScript frontend: [docs/RUST-FRONTEND.md](../../docs/RUST-FRONTEND.md).
