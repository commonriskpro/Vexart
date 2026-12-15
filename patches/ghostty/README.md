# Ghostty patch: Kitty image damage rectangles

A private, local patch for [Ghostty](https://github.com/ghostty-org/ghostty) that makes
Kitty graphics frame patches cheaper. It is not submitted upstream. Vexart works with a stock
Ghostty; this patch only reduces Ghostty's own CPU use when a client updates a small part of a
large image every frame.

Base: upstream tag `v1.4.0`, commit `83fb95624b0439ee660c2679b43b38c8b63769cd`.

## What it does

- Keeps a per-image list of damage rectangles for Kitty graphics frame patches, so only the
  changed rectangles are uploaded to the GPU instead of the whole image.
- Merges rectangles by cost (upload size versus rectangle count) and falls back to a whole-image
  upload when that is cheaper.
- Backs linear Metal image textures with a buffer, so partial updates write into it directly.
- Reuses a single patch staging buffer across updates instead of allocating one each time.

Files touched: `src/renderer/Metal.zig`, `src/renderer/image.zig`, `src/renderer/metal/Texture.zig`,
`src/terminal/kitty/graphics.zig`, `graphics_exec.zig`, `graphics_image.zig`,
`graphics_storage.zig`, and the new `src/terminal/kitty/graphics_damage.zig`.

## Apply

```sh
git clone https://github.com/ghostty-org/ghostty.git
cd ghostty
git checkout v1.4.0
git apply /path/to/Vexart/patches/ghostty/kitty-image-damage-v1.4.0.patch
```

## Build

- Zig 0.17.0 (`minimum_zig_version` in the upstream `build.zig.zon`).
- Xcode with the Metal Toolchain: `xcodebuild -downloadComponent MetalToolchain`.

```sh
zig build -Doptimize=ReleaseFast -Demit-macos-app=true
```

The app is produced in `zig-out/Ghostty.app`.

## Tests

Run filtered tests only; the full suite is not needed:

```sh
zig build test -Dtest-filter=Damage
zig build test -Dtest-filter=RectList
zig build test -Dtest-filter="kitty renderer"
```

## Caveats

- Same bundle id as the stock app: it shares its configuration and should not run alongside it.
- Ad-hoc signed.
- Metal backend only; the OpenGL path is not compiled or tested.
- Validated by hand on macOS only.

## Measured effect

Ghostty CPU while a Vexart client renders, single noisy runs:

| Scene | Stock | Patched |
|---|---|---|
| Text-heavy scene | 31.6% | 19.3% |
| Scattered 8-rect scene | 30.5% | 25.1% |

## License

The patch is a derivative of Ghostty, which is MIT licensed:

> Copyright (c) 2024 Mitchell Hashimoto, Ghostty contributors

The MIT terms apply to the patched code; see Ghostty's `LICENSE`.
