# Native Engine: WGPU Pipelines, Compositing & Kitty Transport

> Trimmed after DEC-017: the C ABI (`libvexart`, 50 `vexart_*` exports), the `bun:ffi` bridge and the
> TypeScript frontend were removed; their sections are gone (they are in git history at `0b1c4cc`, file
> `docs/packages/native-wgpu-boundary.md`). What remains describes the engine crate `native/vexart-core`.

The engine is `native/vexart-core`, a Rust library with a deliberately small public API, driven by WGPU 29: low-level GPU rendering, compositing, MSDF vector typography, GPU resource budgeting and Kitty graphics presentation. Its frontend is `native/vexart-rs`, which calls it in process.

---

## 1. Headless WGPU Device & Concurrency Model

Vexart operates entirely headlessly—it does not create a native OS window or display surface. All GPU operations render into offscreen `wgpu::Texture` targets formatted as `Rgba8Unorm`.

### 1.1 Owned `Context`
All native state belongs to one `vexart_core::Context` (`native/vexart-core/src/context/`): the `PaintContext` (WGPU device, pipelines, targets, images, texture pool), the font system and MSDF atlas, and the Kitty/SHM transport (mode, frame caches, zlib workers, SHM segments, output writer). Its safe methods return `Result<T, vexart_core::Error>` (a typed enum with real messages), handles are `Copy` newtypes with private fields (`TargetId`, `ImageId`, `ShmHandle`, `FontHandle`), and there are no raw pointers, flag words or packed arrays in the public API.

`Context::new(ContextConfig { budget_bytes, transport: TransportMode, output: Output::{Stdout, Writer, Discard}, gpu: Gpu::{Eager, Lazy} })` builds one. `Gpu::Lazy` creates the device on the first GPU method ; `Gpu::Eager` fails in `new` when there is no adapter. `Context::render_to_rgba` renders a `CommandBuffer` on a throwaway target and returns pixels, for tests and offline rendering.

**Painting.** A frontend builds a `CommandBuffer` with typed pushes (`push_shape_rect`, `push_glow`, `push_gradient`, `push_shadow`, `push_scissor`; semantic types `Color`, `Rect`, `Radii`, `Gradient`...). Consecutive pushes of one kind coalesce into one batch, and `Context::submit(target, &CommandBuffer)` draws it. The packed wire format is a codec at the edge, kept after DEC-017 although the TypeScript encoder that produced it is gone (whether to keep it is an open owner decision): `CommandBuffer::decode` reads packed bytes (`Context::dispatch` is decode into a context-owned scratch buffer plus submit, with the same rejection, skip and truncation rules), and `encode_wire` writes them. The `#[repr(C)]` instance structs are crate-private. `wire::KINDS` is the single kind/stride table; `native/vexart-core/wire/wire-layout.json` and `golden-vectors.json` are generated and compared by Rust tests (`cargo test -p vexart-core wire::layout_tests`, regenerate with `VEXART_UPDATE_WIRE=1`).

