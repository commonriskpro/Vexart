# vexart-rs

The frontend of the Vexart terminal UI engine, in pure Rust. It sits on `vexart-core` (WGPU painting, Kitty
graphics output); the scene graph, reactivity, layout and components are Rust: [sycamore-reactive](https://crates.io/crates/sycamore-reactive)
signals, [taffy](https://crates.io/crates/taffy) flex and grid layout, no JavaScript runtime.

**Status: experimental; it covers the surface of the TypeScript frontend it replaced (removed in DEC-017).** It runs the
examples below and passes its test suite, but the API is not yet reviewed for stability and the
crate is not published (`publish = false`; it needs `vexart-core` published first and a licence
decision for crates.io, see `docs/decisions/DEC-016-pure-rust-frontend.md`). Porting an application written against the removed TypeScript API: [docs/MIGRATING-FROM-TYPESCRIPT.md](../../docs/MIGRATING-FROM-TYPESCRIPT.md) (examples in `examples/migration/`, compiled by `tests/migration.rs`). See [PARITY.md](PARITY.md) for the historical
surface checklist against the removed TypeScript packages.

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

## Starting a project: the `vexart` tool

`native/vexart-cli` builds the `vexart` binary (`cargo run --release -p vexart-cli -- <command>`, or
`cargo install --path native/vexart-cli`):

- `vexart new <name>` (alias `create`) writes a project from the copy of `examples/template_app` embedded in the binary
  (`Cargo.toml`, `src/main.rs` with a headless test, a README with the dev commands, `.gitignore`), so `cargo test`
  passes in a new project. Its `Cargo.toml` depends on
  `vexart-rs` by path (the checkout `vexart` was built from), or `--path <checkout>`, `--git <url> [--branch b]`,
  `--version <req>`. The dependency line carries a comment with the crates.io form to switch to once published.
- `vexart dev [cargo options] [-- app args]` runs the project and, whenever a `.rs` or `.toml` file of the workspace
  changes (polled, debounced), stops the app, rebuilds on a normal terminal (compiler errors stay on screen, `dev` keeps
  waiting) and starts it again. The terminal is restored between runs; one Ctrl+C quits the app and `dev`; no process
  of the app's group outlives it.
- `vexart dev --keep-state` restarts as above but keeps the signals the app opted in with `persist("key", signal)`
  (feature `hot-restart`): see `docs/RUST-FRONTEND.md` ("Hot reload") for why this is a restart and not live patching.
- `vexart dev --devtools` also builds the app with `vexart-rs/devtools` and runs it with a devtools socket (below).
- `vexart inspect <tree|find|state|screenshot|key|type|click|scroll|resize|idle|stats|quit>` inspects and drives a
  running app from a shell; `vexart mcp` serves the same operations as an MCP server on stdio.
- `vexart doctor` prints what the terminal and machine support (Kitty graphics, the partial-emission probe verdict,
  SGR-pixel mouse, shared memory, GPU adapter): paste it into bug reports.

There is no `vexart build`: use `cargo build --release`.

Exit codes, the same for every subcommand: `0` success; `1` the work could not be done (an inspect request that
failed, `doctor` found something missing); `2` the command line is wrong (unknown
command or option, missing argument). `vexart dev` ends with the app's own exit code when it quits.

## Devtools (feature `devtools`, off by default)

For a developer or an AI agent to see and drive a running app. With the feature on and `VEXART_DEVTOOLS=1` (or a
socket path) in the environment, `runtime::run` (and `runtime::run_headless`, which needs no terminal) listens on a Unix
domain socket: mode 0600, created in a directory only the user can enter (`$XDG_RUNTIME_DIR` or `/tmp`, then
`vexart-<uid>/<pid>.sock`), never TCP. The protocol is one JSON object per line (`{"id":1,"op":"tree"}` ->
`{"id":1,"ok":true,"result":{...}}`); the operations are listed in the docs of `vexart_rs::devtools`: element tree
(ids, kind, absolute pixel rectangles, text, focus/hover, key style), find by text, state opted in with
`devtools::expose("name", || ...)`, PNG screenshot to a path the client chooses, key/type/mouse/wheel/resize injected
through the same path real input takes, `frame`/`idle` waits, and stats (frame phases, damage, emitted bytes, memory).
Without the feature none of it is compiled (a test checks the binary has no trace of it) and the run loop is the plain one.

```sh
vexart dev --devtools          # prints the socket path; then, from another shell:
vexart inspect tree
vexart inspect click --text "Click me"
vexart inspect state count
vexart inspect screenshot /tmp/now.png
```

The MCP server (`vexart mcp`, 12 tools) is a ~250-line adapter over the same socket requests: MCP is JSON-RPC over
stdio and four methods, so it needs no dependency beyond the JSON module the protocol already has.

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
`interactive`, `gallery`, `showcase` (six Void tabs), `app` (router app), `memprobe`, `bench`
(shm/direct x whole/partial against a stand-in Kitty terminal: producer p50/p95, bytes per frame,
allocations, footprint; `--features count-alloc` for allocation counts).
`showcase` and `app` take `--script DIR` to render PNGs headlessly.

## Features

| Feature | Contents | Default |
|---|---|---|
| `headless` | components without styling | via `framework` |
| `markdown` | markdown parser for the markdown component | via `styled` |
| `styled` | Void theme and styled components | yes |
| `framework` | router, mount, class mapper | yes |
| `image-formats` | WebP (animated too), BMP and ICO decoding (PNG, JPEG and animated GIF are always on) | yes |
| `image-webp`, `image-bmp`, `image-ico` | one format each | via `image-formats` |
| `image-tiff` | TIFF decoding | off |
| `gpu-tests` | tests that need a GPU | off |
| `count-alloc` | counting allocator and per-frame allocation counters | off |
| `hot-restart` | `persist(key, signal)`: state kept across `vexart dev --keep-state` restarts | off |
| `devtools` | inspect/drive socket for `vexart inspect` and `vexart mcp` | off |

## Terminal requirements

A terminal with the Kitty graphics protocol (Kitty, Ghostty, WezTerm, Herdr) and a GPU adapter
for WGPU. Local terminals use shared-memory transport, SSH uses direct. Inside tmux the frame goes
direct (the tmux placeholder transport is not wired here, and tmux is out of scope, DEC-017). Non-TTY stdout is refused unless
`AppOptions::allow_non_tty`.

## Frame pacing

`runtime::run` (and `run_headless`) start at most 60 frames per second by default: an app that stays dirty (an
animation, a timer that writes a signal every tick, a flood of input) no longer renders back to back, far faster than the
display refreshes. Choose another rate with `AppConfig::frame_pacing` / `AppOptions::frame_pacing(FramePacing::fps(n))`
(`n` is a `NonZeroU32`), or `FramePacing::Uncapped` for benchmarks. A frame starts no earlier than the previous start plus
one interval, on a fixed grid: a frame that starts a little late does not move the grid (so a loaded machine still holds the
rate), the first frame after idle starts at once, and a frame that starts a whole interval late or more restarts the grid
from there, so there is no burst to catch up. While a dirty frame waits, the wait joins the `poll(2)` timeout, so input,
resizes and task results keep being drained and coalesced. `App::frame()` itself is never paced.

Animations (`anim` transitions and springs) have no clock of their own. They use frame requests (`frames::request_frame`,
like `requestAnimationFrame`): while a value moves it asks for the next frame, the run loop starts that frame on the pacing
grid, runs the callbacks with the frame's instant and paints what they changed. Progress is time-based, so a cap changes
smoothness, not speed, and a 120 fps cap animates at 120 fps. With nothing requested nothing is scheduled and the loop
blocks in `poll(2)`. `FramePacing::Uncapped` does not hold a dirty frame back but still spaces requested frames 16.667 ms
apart (the old animation tick), so a running animation never spins the loop. Code that calls `App::frame()` itself gets the
pending requests run at the start of each call; `App::run_frame_callbacks(now)` steps them by hand. Animated images are not
frame requests: their frames change at sparse deadlines (20 ms at the very least), so the loop sleeps until the next one
instead of waking every frame. `cargo run --release -p vexart-rs --example pacebench -- --pacing uncapped|N [--anim
transition|spring]` measures it through the real loop.

A timer with a zero period (`set_interval(Duration::ZERO, ..)`) is due at every pass of `timers::run_due`; a pass runs each
timer at most once, so it runs once per turn of the loop and cannot hang it.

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

### Running the benchmark: which path a figure measures

`dashboard` (and `pacebench`) take `--emit partial|full`. The default, `partial`, is the path a real terminal
takes: the engine is armed and a frame whose damage is within the policy goes out as `a=f` patches. `full` presents every frame whole (full
readback, hash and copy), which is what a terminal that never answers the capability probe gets. Before this flag a headless run left the mode unarmed (nobody
answered the probe) and every figure was a `full` figure unless `VEXART_PARTIAL_EMIT=force` was set; figures older than this paragraph are `full`
figures unless they say otherwise. The environment variable does not apply to these examples, the flag decides.
Arming is honest where something can answer: `--output ring-sim` emulates the terminal, which replies `OK` to the probe's `a=f` command and the benchmark feeds
the reply to the engine as the run loop feeds stdin (`"arming":"probe"`); `--output discard` has nothing to answer and arms through the
`force` override (`"arming":"forced"`); `--output stdout` is the real terminal's to answer. The JSON carries `emit`, `arming`, `partialStatus` at the end of
the run and `emitted`: frames, pixel bytes and escape bytes of the `patch` and `full` frames, and the per-frame p50/p95 of both. Compare figures only with
the same `emit`; scenes that change more than the policy's limit (the dashboard) are whole frames on both paths.

### Partial emission (default on)

Partial emission is ON by default (owner decision, 2026-12-09) wherever the configuration comes from the
environment: `AppConfig::from_env()` (what the examples use) and the framework's `build_app` (`AppOptions::partial_emission`
`None`). It stays behind the terminal capability probe, never runs inside tmux and is turned off with
`VEXART_PARTIAL_EMIT=0` (or `false`, `off`); `force` skips the probe. `AppConfig::default()` is deliberately pure and leaves it
off (headless tests and `Writer`/`Discard` embedders have no terminal to answer a probe and must not be sent probe bytes); set
`AppConfig::partial_emit` to `Some(PartialEmit::default())` to opt in by hand. Validated by the owner on Ghostty 1.4.0 (probe,
visual check, the showcase); not tested on Kitty or WezTerm, which the probe and the rejection fallback protect.

The frontend sends only what changed. A frame is painted whole, the paint walk records the *footprint* of every draw (pixel bounds with
shadow, glow, ring and text overhang, plus a hash of the exact instance bytes, scissor, text and
style), the target is cut into 32 px tiles that each keep an order-dependent hash of the footprints over
them, and the tiles whose hash changed are the damage. The damage is asked of the engine before anything is drawn
(`Context::plan_recompose`: the engine's own rule, patches that cost no more than a whole frame under the measured cost model, mode armed, target retained).
If the frame can be a patch it is painted on a scene target, only the damaged rectangles of the final target are recomposed from it
(`Context::recompose`) and the engine reads back and sends those rectangles as Kitty `a=f` patches. If it cannot (damage unknown, patches dearer than
a whole frame, probe not answered yet, first frame, after a resize), it is painted straight onto the presented target exactly as with the mode off and
declared with `Context::mark_composed`: it costs what a whole frame costs, and a scene that never produces a patchable frame never allocates
the second target. A frame whose footprints did not change draws and sends nothing. Moves,
removals, restyles, stacking order, portals, scroll, transforms, filters and backdrop filters are all
covered because the old and new footprints are both in the tiles; a backdrop filter folds a digest of
the tiles under it into its own hash, and a surface (transform, rounded clip, group opacity) is one
footprint, its composited quad. Inside tmux partial emission is never armed, `force` included (`AppConfig::full_frames_only`, set by `AppConfig::from_env` and by
`build_app` from the same tmux test the TypeScript compositor uses for `fullFramesOnly`): frames always go out
whole there.

`tests/partial_emit.rs` runs the dashboard scenes, `interactive`, `showcase` and an effects stress scene
(shadow, glow, rotation, filter, group opacity, rounded scroll clip, canvas, z-order flips, hidden nodes,
backdrop blur) once with whole frames and once partially and requires the presented target to be
byte-identical after every step (with the probe disabled; a mutation that shrinks a footprint makes
it fail), plus a scene that alternates whole-screen and small changes, so every transition between the painted-directly and the patched path is
checked (the frame after a whole one is a patch, not a whole recomposition). It also checks that an unchanged frame writes nothing and a change writes `a=f` patches.
The patch-or-whole boundary is tested in the engine as a pure function (`composite/damage.rs`: a tie patches, one pixel more is whole; merging two rectangles at exactly the gap that costs a rectangle) and on live contexts (`context/partial_tests.rs`).

Measured on 2026-12-09 (after the default-on work), Apple Silicon Mac (Metal), release build, 1920x1080, 300 frames after 40 warm-up,
5 interleaved runs, medians, end to end behind the stand-in consumer (a TypeScript stand-in on a pty, removed with the TypeScript frontend, DEC-017; the `bench` example has its own: a stand-in, not a terminal; it
reads and unlinks shm segments, inflates direct images, answers the DSR query after each frame and, for the default mode, answers the
capability probe like a terminal that supports frame edits). The machine was shared: load average 6 to 25 from another session's
ffmpeg jobs, so the harness waited for a quiet moment before every cell and redid the cells an ffmpeg run overlapped (8 redos). p50 / p95 ms
from the start of the frame until the consumer processed it; "opted out" is `VEXART_PARTIAL_EMIT=0`; "before" is the previous commit's
partial mode (`force`, scene target always painted and recomposed):

| Scene, transport | opted out (whole frames) | default | before (old partial) |
|---|---|---|---|
| dashboard (about 45 % of the pixels change), shm | 2.85 / 3.28 | 2.88 / 3.49 | 3.23 / 3.67 |
| dashboard, direct | 7.60 / 9.17 | 7.77 / 9.14 | 7.71 / 8.87 |
| text-heavy (one of 40 lines changes), shm | 2.61 / 3.32 | 1.01 / 1.17 | 1.00 / 1.22 |
| text-heavy, direct | 7.56 / 9.38 | 1.61 / 2.08 | 1.62 / 2.04 |
| heavy-bg (a few cells change), shm | 3.54 / 4.56 | 1.89 / 2.08 | 1.89 / 2.03 |
| heavy-bg, direct | 10.02 / 11.28 | 2.15 / 2.55 | 2.17 / 2.53 |

Footprint / RSS at the end of the run, MB, opted out -> default (before): dashboard shm 42 / 32 -> 42 / 32 (53 / 33), direct 47 / 35 -> 47 / 34
(58 / 38); text-heavy shm 43 / 33 -> 63 / 36, direct 47 / 38 -> 70 / 44; heavy-bg shm 52 / 35 -> 70 / 39, direct 59 / 42 -> 75 / 44.
Reading it (this table is from before the cost model; the dashboard's damage is 55 % of the frame by footprints, past the 43 % break-even of `docs/NATIVE-ENGINE.md` 6.5, so it goes whole): the dashboard (whole frames in practice) now costs what whole frames
cost, in time (the old partial mode paid 0.3 to 0.4 ms on shm) and in memory (it paid 11 MB of footprint for a scene target it never used; the
GPU resources show one target, not two); the scenes where little changes keep their win (1.9 to 4.7 times faster end to end, 95 to 98 % fewer bytes on direct). The
price of the win is memory: 16 to 23 MB more footprint on those scenes (the scene target plus the engine's patch base) and 2 to 6 MB of RSS. The dashboard
rows at the same speed are within the run-to-run spread of about 0.3 ms on this shared machine (the direct default median is 0.17 ms above the opted-out one, with
overlapping per-run ranges); the footprint hashing the mode keeps on while armed costs about 0.03 ms of producer time on the dashboard.

The TypeScript frontend, same conditions (the removed `scripts/frame-breakdown.tsx --consumer=builtin`, 5 interleaved runs, e2e p50 / p95 ms,
opted out with `VEXART_PARTIAL_EMIT=0` against the default; for TypeScript the "before" is the earlier opt-in measurement, 4.10 -> 4.21 shm and 8.54 -> 8.69 direct on the dashboard):

| Scene, transport | opted out (whole frames) | default |
|---|---|---|
| dashboard-1080p-animated, shm | 4.28 / 6.06 | 4.29 / 5.65 |
| dashboard-1080p-animated, direct | 8.64 / 10.10 | 8.88 / 10.49 |
| text-heavy-40, shm | 3.58 / 4.61 | 1.55 / 2.54 |
| text-heavy-40, direct | 8.40 / 9.24 | 1.61 / 2.50 |
| dirty-region, shm | 3.17 / 4.54 | 1.11 / 2.24 |
| dirty-region, direct | 4.20 / 5.12 | 1.27 / 1.81 |

The one TypeScript row that is slower is the dashboard on direct: +0.2 ms (about 3 %, consistent across the five runs; the producer time shows it in
`paintMs`, the effect-expanded damage rectangles and the JavaScript damage bookkeeping, not in the native emit). It is not removed: the compositor
has no scene target to skip (the final target is composed from the layer targets in both modes), and the rectangles are what a correct patch needs.
shm shows no difference (4.29 against 4.28).

Producer-only (`--output discard`) numbers and per-frame allocation counts from the earlier opt-in measurement (2026-12-09, `count-alloc` binary) are
kept for the cost of the machinery itself; they were taken with `VEXART_PARTIAL_EMIT=force` before the scene target became lazy, so the
dashboard's extra footprint and allocations in the table below no longer apply to whole frames:

| Scene, transport | whole p50 / p95 ms | partial p50 / p95 ms | allocs / frame | footprint MB | payload B / frame |
|---|---|---|---|---|---|
| dashboard (about 45 % of the pixels change), direct | 1.75 / 1.80 | 2.11 / 2.15 | 247 -> 297 | 47 -> 59 | 204,821 (whole in both: its patches cost more than a whole frame) |
| text-heavy (one of 40 lines changes), direct | 1.41 / 1.52 | 1.04 / 1.15 | 137 -> 226 | 48 -> 70 | 250,542 -> 11,418 |
| heavy-bg (a few cells change), direct | 2.51 / 2.56 | 1.92 / 1.99 | 604 -> 678 | 59 -> 75 | 332,588 -> 6,270 |

The mode is NOT validated on Kitty or WezTerm and no real terminal was measured by these runs (`docs/NATIVE-ENGINE.md` has the commands to
do so). One machine, one scene family, a shared machine.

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

## Known gaps against the removed TypeScript frontend

Plugin slots, file-system routes and JSX/Solid-specific exports are dropped on purpose. Not done:
AVIF images (native dav1d decoder), the tmux placeholder transport, live hot patching (restart with state kept exists, see `--keep-state`), a CSS-like
declarative `transition` prop. Binary
size of the image features and the reasons are in [PARITY.md](PARITY.md). Overview:
[docs/RUST-FRONTEND.md](../../docs/RUST-FRONTEND.md).

### Image format cost

Release build of a small app (fat LTO, stripped, no default features): 3.47 MB with only PNG, JPEG
and GIF; `image-bmp` +33 KB, `image-ico` +33 KB, `image-webp` +165 KB, `image-tiff` +281 KB; all four
+480 KB (3.95 MB).
