# DEC-016 — A pure-Rust frontend as a second, experimental architecture path

**Date**: 2026-12-09
**Status**: PROPOSED, awaiting owner confirmation. The owner asked for this decision to be written but has not reviewed this text. Everything below that is a position (not a recorded fact) is a proposal until the owner confirms it.
**Maturity of the thing decided**: EXPERIMENTAL (see "Exit criteria").
**Relates to**: DEC-014 (not reversed), DEC-012 (already partially superseded by DEC-014), DEC-015 (unchanged).

> Where decisions live: `docs/PRD.md` was removed in commit `7689ee5` ("remove obsolete PRD") and `docs/ARCHITECTURE.md` still says "PRD decision" in places. DEC-001 to DEC-015 survive in git history (`git show 7689ee5^:docs/PRD.md`, section "Decision log"). This file continues that numbering and format (Context / Evidence / Decision / Consequences) as a standalone document under `docs/decisions/`. Where to keep decisions from now on is itself open for the owner.

## Context

DEC-014 (April 2026) reverted the Rust-retained scene graph. The design it rejected was a hybrid: a TypeScript reconciler (SolidJS) feeding a Rust-owned scene and layout through snapshot and writeback calls across the FFI. On `cosmic-shell-1080p` (1920x1080, SHM, 60 frames + 15 warmup) it measured 75.42 ms p95 against 15.84 ms p95 for the TypeScript path, 4.8x slower, with `paintNativeSnapshotMs` 39.21 ms and `layoutWritebackMs` 20.09 ms as the main costs.

Since then the native side was restructured:

- `native/vexart-core`: the engine as a safe Rust library (owned `Context`, typed zero-copy `CommandBuffer`, typed parameters; the wire format is only a codec at the edge).
- `native/libvexart`: only the C ABI shim the TypeScript engine loads over `bun:ffi`.
- `native/vexart-rs`: a pure-Rust frontend (arena node tree, taffy layout, `sycamore-reactive` signals, builder API) that calls `vexart-core` in-process. It has grid layout, effects, images, input and focus, portals, animations, headless and styled components, and a router/app layer (integrated from the `feat/rs-parity` branch). Usage and status: [native/vexart-rs/README.md](../../native/vexart-rs/README.md); export-by-export comparison with the TypeScript packages: [native/vexart-rs/PARITY.md](../../native/vexart-rs/PARITY.md); overview: [docs/RUST-FRONTEND.md](../RUST-FRONTEND.md).

## Why DEC-014's cost does not apply

DEC-014 rejected a design whose scene and layout state lived on one side of a language boundary while the reconciler lived on the other, so every frame paid for snapshotting the TypeScript tree into Rust and writing layout back. The pure-Rust frontend has no such boundary: reactivity, tree, layout and paint-command building are all Rust in one process, and the frontend calls `vexart-core` as ordinary Rust (no FFI, no snapshot, no writeback). The rejected cost is absent by construction, not tuned away. The conclusion of DEC-014 is unchanged: scene, layout and events must live in the same language as the reconciler.

## Evidence (measured, with its limits)

End to end behind the stand-in consumer, `dashboard` scene animated at 1920x1080, 3 interleaved runs, medians, machine load average 1.7 to 4, first measured 2026-12-08 and refreshed 2026-12-09 (e2e rows; the RSS and startup rows are from 2026-12-08):

| Metric | TypeScript frontend | Rust frontend |
|---|---|---|
| e2e p50, shm | 4.10 ms (was 4.87) | 2.70 ms (was 3.27) |
| e2e p50, direct | 8.54 ms (was 9.54) | 7.24 ms (was 8.21) |
| Steady RSS, shm | 176 MB | 31 MB |
| Steady RSS, direct | 192 MB | 37 MB |
| Startup (1 frame, producer only) | ~187 ms | ~94 ms |

Partial emission (opt-in, `VEXART_PARTIAL_EMIT`; Rust frontend integrated 2026-12-09, same conditions, e2e p50 ms, whole -> partial; details in `native/vexart-rs/README.md`):

| Scene | TypeScript shm | Rust shm | TypeScript direct | Rust direct |
|---|---|---|---|---|
| dashboard (about 45 % of pixels change) | 4.10 -> 4.21 | 2.70 -> 3.07 | 8.54 -> 8.69 | 7.24 -> 7.59 |
| text-heavy (one line of 40 changes) | 3.53 -> 1.56 | 2.47 -> 1.00 | 8.30 -> 1.85 | 7.25 -> 1.53 |

Partial emission helps when little changes and costs 0.1 to 0.4 ms (and 11 to 22 MB of footprint, 1 to 6 MB of RSS, on the Rust side) when most of the frame changes. It is not validated on a real terminal.

Later findings (2026-12-09): the TypeScript peak RSS includes a 45 to 50 MB transient from JavaScriptCore's DFG compiling Flexily's `layoutNode`, which the Rust frontend does not have (Rust peak RSS 44 to 46 MB). The Rust frontend idles at 30 to 32 MB and 0% CPU. Of a 1.65 ms producer frame, about 0.12 ms is frontend work and about 1.53 ms is readback plus Kitty encoding, shared by both frontends.