**Compositing and text.** Typed parameters replace float/word arrays: `LoadMode::{Load, Clear(Color)}`, `BackdropFilter` (NaN means absent), `RoundedMask { radii: Radii, region: Option<Rect> }`, `ClippedRegion`, `ImageQuad` and `LayerQuad` (same `repr(C)` layout as the 48- and 56-byte wire records, so `composite_layers` views the caller's bytes without copying), `TextRun` with `render_text_batch(&[TextRun])` (packed VXTX bytes decode into the same runs via `decode_text_batch`), `TransportMode`, `ShmMode`. Presentation methods return `NativePresentationStats` by value.

`Context::reset` keeps the context object but releases the GPU, SHM segments and zlib workers.

Still process-wide, by nature: the SHM name counters and orphan reaper, the text-run atlas id counter, and the weak registry that lets the `atexit`/panic hook unlink SHM segments without taking a context lock.

Teardown order (`Context` drop, also run by `reset`): paint context (warm-up thread joined first, then targets/images/pipelines, device last), atlas, then transport (SHM segments unlinked, frame caches cleared, zlib workers joined). `Context` methods take `&mut self`, so there is no interior locking; the only lock beneath a `Context` is the SHM state mutex, then the pipeline `OnceLock`, and the warm-up thread takes neither of the first two.

### 1.2 Poison-Resistant Mutex Recovery (`lock_or_recover`)
If an operation encounters an internal panic while holding a lock, standard Rust mutexes poison their state, normally causing subsequent calls to crash. Vexart recovers automatically:
```rust
pub fn lock_or_recover<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}
```

---

## 2. All 21 Render Pipeline IDs (`cmd_kind`)

Vexart implements exactly 21 GPU pipeline command kinds indexed in `native/vexart-core/src/paint/pipelines/mod.rs`:

| `cmd_kind` | Pipeline Name | WGSL Shader File | Vertex / Instance Stride | Visual Responsibility |
| :---: | :--- | :--- | :---: | :--- |
| **0** | `rect` | `rect.wgsl` | **32B** (`BridgeRectInstance`) | Flat quads, borders, clear areas |
| **1** | `shape_rect` | `shape_rect.wgsl` | **80B** (`BridgeShapeRectInstance`) | SDF rounded quads with uniform corner radius |
| **2** | `shape_rect_corners` | `rect_corners.wgsl`| **96B** (`BridgeShapeRectCornersInstance`)| SDF quads with independent per-corner radii |
| **3** | `circle` | `circle.wgsl` | **64B** (`BridgeCircleInstance`) | Perfect SDF circles with stroke/fill support |
| **4** | `polygon` | `polygon.wgsl` | **80B** (`BridgePolygonInstance`) | Regular N-sided convex polygons |
| **5** | `bezier` | `bezier.wgsl` | **80B** (`BridgeBezierInstance`) | Quadratic Bezier curves with anti-aliasing |
| **6** | `glow` | `glow.wgsl` | **48B** (`BridgeGlowInstance`) | Outer exponential glow and halo rings |
| **7** | `nebula` | `nebula.wgsl` | **80B** (`BridgeNebulaInstance`) | Procedural noise nebula background clouds |
| **8** | `starfield` | `starfield.wgsl` | **80B** (`BridgeStarfieldInstance`) | Procedural depth-animated starfields |
| **9** | `image` | `image.wgsl` | **48B** (`BridgeImageInstance`) | Direct texture blit (Paint Pass) |
| **10** | `image_transform` | `image_transform.wgsl` | **48B** (`BridgeImageTransformInstance`) | 3x3 projective matrix transformed textures |
| **11** | *reserved* | — | — | Legacy glyph slot (reserved / skipped) |
| **12** | `gradient_linear` | `gradient_linear.wgsl` | **80B** (`BridgeLinearGradientInstance`) | 2-stop arbitrary angle linear gradients |
| **13** | `gradient_radial` | `gradient_radial.wgsl` | **80B** (`BridgeRadialGradientInstance`) | 2-stop centered radial gradients |
| **14** | `gradient_conic` | `gradient_conic.wgsl` | **48B** (`ConicGradientInstance`) | Angular sweep / conic gradients |
| **15** | `backdrop_blur` | `backdrop_blur.wgsl` | **32B** (`BackdropBlurInstance`) | Separable Gaussian blur pass (several modes, see 5) |
| **16** | `backdrop_filter` | `backdrop_filter.wgsl`| **48B** (`BackdropFilterInstance`) | Color matrix filters (brightness/contrast) |
| **17** | `image_mask` | `image_mask.wgsl` | **64B** (`ImageMaskInstance`) | Alpha masking texture with rounded shapes |
| **18** | `glyph` | `msdf_text.wgsl` | **64B** (`MsdfGlyphInstance`) | MSDF vector font typography |
| **19** | `self_filter` | `self_filter.wgsl` | **48B** (`SelfFilterInstance`) | Element-level CSS self-filters |
| **20** | `shadow` | `shadow.wgsl` | **80B** (`BridgeShadowInstance`) | Loop-free closed-form Gaussian-blurred rounded-rect drop shadow (see 3.4) |

> **Prohibition Invariant (`cmd_kind` 9 & 10)**:
> In `paint::dispatch` (`native/vexart-core/src/paint/mod.rs`), `cmd_kind` 9 (`image`) and 10 (`image_transform`) are **strictly prohibited** in the direct render graph buffer. If encountered, dispatch immediately aborts with an error. Image layers are managed exclusively through the compositing operations (`Context::composite_*` image layer methods) to preserve correct z-ordering and target lifecycle.

---

## 3. Wire Format & Binary Command Protocol

Packed command buffers are a contiguous byte buffer (`CommandBuffer::encode_wire` writes it, `CommandBuffer::decode` reads it).

### 3.1 16-Byte Wire Header
Every command buffer begins with a 16-byte fixed header:
```
 0                   1                   2                   3
 0 1 2 3 4 5 6 7 8 9 0 1 2 3 4 5 6 7 8 9 0 1 2 3 4 5 6 7 8 9 0 1
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
|                 GRAPH_MAGIC (0x56584152 = "VXAR")             |
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
|                GRAPH_VERSION (0x00020000 = v2.0)              |
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
|                     cmd_count (u32, LE)                       |
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
|                   payload_bytes (u32, LE)                     |
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
```

### 3.2 8-Byte Command Record Prefix
Each command is serialized with an 8-byte prefix followed immediately by its instance payload:
```
 0                   1                   2                   3
 0 1 2 3 4 5 6 7 8 9 0 1 2 3 4 5 6 7 8 9 0 1 2 3 4 5 6 7 8 9 0 1
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
|         cmd_kind (u16)        |          flags (u16)          |
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
|                     payload_bytes (u32)                       |
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
|                      Instance Data...                         |
```

### 3.3 Packed Instance Buffer Strides
Instance structures are marked `#[repr(C)]` and implement `bytemuck::Pod`:
- **`BridgeShapeRectInstance` (80 Bytes)**:
  `x, y, w, h` (16B), `fill_r, fill_g, fill_b, fill_a` (16B), `stroke_r, stroke_g, stroke_b, stroke_a` (16B), `radius` (4B), `stroke_width` (4B), `has_fill, has_stroke` (8B), `_pad` (16B).
- **`BridgeShapeRectCornersInstance` (96 Bytes)**:
  `x, y, w, h` (16B), `fill_r, fill_g, fill_b, fill_a` (16B), `stroke_r, stroke_g, stroke_b, stroke_a` (16B), `r_top_left, r_top_right, r_bottom_right, r_bottom_left` (16B), `stroke_width` (4B), `has_fill, has_stroke` (8B), `_pad` (20B).
- **`BridgeGlowInstance` (48 Bytes)**:
  `x, y, w, h` (16B), `r, g, b, a` (16B), `radius` (4B), `intensity` (4B), `_pad` (8B).
- **`BridgeShadowInstance` (80 Bytes)**:
  `x, y, w, h` (16B, the padded quad), `color_r, color_g, color_b, color_a` (16B), `radius_tl, radius_tr, radius_br, radius_bl` (16B), `box_w, box_h, offset_x, offset_y` (16B), `blur` (4B), `_pad` (12B). There is no spread and no inset shadow.
- **`BridgeLinearGradientInstance` (80 Bytes)**:
  `x, y, w, h` (16B), `from_r, from_g, from_b, from_a` (16B), `to_r, to_g, to_b, to_a` (16B), `angle_degrees` (4B), `_pad` (28B).
- **`BridgeRadialGradientInstance` (80 Bytes)**:
  `x, y, w, h` (16B), `from_r, from_g, from_b, from_a` (16B), `to_r, to_g, to_b, to_a` (16B), `radius_fraction` (4B), `_pad` (28B).
- **`BridgeImageTransformInstance` (48 Bytes)**:
  `x, y, w, h` (16B), `image_handle` (8B), `m00..m22` packed 3x3 transform (24B).

### 3.4 Box shadows

`shadow.wgsl` evaluates a closed form of the Gaussian blur of the (per-corner) rounded rectangle, with no loops, instead of feeding an SDF distance to a Gaussian. `blur` is the CSS blur radius and the standard deviation is `sigma = blur / 2`: the shadow is 50 % of its colour on the box edge, 16 % one sigma outside and 2 % two sigma outside, and the inside of a box wider than about `4 sigma` is fully opaque. The result is the product of two terms. The blur of the plain rectangle is separable, two differences of error functions (Abramowitz-Stegun 7.1.27, error under 5e-4): exact for any box size, including a box thinner than the blur, and for a sharp corner. Inside a corner's `radius x radius` square that value is scaled by the fraction of the sharp corner's blur that survives the rounding, `halfplane(sd_rounded) / halfplane(sd_sharp)` with `halfplane(d) = 0.5 * erfc(d / (sigma * sqrt(2)))` the blur of a half-plane at signed distance `d` (the ratio is 1 away from the corners and for `radius = 0`, and exact where the corner is wide next to the blur and the edge is locally straight). Each pixel uses the radius of its quadrant's corner. This replaces an exact row-integral version (error function per row, 4 to 8 midpoint samples per corner band, after Evan Wallace's "fast rounded rectangle shadows"), which was within 3 levels of the true blur but made the 400-box `shadows` scene 76 % slower than the original falloff; the closed form is within about 3 % of it on that scene and on the dashboard it is unmeasurable. The price is accuracy at rounded corners only: 10 to 14 levels at most on ordinary rounded boxes and about 21 on a pill whose corners are as wide as the box (mean error 0.2 to 3 levels), against 150 to 204 (mean 29 to 63) for the Gaussian-of-SDF falloff it also replaced; a sharp box is within 0.7 level.

