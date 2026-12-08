# Getting Started

This guide walks you through installing Vexart, building the Rust native runtime, and rendering your first pixel-perfect terminal UI.

## Prerequisites

| Tool | Version | Purpose |
|------|---------|---------|
| [Bun](https://bun.sh/) | >= 1.1.0 | TypeScript runtime, FFI, package scripts, test runner |
| [Rust](https://www.rust-lang.org/tools/install) | stable | Builds `libvexart`, the native WGPU paint/presentation runtime |
| **Terminal with Kitty graphics** | — | Required: Kitty, Ghostty, Herdr, or WezTerm |

> Vexart is GPU/Kitty-protocol first. Plain ANSI terminals are not a v0.9 target.

## Installation

```bash
git clone https://github.com/commonriskpro/Vexart.git vexart
cd vexart
bun install
cd native/libvexart && cargo build --release && cd ../..
```

## Your first app

Create `my-app.tsx`:

```tsx
import { createApp, useAppTerminal, useTerminalDimensions, colors, radius } from "vexart"

function App() {
  const terminal = useAppTerminal()
  const dims = useTerminalDimensions(terminal)

  return (
    <box
      width={dims.width()}
      height={dims.height()}
      backgroundColor={colors.background}
      alignX="center"
      alignY="center"
    >
      <box
        padding={20}
        backgroundColor={colors.card}
        cornerRadius={radius.xl}
        direction="column"
        gap={8}
      >
        <text color={colors.foreground}>Welcome to Vexart</text>
        <text color={colors.mutedForeground}>Pixel-native terminal rendering</text>
      </box>
    </box>
  )
}

await createApp(() => <App />)
```

Run it:

```bash
bun --conditions=browser run my-app.tsx
```

> **Why `--conditions=browser`?** SolidJS exposes its reactive runtime under the `browser` condition. Vexart needs that runtime for live updates.

### JSX transform cache

`.tsx`/`.jsx` files are compiled by the `vexart/solid-plugin` preload (Babel with `babel-preset-solid`). Results are cached on disk, so only new or edited files are compiled and Babel itself is loaded lazily; a warm start is roughly 120 ms faster for a small app and several hundred ms faster for a large one.

- Location: `node_modules/.cache/vexart-jsx/` of the project (the OS cache directory when there is no `node_modules`).
- `VEXART_JSX_CACHE=0` disables the cache; `VEXART_JSX_CACHE=/some/dir` relocates it.
- Entries are keyed by file content and path, the transform options and the installed Babel/preset versions, so an edit or a dependency upgrade never serves stale output. Unused entries are pruned after 30 days and the directory is capped at 64 MiB.
- Projects that define a Babel config (`babel.config.*`, `.babelrc*`, `package.json#babel`) bypass the cache.
- It is safe to delete the directory at any time.

## Runtime pipeline

When you call `createApp(() => <App />)`, Vexart:

1. Evaluates JSX with SolidJS.
2. Creates and manages the terminal lifecycle.
3. Walks the TypeScript-owned scene graph and computes layout with Flexily in pure JavaScript.
4. Builds a TypeScript render graph and dispatches paint commands to `libvexart`.
5. Presents through Kitty graphics, using native direct/SHM transport as appropriate.

TypeScript owns scene graph, reactivity, walk-tree, Flexily layout, render graph generation, event dispatch, focus, and hit-testing. Rust owns WGPU paint, compositing, Kitty encoding, transport, image assets, and GPU resources.

## Package map

```ts
// Everything in one barrel — app framework, headless, intrinsics, styled
import { createApp, useAppTerminal,
         Button, Input, Textarea, Checkbox, Dialog,
         colors, radius, space, VoidButton } from "vexart"

// Public engine boundary for advanced integrations (mount, terminal, hooks, types)
import { createTerminal, mount, useTerminalDimensions } from "vexart/engine"
```

## Validation commands

```bash
cargo test
cargo build
bun run typecheck
bun test
bun run test:visual
bun run docs:build
```

## Next steps

- [Components](components.md)
- [Hooks & Signals](hooks.md)
- [Examples & Recipes](examples.md)
- [API Reference](api-reference.md)
- [License Verification](license-verification.md)
