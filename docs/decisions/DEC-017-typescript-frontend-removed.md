# DEC-017 — The TypeScript frontend, the npm package and the C ABI are removed; Vexart is Rust-only

**Date**: 2026-12-09
**Status**: ACCEPTED (owner decision, 2026-12-09, stated explicitly: the TypeScript frontend and the npm package are abandoned, `native/libvexart` is deleted, the repository is left as a Rust-only project; git history is the archive).
**Relates to**: DEC-016 (superseded in part: Rust is now the only frontend, the rest of DEC-016 stands as history), DEC-014 (its TypeScript-ownership half is moot, its rejection of the Rust-retained hybrid is irrelevant now that no TypeScript frontend exists), DEC-015 (unchanged).

## Context

DEC-016 introduced `native/vexart-rs`, a pure-Rust frontend over `native/vexart-core`, as an experimental second path. On 2026-12-09 the owner recorded the direction as Rust-first and expected the TypeScript frontend to be dropped if the Rust frontend kept winning. The Rust frontend now covers the surface of the TypeScript one (see `native/vexart-rs/PARITY.md`, kept as a historical checklist), so the owner decided to drop the TypeScript side outright.

## Evidence

The numbers recorded in DEC-016 (end to end behind a stand-in consumer, `dashboard` scene animated at 1920x1080, 3 interleaved runs, medians, shared machine; the stand-in is not a terminal and no real-terminal latency was measured):

| Metric | TypeScript frontend | Rust frontend |
|---|---|---|
| e2e p50, shm | 4.10 ms | 2.70 ms |
| e2e p50, direct | 8.54 ms | 7.24 ms |
| Steady RSS, shm | 176 MB | 31 MB |
| Steady RSS, direct | 192 MB | 37 MB |
| Startup (1 frame, producer only) | ~187 ms | ~94 ms |

Of a 1.65 ms producer frame about 0.12 ms is frontend work; readback and Kitty encoding, shared by both, dominate. The evidence is limited to one machine and one scene family. It supports "lower frontend cost and memory", not "better for application authors".

## Decision

1. The TypeScript frontend (`packages/engine`, `headless`, `styled`, `app`, `vexart`, and the internal `flexily`, `devtools` and `atlas-gen` packages), its examples, benchmarks, scripts, goldens and website/manual are deleted.
2. The npm distribution is abandoned: no `vexart` or `@vexart/*` or `@vexart-native/*` packages, no JS toolchain (package.json, lockfile, tsconfig, boundary lint), no Release Please, no `build-native` workflow.
3. `native/libvexart`, the C ABI whose only consumer was TypeScript through `bun:ffi`, is deleted.
4. The repository is a Rust workspace of two crates: `native/vexart-core` (engine) and `native/vexart-rs` (frontend). Both stay `publish = false`.
5. tmux is out of scope. Engine code for the tmux placeholder transport remains in `vexart-core` but no frontend drives it.
6. Git history is the archive. **The last commit that contains the TypeScript code is `0b1c4cc`** (`git checkout 0b1c4cc` restores the whole TypeScript tree, packages, scripts and docs).

## What is lost

- The JSX/SolidJS authoring API and the Bun runtime path.
- The beta users of the npm package (`1.0.0-beta.x`).
- Retained layers (the TypeScript compositor's per-layer targets); the Rust frontend paints a scene target and recomposes by damage instead.
- The tmux shared-memory path and its harnesses.
- The devtools MCP server, the `vexart` CLI and hot reload, and the font atlas generator (`internal-atlas-gen`).
- About 1,570 TypeScript tests, the visual-test goldens and the perf baselines of the TypeScript engine.
- The C ABI integration tests of `libvexart` (alpha conventions, backdrop blur, image transform, shadow); `vexart-core` and `vexart-rs` have their own tests, but whether every behaviour those four files pinned is still covered was not audited.
- The cross-check of Rust scenes against TypeScript goldens: `scene_parity` now compares only with its own Rust snapshots.

## Consequences

- `AGENTS.md` and `README.md` describe a Rust-only project. Conventional Commits stay, with scopes `(rs)` for `native/vexart-rs`, `(engine)` for `native/vexart-core`, and `(repo)`, `docs`, `ci` for the rest. Releases are not automated.
- `.github/workflows/ci.yml` runs `cargo test --workspace` and `cargo clippy` on macOS and Linux; GitHub Actions is disabled for the repo, so nothing runs yet.
- The packed wire format of `vexart-core` (`wire::KINDS`, `wire/wire-layout.json`, `wire/golden-vectors.json`, `CommandBuffer::decode` and `encode_wire`, `decode_text_batch`) is still part of the engine: the typed `CommandBuffer` encodes to it internally. It was kept because removing it is a design decision, not a mechanical cleanup; its JSON descriptions were also read by TypeScript tests that no longer exist.
- `[profile.release] panic = "abort"` was set so that panics could not unwind across the C ABI; the reason is gone. Resolved by the owner on 2026-12-09: the release profile now uses `panic = "unwind"`, accepting +16-19 % binary size for panic containment (see the comment in the root `Cargo.toml`).

## Open follow-ups

- A CLI, devtools and hot reload for the Rust frontend (none exists).
- Rust examples and user documentation (the existing README files describe what is there; new material is to be written later).
- Enabling CI (the workflow exists, Actions is disabled).
- The real-terminal matrix of DEC-016 exit criterion 1: only Ghostty 1.4.0 on macOS has been validated; Kitty and WezTerm are untested.
- Whether to keep the wire format, move the crates out of `native/`, keep `panic = "abort"` (resolved: unwind, see above), and delete the dated TypeScript-era audits left in `docs/`.