A pixel is a box filter, about a Gaussian of `0.3` px, and that is added to sigma in quadrature: a zero blur is a one-pixel anti-aliased copy of the shape with no division by zero, and an 8 px blur changes by 0.1 %. The quad extends `ceil(1.5 * blur) + 1` px beyond the box and offset (`3 sigma` plus the anti-aliased fringe); the frontend (`shadow_pad` in `vexart-rs/src/paint.rs`) and the shader compute it from `blur` independently and must change together. Accuracy is measured against a supersampled CPU blur of the exact mask by `native/vexart-core/tests/shadow_accuracy.rs` (`--features gpu-tests`), with the original falloff replayed alongside. Glow is a separate, stylised falloff and unchanged.

---

## 4. Dynamic Vertex Buffer Architecture & Decay Cooldown

In early revisions, vertex buffers were allocated dynamically per batch, triggering severe PCIe bus saturation and memory allocator fragmentation.

### 4.1 Steady-State Ring Buffer (2 MB)
Vexart maintains a persistent GPU vertex buffer initialized to **2 MB** (`BASE_VERTEX_BUFFER_CAPACITY = 2 * 1024 * 1024`):
- Operates via bump allocation: `vertex_buffer_offset` advances as instances are copied via `queue.write_buffer`.
- **Zero Allocations**: During standard 60/120 FPS execution, `device.create_buffer` is never called.

