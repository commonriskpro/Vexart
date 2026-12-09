# vexart-core

The GPU engine of [Vexart](https://github.com/commonriskpro/Vexart): WGPU paint pipelines
(rounded rectangles, shadows, gradients, glow, backdrop blur, transforms), MSDF text, image and
canvas textures, layer compositing, and the Kitty graphics transport (shared memory ring and
direct payload, with partial updates).

It has no scene graph and no layout: a frontend records draw commands into a `CommandBuffer`
and hands them to a `Context`. Two frontends use it: the pure-Rust `vexart-rs` crate (in
process) and the TypeScript engine through the `libvexart` C ABI.

The public surface is `Context`, `Error`, the handle types and `wire`; everything else is
crate-private.

Needs a GPU adapter at run time (Metal, Vulkan or DX12 through wgpu). See the repository for
the architecture notes in `docs/ARCHITECTURE.md`.