Limits of this evidence:

- The consumer is a stand-in, not a real terminal. No real-terminal latency or throughput was measured.
- One machine, one scene family (an animated dashboard), a small number of runs under non-idle machine load.
- It does not show the Rust frontend is better for application authors; only that, for this scene, per-frame frontend cost and memory are lower. The shared readback and encoding dominate the frame in both.
- Rendering is near-identical but not byte-identical to TypeScript (different layout engine, different text rounding).

## Decision (proposed)

1. The TypeScript product is unchanged. For the JavaScript frontend, TypeScript still owns the scene graph, reactivity, layout (Flexily), render graph and event dispatch. The Rust-retained hybrid (TypeScript reconciler over Rust-owned scene/layout with snapshot/writeback) stays rejected; DEC-014 stands in full and `docs/ARCHITECTURE.md` and `AGENTS.md` keep saying so.
2. A second frontend, `native/vexart-rs`, written in pure Rust over `vexart-core`, is a supported architecture path alongside the TypeScript one, with status EXPERIMENTAL (below).
3. Both frontends share one engine, `vexart-core`. No second renderer, no per-frontend fork of paint, compositing, Kitty encoding or transport.

## Invariants (what must stay true)

- The TypeScript path's output is byte-identical by default: nothing in this decision, nor in work on the Rust frontend, may change TypeScript output.
- The C ABI of `libvexart` stays stable for the TypeScript engine; the Rust frontend depends on `vexart-core`'s Rust API, not on the C ABI.
- There is a single `vexart-core` engine.
- The wire format has a single source of truth (`wire::KINDS`, with `wire-layout.json` and `golden-vectors.json` checked by Rust and TypeScript tests).
- The "two runtime artifacts" rule in `docs/ARCHITECTURE.md` section 2.3 applies to the npm-distributed TypeScript product. A Rust-frontend application is a native binary built from the workspace and is not part of that distribution; the owner should confirm this reading (see below).

## Non-goals

- No shared scene graph between the two frontends. Each owns its own tree, reactivity and layout.
- No pixel-identity guarantee between the frontends. Differences from layout engine and text rounding are expected; the TypeScript packages remain the behavioural reference.
- Not a migration plan: nothing here deprecates the TypeScript frontend or commits to a Rust frontend release.
- Not a performance claim for real applications or real terminals.

## Status and exit criteria

The Rust frontend is EXPERIMENTAL. Its API is not stable, it is not published, and `vexart-rs` has `publish = false`. Validation so far: its test suite and the benchmarks above; the owner manually validated the interactive example in Ghostty. Nothing else has been validated on a real terminal. The opt-in partial-emission mode (`VEXART_PARTIAL_EMIT=1`, Kitty `a=f` patches) works in both frontends (the Rust one tracks damage itself and is checked byte for byte against a full repaint by `native/vexart-rs/tests/partial_emit.rs`) and is NOT validated on a real terminal.

It leaves EXPERIMENTAL only when all of these hold (proposed). Current state of each, as of the integration of `feat/rs-parity` (2026-12-09):

1. Real-terminal validation matrix passed and recorded for Kitty, Ghostty, WezTerm and tmux, per transport the frontend claims. *Status: not done* (only the interactive example in Ghostty, manually).
2. A conformance suite of scenes rendered by both frontends, with documented, bounded differences. *Status: exists* as `native/vexart-rs/tests/scene_parity.rs` (Rust equivalents of the TypeScript visual-test scenes compared with the checked-in goldens in `scripts/visual-test/references`; GPU-gated, run with `--features gpu-tests`). Each scene is a ratchet on its own recorded score (the share of pixels more than 4 off the golden in some channel) with a 0.5 point margin, so a lost effect fails the scene that uses it; the scenes known to differ for a reason that is not a lost effect (`app-framework`, `components-radio-slider`, `effects-backdrop-blur`, and `grid-dashboard`, which has no golden) are listed separately in the test with their reason. The bound is the recorded score, not a pixel-identity claim. Whether the bounds are acceptable is the owner's call.
3. CI runs the Rust tests. *Status: not done.* At the time of writing the only workflow using cargo (`.github/workflows/build-native.yml`) builds release artifacts and does not run `cargo test`.
4. An API stability review of the public Rust surface. *Status: not done.* Rustdoc for the public surface is complete, which is a precondition, not the review.
5. User documentation for the Rust frontend. *Status: written* (`native/vexart-rs/README.md`, `docs/RUST-FRONTEND.md`, complete rustdoc); the TypeScript surface comparison in `native/vexart-rs/PARITY.md` lists 160 done, 5 partial, 2 missing and 20 n/a exports. Not yet reviewed by the owner.

## Points awaiting owner confirmation

- Whether to accept this decision as written, including the status name and the five exit criteria.
- The number (DEC-016) and the location (`docs/decisions/`) now that `docs/PRD.md` no longer exists.
- Whether the two-runtime-artifacts rule is read as stated under Invariants.
- Whether partial emission belongs in the exit criteria or stays a separate opt-in track.