### 4.2 Elastic Doubling & Peak Tracking
If an intensive scene exceeds 2 MB:
1. `alloc_vertex_space()` calculates needed capacity and doubles the buffer (`new_capacity = current * 2`).
2. Tracks the highest memory mark reached in the current frame (`vertex_buffer_peak_frame_bytes`).

### 4.3 120-Frame Decay Cooldown
To prevent high-water mark bloat from permanently hoarding VRAM:
1. When frame demand drops back below 2 MB, `vertex_buffer_idle_frames` increments.
2. If peak frame usage remains below 2 MB for **120 consecutive frames** (`VERTEX_BUFFER_COOLDOWN_FRAMES = 120`, ~2 seconds at 60 FPS):
   - Rust frees the oversized buffer.
   - Reallocates the base 2 MB vertex buffer.
   - Returns unused VRAM to the host OS.

---

## 5. Backdrop Blur & Effect Intermediates

`Context::filter_backdrop` (`composite/effects.rs`, `render_effect_chain`) and `Context::capture_backdrops`
(see "Backdrop sets" below) blur a region and optionally colour-filter it, in one command encoder and one
submit; both run `composite/filter_batch.rs`. The region is the box's own rectangle, so the blur never reads
or writes outside it; texels beyond its edge repeat the edge texel.

**Kernel.** A separable Gaussian, `sigma = max(radius / 2, 0.75)` px, truncated at about `radius`
(2 sigma), radius clamped to 32, always two render passes of `shaders/backdrop_blur_core.wgsl` (one
pipeline per instance layout; the instance's `mode` selects the pass; `backdrop_blur.wgsl` is the 32-byte wire
kind 15 entry, `backdrop_blur_atlas.wgsl` the 64-byte batched one). It is evaluated on a grid `factor` times coarser
than the image (`BlurPlan`): `factor` is 1 up to 8 px, then `max(2, radius / 6, radius / 8.5 + 1)`
(2 at 9-16 px, 5 at 30-32 px), which keeps `sigma` at 2.8 grid texels or more and the taps per side
at 8 or fewer.

| radius | pass 1 | pass 2 |
|---|---|---|
| <= 8 | horizontal, one texel load per tap over a straight-alpha image (colour is weighted by alpha, so it is premultiplied per texel), or one bilinear fetch per tap over a rendered target (already premultiplied), full size, premultiplied output | vertical over that image, two taps per bilinear fetch, straight alpha |
| > 8 | horizontal and downsample: each tap is the box average of `factor` x `factor` source texels (over a straight-alpha image, one load per texel; over a rendered target, `ceil(factor / 2)` squared bilinear fetches, each between two texels: one fetch for factor 2), output `ceil(w / factor)` x `ceil(h / factor) + 2` (a border row above and below holds the repeated edge rows) | the same vertical pass, drawn at full size: the bilinear fetch is the upsample |

The weights and offsets (and the merging of tap pairs into one bilinear fetch,
`(p a + q b) / (a + b)`) are computed in the vertex stage (6 invocations per pass), not per pixel,
and reach the fragment stage as flat values: no `exp()` per tap per pixel. Edge texels repeat beyond
the region, as before; translucent edges keep their colour. Accuracy against the former
full-resolution kernel is checked by `vexart-rs/tests/blur_accuracy.rs` (`--features gpu-tests`):
<= 1.6 levels for whole-texel radii up to 8 px, <= 8 levels max / 0.6 mean for the reduced ones on an
adversarial pattern (a hard truncation at 2 sigma rings; the engine is about as far from the 4-sigma
Gaussian as that truncated kernel is).

**Where the time of a blur goes.** On the Apple GPU (1080p, blur 16, twelve 384 x 288 panels or four 216 x 864 ones)
the horizontal pass was about 3 ms of a 7.5 ms frame, the vertical pass under 1 ms, and the snapshot copy and the
per-pass overhead close to nothing (measured by skipping each draw). The horizontal pass is bound by texture loads:
at factor 2 every output texel took 17 taps of 4 loads each, 68 loads, because the source was straight alpha and a
box of texels cannot be averaged by the sampler without premultiplying each one. A rendered target already holds
premultiplied colour, so the batched horizontal pass now reads it as it is, with bilinear fetches (a fetch on the
boundary between two texels is their exact average): one fetch per box at factor 2, `ceil(factor / 2)` squared in
general, one per tap at full resolution. That removed the snapshot copy of blurred jobs as well. Frame p50, same
scenes (`--emit full`): four tall panels 7.4 to 4.2 ms, twelve 7.7 to 5.2 ms, `blur-regions` (backdrop) 7.5 to
4.1 ms. Straight-alpha images (`filter_backdrop` on an image) keep the load-per-texel path (modes 0 and 1 of
`backdrop_blur_core.wgsl`; the premultiplied ones are 3 and 4).

**Intermediates** (the blur's temporary, the filter's output) come from the texture pool and go
back to it once the submission that reads them is recorded; the horizontal pass of a reduced blur
writes a texture `1 / factor^2` the size of the region.

