# Vexart — GPU-Accelerated Terminal UI Engine (Rust)

## Project references

Consult the relevant reference alongside current code and focused checks. If prose and
implementation differ, inspect the discrepancy and reconcile the smallest in-scope change; a
documentation mismatch is not an automatic stop.

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — the two crates and their boundary.
- [docs/NATIVE-ENGINE.md](docs/NATIVE-ENGINE.md) — engine details: pipelines, compositing, Kitty transport, partial emission.
- [docs/RUST-FRONTEND.md](docs/RUST-FRONTEND.md) — overview of the frontend.
- [native/vexart-rs/README.md](native/vexart-rs/README.md) — frontend usage, features, measurements.
- [native/vexart-rs/PARITY.md](native/vexart-rs/PARITY.md) — historical checklist against the removed TypeScript API.
- [docs/decisions/](docs/decisions/) — decision records. DEC-017 removed the TypeScript frontend, the npm package and the C ABI.

## What is Vexart

A pixel-native, GPU-accelerated terminal UI engine, pure Rust. Applications are written against
`vexart-rs` (retained tree, signals, taffy layout, components, router); `vexart-core` paints and
composites with WGPU and presents through the Kitty graphics protocol (shared memory or direct).
Anti-aliased rounded corners, shadows, gradients, glow, backdrop blur, images, canvas and MSDF text.

Status: experimental, not published (`publish = false`), validated by hand on Ghostty 1.4.0 on
macOS only. tmux is out of scope.

History: until DEC-017 (2026-12-09) there was also a TypeScript/SolidJS frontend, an npm package
and a C ABI crate (`libvexart`). They are gone; the last commit containing them is `0b1c4cc`.

## Architecture

```
Rust app -> vexart-rs (tree, signals, taffy layout, events) -> vexart-core (in process, no FFI)
  -> WGPU paint / composite / Kitty encoding / SHM or direct transport -> Terminal
```

- `native/vexart-core` — the engine, a library. Public API only through `Context`, `Error`, handle
  types, `CommandBuffer` and `wire`; everything else `pub(crate)`.
- `native/vexart-rs` — the frontend, depends on `vexart-core`'s public API only.
- Both crates depend on nothing outside `native/` except the root `LICENSE`.

## Commands

- `cargo build --release --workspace` — build everything.
- `cargo test --profile fast --workspace` — all tests. The `fast` profile is `release` without fat LTO and with 16 codegen units (same opt-level and panic strategy), so the ~45 test binaries link in seconds instead of minutes; use `--release` only for shipping binaries, examples and benchmarks.
- `cargo test --profile fast -p vexart-rs --features gpu-tests` — tests that need a GPU adapter (includes `scene_parity`).
- `VEXART_BLESS=1 cargo test --profile fast -p vexart-rs --features gpu-tests --test scene_parity` — regenerate the snapshots (review the images in the diff).
- `cargo clippy --release --workspace --all-features` — lints.
- `cargo doc -p vexart-rs --all-features --no-deps` — rustdoc.
- `cargo run --release -p vexart-cli -- <new NAME|dev|doctor>` — the `vexart` tool: scaffold an app, rebuild-and-restart on save, report terminal/GPU capabilities (`native/vexart-cli`; scope `(cli)`).
- `cargo run --release -p vexart-rs --example <counter|hello|dashboard|interactive|gallery|showcase|app|memprobe|bench|scale|classbench>` — examples (most need a Kitty-graphics terminal and a GPU adapter). Use `--release`; debug builds are slow.

Disk is tight: build into the existing `target/`, use `--release`, no extra target directories.

## Style Guide

### Rust

- Public API of `vexart-core` stays small: `Context`, `Error`, handle types, `wire`; everything else `pub(crate)`.
- Public items of both crates have rustdoc; `cargo doc` must stay warning-free.
- Avoid `unsafe`; where needed, explicit `unsafe` blocks with a `// SAFETY:` reason (`unsafe_op_in_unsafe_fn` is the intent of the workspace lint).
- Prefer early returns over `else`, `const` bindings over `let mut` where it reads naturally, iterator adapters over index loops when readable.
- Return `Result` with typed errors; avoid `unwrap`/`expect` outside tests and genuinely impossible states.
- Tests exercise real implementations; avoid mocks. GPU-dependent tests are gated behind `gpu-tests`.
- Keep acquire/release symmetric (GPU resources, SHM segments, threads): whatever a type creates, its `Drop` or `reset` releases.

## Architectural Discipline: No Hotfixes, No Ad-Hoc Patches

- **Root-Cause Architecture Only**: Symptom mitigations, band-aids (e.g. hardcoded caps, magic-number delays, null checks masking invariant violations, swallowing errors) are strictly prohibited. Every fix must address the root-cause architecture, preserve symmetrical lifecycle ownership (acquire/release balance), and establish robust invariants so future changes do not re-break it.
- **Stop and Ask on Design Decisions**: If a fix requires an architectural trade-off, ownership redesign, or public API/contract change, STOP immediately, present the trade-offs clearly, and ask the user what to decide before writing code. Never guess or apply makeshift workarounds.

## Commits and releases

- **Conventional Commits** for all commits and PR titles: `<type>(<scope>): <description>`.
  - Types: `feat`, `fix`, `perf`, `refactor`, `chore`, `docs`, `style`, `test`, `build`, `ci`, `revert`.
  - Scopes: `(rs)` for `native/vexart-rs`, `(engine)` for `native/vexart-core`, `(cli)` for `native/vexart-cli`; `(repo)` for repository-wide changes; `docs` and `ci` as types for documentation and workflows.
  - Breaking changes: `!` before the colon (e.g. `feat(engine)!: ...`) and a `BREAKING CHANGE:` footer.
- Releases are not automated: there is no Release Please, no npm package and no tagging workflow. Both crates are `publish = false`. Do not add release automation without an owner decision.
- Do not push, open PRs, merge or tag unless the user asks.
