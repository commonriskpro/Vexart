# Rust frontend (`vexart-rs`)

`native/vexart-rs` is the frontend of the Vexart engine and, since DEC-017 (2026-12-09), the only one (status
EXPERIMENTAL, see DEC-016). The engine (`native/vexart-core`: WGPU paint pipelines, compositing, Kitty encoding,
SHM/direct transport) sits below it. For reference, what it replaced:

| | Removed TypeScript frontend | Rust frontend |
|---|---|---|
| Reactivity | SolidJS | sycamore-reactive |
| Layout | Flexily | taffy (flex and grid) |
| Components | `@vexart/headless`, `@vexart/styled` | `vexart_rs::headless`, `vexart_rs::styled` |
| App framework | `@vexart/app` | `vexart_rs::framework` |
| Runtime | Bun, `bun:ffi` | native binary, direct calls |

Status, usage and the measured
numbers are in [native/vexart-rs/README.md](../native/vexart-rs/README.md); the historical export-by-export
checklist against the removed TypeScript API is in [native/vexart-rs/PARITY.md](../native/vexart-rs/PARITY.md).
Migrating an app from the TypeScript API: [MIGRATING-FROM-TYPESCRIPT.md](MIGRATING-FROM-TYPESCRIPT.md).

Direction (owner decisions of 2026-12-09, recorded in
[DEC-016](decisions/DEC-016-pure-rust-frontend.md) and
[DEC-017](decisions/DEC-017-typescript-frontend-removed.md)): the Rust frontend is the only one; the
TypeScript frontend and the npm package were abandoned. Partial (dirty-region) emission is on by default,
probe-gated and never in tmux; `VEXART_PARTIAL_EMIT=0` turns it off. The frontend sends only the
changed rectangles while at most half of the screen changed and paints whole frames at the cost of the
whole-frame mode otherwise.

Tooling: `cargo run --release -p vexart-rs --features count-alloc --example bench` measures the
presentation path (shm and direct, whole and partial) against a stand-in Kitty terminal, with no TTY.
`tests/scene_parity.rs` owns its references: Rust snapshots in `native/vexart-rs/tests/snapshots`
(`VEXART_BLESS=1` regenerates, a failing scene writes a diff image under `target/tmp`). The Rust crates
depend on nothing outside `native/` and the root `LICENSE`.

## Hot reload: why `vexart dev --keep-state` restarts, and what live patching would need

`vexart dev` rebuilds and restarts the app when its sources change. Two ways to keep the developer's
session across that were evaluated on 2026-12-09.

### Live code patching with `subsecond` (not shipped)

`subsecond` is the runtime hot-patching engine of the Dioxus project (v0.7.10; MIT OR Apache-2.0; edition 2024, so
Rust 1.85+, we pin 1.100.1; the docs list macOS x86_64/arm64, Linux x86_64/aarch64, Windows, Android, iOS simulator and
wasm). The app wraps its entry points in `subsecond::call` and registers a handler; a patch is applied with
`subsecond::apply_patch(JumpTable)`, after which calls are detoured to the new code and the stack unwinds to the nearest
`call`. What it does **not** contain is the part that makes a patch: the "ThinLink" linker wrapper that captures the
tip crate's compile and link commands, rebuilds only what changed, diffs object files, emits a patch dylib with its
jump table and tells the app where `main` is (ASLR). The crate documentation says a third-party tool must implement
the compiler side and names the Dioxus CLI (`dx serve --hotpatch`) as the one that does; ThinLink "is integrated into the
Dioxus CLI and is not currently available as a standalone tool", the repository ships no CLI for it, and nothing named
`thinlink` exists on crates.io. `dx` is not installed here and its patch protocol is internal to it.

The constraints on the app are real too: only the crate with `main` (the app, not `vexart-rs`) is patched, so an edit
to a framework crate or a path dependency is ignored; thread-locals of the patched crate reset to their initial values
on every patch (`vexart-rs` keeps its per-thread state in thread-locals of its own crate, which survive, but an app's
own thread-locals would not); a change to the layout of a struct or to a static initialiser is unsupported; it is on only
with `debug_assertions`. The design for our retained tree would have been a root re-mount from the patched builder
functions with signal state kept in a store keyed by call site. Building it means owning the patch compiler (the linker
wrapper, symbol diffing and the dylib loading), which is a project of its own and an external toolchain we cannot
steer. So no half-working integration was shipped; `--hot` does not exist. To revisit: either adopt `dx` as the
patch compiler (and accept its release cadence) or write the ThinLink equivalent for macOS arm64 and Linux.

### State-preserving restart (shipped, feature `hot-restart`)

`vexart dev --keep-state` builds the app with `vexart-rs/hot-restart` and runs it with `VEXART_STATE_FILE`. The app opts
values in with `vexart_rs::persist::persist("key", signal)` right after creating the signal. On a source change `dev`
sends the app SIGUSR1; the run loop writes every persisted value to the file (atomically) and `dev` then stops the app,
rebuilds and starts the new run, whose `persist` calls find their keys and set the signals before the first frame. A
value that no longer parses as the signal's type (the edit changed it) keeps its initial value. Everything else is
rebuilt from the code, so any kind of edit works; what is lost is state that was not opted in. Without the environment
variable `persist` does nothing.

Measured edit-to-screen latency for a one-line change to a view function, `vexart dev --keep-state` on the dev profile
(opt-level 1), a small fixture app on `vexart-rs` on an Apple-silicon Mac: 0.85 s from the save to the new
view on screen with the counter intact (`cargo test --release -p vexart-cli --test keep_state -- --nocapture` prints
it). It is one incremental `cargo build` of the app crate plus a
process start; the wait for the compiler dominates, so the cost grows with the size of the app crate, not of `vexart-rs`.
