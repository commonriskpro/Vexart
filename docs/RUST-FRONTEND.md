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