**Backdrop sets** (`composite/backdrop.rs`, `composite/filter_batch.rs`). The Metal driver keeps ~2 MB of
its own memory per render pass until the GPU retires it, whatever the size of the pass, and a backdrop box
used to cost about six passes (end the layer, copy, two blur passes, mask, composite) plus a submit of the
whole target: 12 blurred panels were ~75 passes and ~250 MB. Boxes that see the same pixels now share
everything:

1. `Context::capture_backdrops(target, &[BackdropBox])` submits the target's open layer (so the filters
   see everything drawn so far), filters all the boxes in the same passes (`FilterJob`s: one instanced draw per stage, each
   instance reads its own region of the source and writes its own region of the destination, edge texels
   repeating inside the region so neighbours never mix) and reopens the layer (`LoadMode::Load`, same
   scissor). Stages no box needs are not recorded: a blur-only set is two passes however many boxes it has
   (horizontal, vertical). The horizontal pass reads the target as it is (it holds premultiplied colour,
   which bilinear fetches average correctly: this is most of what the pass used to cost, see below); only a box
   with a colour filter and no blur is copied to straight alpha first (the snapshot pass, which the colour pass
   reads), and a colour filter is one more pass. Atlases are packed in rows
   (`shelf_pack`), split in more than one set of textures only when they exceed the device's texture limit.
2. `Context::draw_backdrop(target, set, index)` draws one box as a quad in the layer's open pass
   (`backdrop_composite.wgsl`: texel-for-texel copy, corners rounded by the SDF of `image_mask.wgsl`, the blend
   of the image pipeline). It records no pass of its own, so the box lands in paint order among the draws
   before and after it.
3. `Context::release_backdrops(set)` returns the atlases to the pool. A layer that drew the set holds them
   until it is submitted (`ActiveLayerRecord::backdrop_sets`, as `retained_sources` does for targets), so a
   set may be released right after its last box was drawn, and a pooled atlas can never be overwritten before
   the pass that samples it ran. This replaced `composite/in_flight.rs` (a hard bound of 16 passes in
   flight): with the pass count small there is nothing to bound.

**The invariant** (documented on `capture_backdrops`, kept by the frontend): the snapshot is the target as it
was at capture, so a box may share a set only if nothing drawn to the target between the capture and the
moment the box is drawn touches the box's region. The frontend's plan builder (`vexart-rs/src/paint.rs`,
`OpenGroup`) keeps, per surface, the regions painted since the group's first box (every shape through
`order`, text with its glyph overhang, images, composited surfaces, and the boxes' own regions) and puts a
box in the group only if its region intersects none of them; otherwise it starts a new group, whose
snapshot includes what was painted. A box inside an offscreen surface (opacity group, transform, rounded
clip) groups on that surface's target, and the parent's group resumes after the surface is composited,
with the composited quad counted as painted. `vexart-rs/tests/backdrop_groups.rs` pins the rule down
(no GPU); `src/app.rs` renders scenes with the rule, with sharing disabled, and with sharing forced past
what it allows, and compares pixels (equal, equal, different). `BackdropStats` (captures, snapshots,
passes, draws; `Context::backdrop_stats`) exposes the counters.

The per-image entry points (`copy_region_to_image`, `filter_backdrop`, `mask_rounded_rect`) remain for other
callers (a rounded clip surface is still masked through them); `filter_backdrop` is the same batch machinery
with one image.

**Surface filters** (`composite/surface_filter.rs`). A filter on an element's own pixels (`Style::filter`) runs
on the element's offscreen surface. It used to cost, per surface, a copy to an image, two blur passes (plus a
colour pass), a pass of its own to composite the image into the parent and the parent's pass starting again:
about five passes each (measured: 4 surfaces 23 passes per frame, 12 surfaces 63). Surfaces finished together are
now filtered together, with the machinery above:

1. `Context::filter_surfaces(&[SurfaceFilter { target, filter }])` filters every finished target whole
   (`filter_batch::Source::Targets`: the horizontal pass has one draw per target, each from its own texture) with
   the batched blur and colour passes. A blur-only batch is two passes however many surfaces it has. The
   result is a set of the backdrop registry (same atlases, same `release_backdrops`, same retention by the
   layers that drew it); the targets may be destroyed as soon as the call returns.
2. `Context::draw_filtered_surface(target, set, index, &ImageQuad)` draws one surface as a quad of any shape
   (corners, opacity, rounding: a transformed surface is a rotated quad) in the parent's open pass, with
   `image_transform.wgsl`'s region entry points (`vs_region` / `fs_region`, 64-byte `SurfaceQuadInstance`: the
   48-byte image-transform instance plus the surface's rectangle of the atlas; the sample is kept half a texel
   inside it, which is what a clamp-to-edge sampler does for an image of its own). No pass of its own.
3. `Context::surface_filter_stats` (`SurfaceFilterStats`: calls, batches, surfaces, passes, draws).

