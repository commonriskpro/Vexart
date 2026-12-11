# Architecture

Vexart is a Rust workspace of two crates. Since DEC-017 (2026-12-09) there is no other frontend; the
earlier TypeScript architecture (and the long document that described it) is in git history at `0b1c4cc`.

```
Rust app
  -> vexart-rs    (arena tree, signals, taffy layout, events/focus, components, router, paint commands)
    -> vexart-core (in process, plain Rust calls: WGPU paint, composite, readback, Kitty encoding, transport)
      -> Terminal   (Kitty graphics protocol: shared memory or direct payload)
```

## `native/vexart-core` (engine, library)

A safe, owned `Context` over the GPU. It has no scene graph and no layout: a frontend records draw
commands into a typed `CommandBuffer` and submits them to a render target.

- **Paint**: WGPU pipelines (rounded rectangles, shadows, gradients, glow, backdrop blur and filters, transforms,
  polygons, curves), MSDF text, image and canvas textures. Headless: offscreen `Rgba8Unorm` targets, no window.
- **Composite**: layer targets, damage planning, readback, backdrop sets (boxes that see the same pixels share
  one snapshot and a few filter passes; the frontend decides which boxes may, see NATIVE-ENGINE.md section 5).
- **Kitty transport**: frame encoding, shared-memory ring and direct (zlib, banded) payloads, partial
  (dirty-region) emission behind a runtime capability probe.
- **Public surface**: `Context`, `Error`, handle types, `CommandBuffer` and `wire`; everything else is crate-private.

Details: [NATIVE-ENGINE.md](NATIVE-ENGINE.md).

## `native/vexart-rs` (frontend, library)

The scene graph and everything above the engine, single-threaded, with no JavaScript runtime.

- `tree`/`ui`: retained arena node tree and the `El` builders; `reactive`: sycamore-reactive signals.
- Layout with taffy (flexbox and grid); dirty tracking splits layout-dirty from paint-dirty.
- Input parsing, focus, hit testing, selection, drag, overlays and portals, animation, timers, background tasks.
- Cargo features: `headless` components, `styled` (Void theme), `framework` (router, mount, class mapper),
  `image-*` formats, `markdown`.

Usage and measurements: [native/vexart-rs/README.md](../native/vexart-rs/README.md); overview:
[RUST-FRONTEND.md](RUST-FRONTEND.md).

## Boundaries

- `vexart-rs` depends on the public API of `vexart-core` only.
- Backdrop filters split the work along that line: the frontend knows rects and paint order and groups boxes
  that may share a snapshot (`paint.rs`); the engine snapshots, filters and draws a group
  (`capture_backdrops`, `draw_backdrop`, `release_backdrops`) and does not check the grouping.
- Both crates depend on nothing outside `native/` except the root `LICENSE` (`license-file`).
- Both are `publish = false`.

## Decisions

[docs/decisions/](decisions/): DEC-016 (the Rust frontend, history), DEC-017 (the TypeScript side removed).
