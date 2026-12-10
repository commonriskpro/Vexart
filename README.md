# Vexart

A GPU-rendered UI engine for the terminal, in Rust. Applications are written against `vexart-rs`
(retained element tree, signals, taffy flex/grid layout, components, router) and drawn by
`vexart-core` (WGPU paint and compositing, then the Kitty graphics protocol over shared memory or a
direct payload). The output is pixels, not cells: anti-aliased rounded corners, shadows, gradients,
glow, backdrop blur, images and canvas, MSDF text.

```
Rust app -> vexart-rs -> vexart-core -> terminal (Kitty graphics protocol)
```

## Status

Experimental. Not published (`publish = false`), no stable API, no release process.

- Validated by hand on **Ghostty 1.4.0 on macOS** only. Kitty and WezTerm are untested; tmux is out of scope.
- Needs a terminal with the Kitty graphics protocol and a GPU adapter (Metal on macOS; Vulkan on Linux is not tested).
- The project used to have a TypeScript/SolidJS frontend and an npm package; both were removed
  (DEC-017). The last commit containing them is `0b1c4cc`.
- The measurements that exist are in [native/vexart-rs/README.md](native/vexart-rs/README.md): one machine, an
  animated dashboard scene, a stand-in terminal instead of a real one.

## Run the examples

From the repository root, in a Kitty-graphics terminal (Ghostty, Kitty, WezTerm):

```bash
cargo run --release -p vexart-rs --example counter
cargo run --release -p vexart-rs --example dashboard
cargo run --release -p vexart-rs --example interactive
cargo run --release -p vexart-rs --example showcase   # six tabs of the Void components
cargo run --release -p vexart-rs --example app        # router app
```

Other examples (`hello`, `gallery`, `memprobe`, `bench`, `scale`, `classbench`) are listed in
[native/vexart-rs/README.md](native/vexart-rs/README.md). Build in `--release`: debug builds are slow.

## Develop

```bash
cargo build --release --workspace
cargo test --profile fast --workspace    # `fast` = release without fat LTO: quick to build
cargo test --profile fast -p vexart-rs --features gpu-tests    # needs a GPU adapter
cargo clippy --release --workspace --all-features
```

## Where things are

| Path | What |
|---|---|
| `native/vexart-core` | the engine: paint, composite, text, Kitty transport |
| `native/vexart-rs` | the frontend: tree, signals, layout, components, router |
| [native/vexart-rs/README.md](native/vexart-rs/README.md) | usage, features, measurements |
| [docs/MIGRATING-FROM-TYPESCRIPT.md](docs/MIGRATING-FROM-TYPESCRIPT.md) | porting an app written against the removed TypeScript/JSX API: setup, mental model, mapping tables, compiled examples, checklist |
| [native/vexart-rs/PARITY.md](native/vexart-rs/PARITY.md) | historical checklist against the removed TypeScript API |
| [docs/RUST-FRONTEND.md](docs/RUST-FRONTEND.md) | overview of the frontend |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md), [docs/NATIVE-ENGINE.md](docs/NATIVE-ENGINE.md) | architecture and engine details |
| [docs/decisions/](docs/decisions/) | decision records (DEC-016, DEC-017) |

## License

Vexart Source-Available License, see [LICENSE](LICENSE).
