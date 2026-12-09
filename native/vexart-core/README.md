# vexart-core

The GPU engine of [Vexart](https://github.com/commonriskpro/Vexart): WGPU paint pipelines
(rounded rectangles, shadows, gradients, glow, backdrop blur, transforms), MSDF text, image and
canvas textures, layer compositing, and the Kitty graphics transport (shared memory ring and
direct payload, with partial updates).

It has no scene graph and no layout: a frontend records draw commands into a `CommandBuffer`
and hands them to a `Context`. Its frontend is the pure-Rust `vexart-rs` crate, which calls it
in process (a TypeScript frontend over a C ABI existed until DEC-017, see
`docs/decisions/DEC-017-typescript-frontend-removed.md`).

The public surface is `Context`, `Error`, the handle types and `wire`; everything else is
crate-private.

Needs a GPU adapter at run time (Metal, Vulkan or DX12 through wgpu). See the repository for
the architecture notes in `docs/ARCHITECTURE.md` and `docs/NATIVE-ENGINE.md`.
