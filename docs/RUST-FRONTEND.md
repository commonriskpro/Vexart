# Rust frontend (`vexart-rs`)

`native/vexart-rs` is an experimental second frontend for the Vexart engine. The engine
(`native/vexart-core`: WGPU paint pipelines, compositing, Kitty encoding, SHM/direct transport)
is shared and unchanged by it; what differs is the layer above:

| | TypeScript frontend | Rust frontend |
|---|---|---|
| Reactivity | SolidJS | sycamore-reactive |
| Layout | Flexily | taffy (flex and grid) |
| Components | `@vexart/headless`, `@vexart/styled` | `vexart_rs::headless`, `vexart_rs::styled` |
| App framework | `@vexart/app` | `vexart_rs::framework` |
| Runtime | Bun, `bun:ffi` | native binary, direct calls |

The TypeScript packages remain the behavioural reference. Status, usage and the measured
numbers are in [native/vexart-rs/README.md](../native/vexart-rs/README.md); the export-by-export
comparison is in [native/vexart-rs/PARITY.md](../native/vexart-rs/PARITY.md).