Unlike a backdrop, a surface does not depend on what its parent drew, so no overlap analysis is needed: the
frontend (`vexart-rs/src/surfaces.rs`, `app.rs`) draws the filtered children of a parent (a group) onto their
targets when the first of them is reached, filters them together, and composites each one where its `Pop`
stands, so paint order is exactly what it was. A surface that holds filtered surfaces is itself a member of its
parent's group and is drawn after its own children's group was filtered (inside out). A group covers at most a
quarter of the target's pixels: a group is a serial stretch of GPU work (the chain needs all its surfaces and
the parent needs the chain), so one group for everything keeps the GPU from overlapping the chain with the
drawing of later surfaces. Measured again after the kernel change below (1080p, blur 16, `--emit full`): one
group for everything is 3% slower than groups of a quarter for four tall panels and 7% for twelve small ones,
but uses 14% less CPU and 13% less memory footprint for the four; not grouping at all (every surface its own
group) costs 40% more CPU and 37% more footprint for the twelve with no gain in frame time. The cap is
therefore a latency-for-CPU trade, not a necessity: no atlas area is wasted either way (equal panels tile
exactly) and the passes over the atlas are not the cost (see below). An earlier note here said one group was 30%
slower for four tall panels; that does not reproduce. Measured with the `surface-blur-12` scene of the `dashboard` example (1080p, blur 16): 63 passes per frame to 25 (what is left is one pass per surface for its own content and two per group), frame p50 8.2 to 5.6 ms (and to 5.2 ms with the premultiplied horizontal pass below), CPU per frame 8.2 to 4.0 ms, memory footprint 217 to 131 MB; four tall surfaces and the existing `blur-regions`, `shadows` and `dashboard` scenes are unchanged within noise. `vexart-rs/src/app.rs` (tests) compare batched,
one-by-one and the old per-surface path pixel for pixel (at most 2 levels apart); `tests/surface_filter.rs` of
the engine does the same through the public API.

---

## 6. Kitty Protocol Transports

Vexart outputs graphics through four specialized transport channels:

### 6.1 Direct Base64 Transport (`t=d`)
- Readback pixels are compressed via `flate2` (zlib deflate).
- Transmitted as base64-encoded strings chunked into **4096-byte** payloads:
  - First chunk: `\x1b_Gf=32,s={w},v={h},m=1,a=T,o=z;{chunk}\x1b\\`
  - Subsequent chunks: `\x1b_Gm=1;{chunk}\x1b\\`
  - Final chunk: `\x1b_Gm=0;{chunk}\x1b\\`

### 6.2 POSIX Shared Memory Transport (`t=s`)
Highest throughput transport on Linux/macOS:
- **Ring Buffer (`SHM_RING_SLOTS = 3`)**: Pre-allocates a fixed pool of 3 reusable POSIX SHM slots.
- **Naming Pattern**: Formats names as `/vx-{pid:x}-s{slot:x}-g{gen:x}` to stay well below the POSIX 31-character limit and guarantee monotonic generational isolation across frames.
- **Identical-frame skip, one pass over the pixels**: a whole frame whose digest (xxh3 of its 128 KiB bands plus placement) equals the terminal's current image emits nothing. For an uncompressed ring frame the bands are hashed while they are copied into the slot (`BandZlib::copy_hashed`, caller plus one helper); if the digest says the frame is unchanged the slot is released unsent (`ring_fail_closed`), so no slot or segment stays claimed. Measured on 1080p (M1): this saves about 0.1 ms of frame p50 and 0.3-0.4 ms of user CPU per changed full frame over a separate parallel scan. After a frame that was itself an identical repeat the next one is hashed first and skipped before any slot is created (`FrameCache::repeated_last`), so a streak of identical frames pays only the scan; a full ring (`ShmRingFull`) also falls back to hash-first, since an identical frame needs no slot. Compressed payloads need the band hashes before they are built and always scan first.
- Control code: `\x1b_Ga=T,f=32,s={w},v={h},t=s;{base64_shm_name}\x1b\\`.
- The terminal reads pixels directly from RAM via kernel zero-copy.
- **Panic Cleanup**: Registers a global emergency unwinding hook that invokes `cleanup_all()` on the ring buffer to unlink all active shared memory segments upon unexpected crashes.

### 6.3 Tmux Unicode Placeholder Transport & Double-Buffering
> tmux is out of scope after DEC-017: the engine code below still exists in `vexart-core`, no frontend drives it and nothing tests it end to end.

Enables full-resolution graphics inside tmux 3.4+:
1. **DCS Passthrough**: Graphics control APCs are wrapped inside tmux device control strings: `\x1bPtmux;\x1b\x1b_G...;\x1b\x1b\\\x1b\\`.
2. **Double-Buffering (`a=f` / `a=a`)**: Frame image buffers are preloaded with `a=f` (frame upload) and committed synchronously via placement actions (`a=a`), eliminating display flicker during redraws.
3. **Placeholder Grid**: The visible viewport is emitted as a grid of Unicode private-use characters (`U+10EEEE`), each tagged with combining diacritics encoding image ID, cell row, and cell column.
4. **Retention**: Tmux natively stores and scrolls the Unicode text grid while the outer Kitty terminal overlays the GPU graphic at the exact placeholder coordinates.

### 6.5 Partial (dirty-region) emission — default on, probe-gated

**Status.** On by default (owner decision, 2026-12-09) for everything that reads its configuration from the
environment: `ContextConfig::from_env()` and, in the Rust frontend, `AppConfig::from_env()` / `build_app`. It is used while the damaged area is at most 50 % of the
target; above that the frame goes out whole. `VEXART_PARTIAL_EMIT=0` (`false`, `off`) opts out and the emission is then
byte-identical to the whole-frame path described above. It was validated by the owner on Ghostty 1.4.0 (probe
`a=f SUPPORTED`, visual check, the Rust showcase) and against the protocol stand-in of the `bench` example. It has
NOT been tested on Kitty or WezTerm: what protects them is the runtime capability probe (no answer: whole frames, for
the session) and the rejection fallback (an error reply to a patch: whole frames for the session, and the terminal's image is repaired by a whole frame). It is never armed inside tmux.

> **WARNING: the capability probe is NOT an end-to-end check.** The probe edits a scratch image that is
> never displayed. A terminal can answer `OK` and still fail to repaint a *displayed* image after an
> in-place edit, and the mode would then be armed with a frozen or stale screen. No program can see what
> the terminal draws; only a person can. On a terminal that has not been looked at, run
> a Rust example there (see below) and compare it with `VEXART_PARTIAL_EMIT=0`; if it misbehaves,
> `VEXART_PARTIAL_EMIT=0` is the way out.

**What it does.** Instead of reading back and transmitting the whole final frame, the engine keeps the final
target between frames, recomposes only the damaged rectangles (scissored, after resetting them to transparent),
reads back only that region and sends it as Kitty animation-frame edits (`a=f,r=1,x,y,s,v,X=1,q=1`) of the
root frame of the already-displayed image. The terminal-side image after every frame must equal what a full
frame would have shown, byte for byte.

**Region readback buffers.** A region readback is synchronous (submit, wait, consume, unmap), so the paint
context owns one set of buffers for all of them (`RegionalReadbackPool`): a uniform buffer and the storage buffer the
unpremultiply compute pass writes, plus a `MAP_READ` staging buffer only on the `Staged` readback path. On the
`Mappable` path (the adapter has `MAPPABLE_PRIMARY_BUFFERS`, as the full-frame readback also uses) the storage buffer is
mapped itself: no staging buffer, no GPU copy. The pool starts at 1 MB, grows geometrically only when a region needs
more, and never past the size of the target being read (a region is at most the whole target). It is released when a
target is destroyed and no live target is as large as the pool (so a resize gives the old size back), by `Context::trim`
and with the paint context; the next region readback builds it again. Measured on 1080p (Metal, `Mappable`, `examples/dashboard`): 2 to 9 MB less
footprint than the former three-buffer pool on the partial scenes, frame time and CPU unchanged within noise (the CPU of a light frame is dominated by the one copy of the mapped
pixels into the SHM segment).

**Design choice: edit in place, not ping-pong.** The spec's `a=f` with `r=1` edits the root frame in place, and
Ghostty applies it as a rectangle copy into the stored image. A ping-pong scheme (two frames, edit the hidden
one, switch with `a=a`) needs a second full-size frame in the terminal and must re-send the previous frame's damage to keep
both in step; the edited rectangles already are the minimum data. In-place edits are tear-free enough because
every edit batch is bracketed by synchronized updates (`CSI ? 2026 h/l`) where the terminal supports them; a terminal
without 2026 shows the rectangles in order, each internally consistent.

**Enabling and opting out.** One parsing rule, applied by `PartialEmit::from_env` (Rust: `ContextConfig::from_env`,
`AppConfig::from_env`, the framework's `build_app`) : unset, empty, `1`, `true`, `on` (and any value not listed here), in any case, mean ON with the probe;
`0`, `false`, `off` mean OFF; `force` means ON without the probe (only where edits are known to work).
- `ContextConfig::default()` and `AppConfig::default()` are pure and leave the mode OFF, deliberately: they are what
  headless tests and embedders with an `Output::Writer`/`Output::Discard` sink use, which have no terminal to answer
  the probe and must not be sent probe bytes or change behaviour behind their backs. `from_env()` is what an
  application that presents to a real terminal calls. An embedder opts in with
  `ContextConfig { partial_emit: Some(PartialEmit::default()), .. }` or `Context::set_partial_emit`.
- Tests and scripts that are about whole frames pin `VEXART_PARTIAL_EMIT=0` explicitly.
- `VEXART_KITTY_ANIMATION=1` (the whole-frame animation path) is ignored while this mode is on; combine it with `VEXART_PARTIAL_EMIT=0`.
- Not supported: a cell-coordinate mouse fallback. The engines use SGR-Pixel mouse reporting only (owner decision, 2026-12-09).

**Rust frontend contract.** Compose the final target with `Context::recompose(target, layers, Some(damage))`
instead of begin_layer + `composite_layers` + end_layer, then `emit_frame` / `emit_frame_shm_ring` as usual.
`damage` must cover every pixel whose composite differs from the previous `recompose` of that target, in the
target's pixel coordinates; pass `None` when unknown. Forward everything read from the terminal to
`Context::observe_terminal_input` (observation only; handle the bytes as before). Anything else that writes the
target (`begin_layer`, `dispatch`, ...) invalidates the retained state, and the next frame is whole.

**The 50 % rule has one definition.** `plan_damage` (`composite/damage.rs`) merges the rectangles (at most `max_rects`, 3) and
answers `Full` when they cover more than `max_area_percent` (50) of the target. `Context::recompose`, the emitter and the
per-target ledger (which accumulates damage between emissions) all apply it, and `Context::plan_recompose(target, damage)` answers it
before anything is drawn (`Damaged` only when the mode is armed, the target is retained and the plan is patchable). Boundary tests: 1920x1080
at exactly 1920x540 patches, one row more is whole (`composite/damage.rs`), and the same edge through `plan_recompose` and `recompose`
on a live context (`context/partial_tests.rs`).

The Rust frontend (`native/vexart-rs`) is such a frontend: with `AppConfig::partial_emit` (or `VEXART_PARTIAL_EMIT` through
`AppConfig::from_env()`, or `AppOptions::partial_emission`) it derives the damage from the footprints of what it drew (see
`native/vexart-rs/src/damage.rs`) and asks `Context::plan_recompose` what the frame can be before drawing. A patchable frame is
painted on a scene target and the retained final target is updated with `Context::recompose`; a frame that cannot be a patch
(damage unknown, over 50 %, the probe not answered, target not retained) is painted straight onto the presented target exactly as with
the mode off and declared with `Context::mark_composed`, so it costs what a whole frame costs, allocates no scene target, and the next
frame can be a patch without an extra whole recomposition. The frontend forwards terminal input to `observe_terminal_input`. A frame
whose footprints did not change draws and sends nothing. `native/vexart-rs/tests/partial_emit.rs` checks the retained target against a full
repaint, including across transitions between the two paths.

**Automatic fallbacks (a full frame is sent, never a wrong image):** first frame; resize or a new target; image id
change; no patch base after a failed or partial write; the terminal has not answered the capability probe;
total damage over `max_area_percent` (default 50%); damage that does not merge into `max_rects` (default 3)
rectangles without exceeding that area; tmux / Unicode-placeholder presentation (never patched); and, for the rest of the
session, after an error reply to a patch (the reply is parsed from terminal input without blocking the frame loop;
the next full transmit repairs the terminal). Frame dedup still applies: an unchanged frame emits nothing.
Pending damage accumulates per target until an emit succeeds, so frames the SHM ring defers or the presenter coalesces
are not lost.

**Validation commands for a real terminal (Ghostty, Kitty, WezTerm):**
```bash
cargo run --release -p vexart-rs --example showcase      # the Rust frontend, default mode
cargo run --release -p vexart-rs --example interactive   # moving elements, hover
VEXART_PARTIAL_EMIT=0 cargo run --release -p vexart-rs --example interactive   # the whole-frame reference
```
Look for tearing, frozen output or stale rectangles while the scene animates, and compare against `VEXART_PARTIAL_EMIT=0`.
Run it directly in the terminal (not through tmux, which is never patched).

---

## 7. Unified Resource Management & MSDF Atlas Engine

### 7.1 Unified `ResourceManager`
Native GPU assets are monitored under a global memory cap in `native/vexart-core/src/context/mod.rs` (`ResourceStats`):
- **Default Budget**: **512 MB** (`DEFAULT_BUDGET_BYTES = 512 * 1024 * 1024`), configurable through `ContextConfig::budget_bytes` (enforced minimum: 32 MB, `MIN_BUDGET_BYTES`).
- **Three Priority Tiers**:
  1. `Visible`: Touched in the active frame; strictly protected from eviction.
  2. `Recent`: Active within the last 5 seconds; candidate for eviction under heavy memory pressure.
  3. `Cold`: Unused for >5 seconds; prioritized for immediate LRU reclamation.
- **Tracked Asset Kinds**: `LayerTarget`, `TerminalImage`, `FontAtlas`, `GlyphAtlas`, `ImageSprite`, `TransformSprite`, `BackdropSprite`.

### 7.2 Native MSDF Vector Typography (`fdsm` + `ttf-parser`)
Vexart renders crisp, vector-quality typography at any scale using Multi-channel Signed Distance Fields (`native/vexart-core/src/font/`):
- **Atlas Page Architecture**: Pre-allocates 1024×1024 RGBA8 texture pages (4 MB per page).
- **Glyph Cell Dimensions**: Generates glyphs at fixed 36×36 texel cell bounds using pure-Rust `fdsm` vector contour distance evaluation.
- **Page Capacity**: Fits ~900 glyphs per atlas page, delivering razor-sharp text rendering from 8px to 72px without runtime texture re-rasterization.
