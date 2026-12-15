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
- Operates via bump allocation: `vertex_buffer_offset` advances as ranges are staged in a CPU mirror (`stage_upload`); the whole frame's mirror reaches the buffer in one `queue.write_buffer` per submission (section 4.4).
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

### 4.4 Frame recording: one encoder, one submit, one upload

A presentation is recorded into **one `wgpu::CommandEncoder`** (`paint/recorder.rs`, `FrameRecorder`, owned by `PaintContext`)
and submitted **once**. Layers own no encoder: `begin_layer` marks a target active, draws go to the recorder's shared render pass
for that target (at most one pass is open; asking for another target, a standalone pass, a copy or a compute pass closes it),
and `end_layer` settles a pending clear (an empty pass with the layer's clear) and closes the pass, but submits nothing.
Composites, filter batches, copies, masks, backdrop quads and the readback compute pass record in call order, which is what makes
reusing pooled textures and holding `retained_sources` safe without submit boundaries: a later pass can only be recorded after
the earlier one that used the same texture.

Submitting happens in exactly these places (`PaintContext::submit_recorded`): the readback that presents the frame
(`readback_target_with` for full frames, `readback_rects_target_with` for partial ones, `Context::readback_rgba`),
`Context::flush()`, and `advance_presentation_frame` for anything left over. `queue.submit` is followed by `map_async` and the single
blocking `poll(Wait)` as before. The self-test of `clip_selftest.rs` runs once at startup with encoders of its own and flushes the
frame before each of them.

**Coalesced upload.** Instance data and the readback's rectangle table and parameters are allocated from the persistent buffer
(usage `VERTEX | UNIFORM | STORAGE | COPY_DST`; binding ranges at the device's offset alignment) and written into a CPU mirror
(`staged`). `flush_uploads` sends the mirror with **one** `write_buffer` just before the submit, so the writes land ahead of every
recorded command. Growth mid-frame flushes what was staged into the old buffer and closes the open pass (passes recorded earlier keep
the old buffer alive); the offsets of later ranges belong to the new one. Text atlas pages are append-only and images use fresh
textures, so the wider window between `write_texture` and the commands that sample it cannot overwrite what an earlier recorded pass
reads. The offset, mirror and 120-frame decay reset when a submission completes with no layer left open.

**Measured trade-off** (release, `--emit partial`, ring-sim, 7 interleaved runs of 2000 frames, medians, A = before): CPU per frame
(user+sys, whole process) fell on every scene that had more than one submit, and frame p50 did not improve: text-heavy 0.91 -> 0.75 ms CPU,
p50 1.28 -> 1.31 ms; shadows 2.31 -> 1.77, p50 3.48 -> 3.44; blur-regions 2.70 -> 1.81, p50 4.15 -> 4.03; surface-blur-12 3.24 -> 2.64,
p50 3.76 -> 4.59 ms. One submit means the GPU starts when the CPU has finished recording, where several submits let it run the
earlier layers meanwhile, so GPU-heavy frames gain latency and lose it back. A submit after each filter batch (tried, not kept) restored
part of the latency (surface-blur-12 p50 4.29 ms) and all of the CPU cost (3.32 ms). `Context::flush()` is the explicit place to choose
that trade-off per frontend.

`Context::gpu_stats()` returns cumulative `GpuStats` (`submits`, `render_passes`, `compute_passes`, `uploads`, `upload_bytes`;
`since()` differences two readings), pinned by `tests/frame_recording.rs` (one submit and one upload for frames with nested layers,
composites, copies, surface filters; growth and reuse of the upload buffer; failed operations) and the dashboard JSON
(`gpuPerFrame`).

---

## 5. Backdrop Blur & Effect Intermediates

`Context::filter_backdrop` (`composite/effects.rs`, `render_effect_chain`) and `Context::capture_backdrops`
(see "Backdrop sets" below) blur a region and optionally colour-filter it, in passes recorded into the frame's
encoder (section 4.4); both run `composite/filter_batch.rs`. The region is the box's own rectangle, so the blur never reads
or writes outside it; texels beyond its edge repeat the edge texel.

**Kernel.** A separable Gaussian, `sigma = max(radius / 2, 0.75)` px, truncated at about `radius`
(2 sigma), radius clamped to 32. The passes are those of `shaders/backdrop_blur_core.wgsl` (one
pipeline per instance layout; the instance's `mode` selects the pass; `backdrop_blur.wgsl` is the 32-byte wire
kind 15 entry, `backdrop_blur_atlas.wgsl` the 64-byte batched one), and `BlurPlan` (`composite/effects.rs`) picks them:

| radius | passes |
|---|---|
| <= 8 | **two, on the image.** Horizontal: one texel load per tap over a straight-alpha image (colour is weighted by alpha, so it is premultiplied per texel), or one bilinear fetch per tap over a rendered target (already premultiplied); premultiplied output. Vertical: two taps per bilinear fetch, straight alpha out. Its support is exactly the radius. |
| > 8 | **four, on a grid `factor` times coarser** (`factor` 2 to 8): (1) box average of `factor x factor` texels down to the grid (over a rendered target `ceil(factor / 2)` squared bilinear fetches per grid texel, a fetch on the boundary between two texels being their exact average; over a straight-alpha image `factor` squared loads), into a texture `ceil(w / factor) + 2` by `ceil(h / factor) + 2` whose one texel border holds the repeated edge texels; (2) horizontal Gaussian on the grid, one bilinear fetch per tap; (3) vertical Gaussian on the grid, two taps per fetch; (4) bilinear upsample at the final resolution, one fetch per pixel, back to straight alpha. |

The factor is the largest the quality allows: `floor(sigma / 2)`, so the Gaussian keeps `sigma >= 2` texels on its grid
(and at least `ceil(radius / 8)`, the shader's 8 taps per side). That bound is the upsample's: linear interpolation of an edge blurred by
`sigma` texels is off by at most `h^2 / 8 * 0.242 / sigma^2` of the contrast, 0.76 % (2 levels of 255) at 2 texels. The
box average widens the kernel by `(factor^2 - 1) / 12` px^2 of variance, which the Gaussian on the grid leaves out
(`grid_sigma`): the whole is the `sigma` above. The border makes the blur continue past the image's edge as repeating its edge texels does,
in both axes, and the upsample interpolates against it (the fused design this replaced down-sampled only inside the horizontal pass, had no border column and held the
first and last half block flat). Radii 8.5 to 11.9 are factor 2, 12 to 15.9 factor 3, 16 to 19.9 factor 4, and so on up to factor 8 at 32.

The weights and offsets (and the merging of tap pairs into one bilinear fetch,
`(p a + q b) / (a + b)`) are computed in the vertex stage (6 invocations per pass), not per pixel,
and reach the fragment stage as flat values: no `exp()` per tap per pixel. The instance carries the kernel in texels of the grid
the pass runs on (`radius`, `sigma`). Edge texels repeat beyond
the region, as before; translucent edges keep their colour. A pass reads and writes only its own region (every fetch is clamped
half a texel inside the region, the box average and the upsample as well), so no gutter between images in an atlas is needed at any factor.

A "bilinear fetch" of the blur passes, and the read of a filtered surface when it is drawn (`fs_region`), is `textureLoad`s mixed in the shader
(two along one axis in the Gaussian passes, four otherwise), not a hardware sampler read, and its position is split into texel and
fraction in the region's own coordinates. A sampler rounds the sub-texel position of whole-atlas coordinates (to a few bits), so where an
image sat in the atlas, and how big the atlas was, changed which weight a fetch got: a surface filtered next to different neighbours
came out a level different in pixels nothing had touched, and partial recomposition (which redoes only damaged pixels and keeps the
rest) then differed from a full repaint. The invariant is that a filtered image is byte-identical whatever else is in its batch
(`a_surface_filters_to_the_same_bytes_wherever_it_sits_in_the_atlas`, and the `partial_emit` property test).

Accuracy is checked by `vexart-rs/tests/blur_accuracy.rs` (`--features gpu-tests`) against the former
full-resolution kernel (truncated at 2 sigma) and against the Gaussian cut at 4 sigma, on an adversarial pattern (step edge, chirp, 2 px checkerboard, per-pixel noise;
opaque and translucent). Against the 4-sigma Gaussian the engine is closer than the truncated kernel is, at every radius above 8
(opaque, max / mean levels, truncated kernel, then engine: radius 12 6 / 0.50 then 5 / 0.41; 16 6 / 0.54 then 3 / 0.27; 24 7 / 0.69 then 3 / 0.28; 32 7 / 0.80 then 3 / 0.35; translucent 12 6.4 / 1.29 then 4.4 / 0.63; 32 3.8 / 0.64 then 2.3 / 0.47), and within 9 levels of the truncated kernel
itself (the previous engine was 8; it was further from the 4-sigma Gaussian: radius 32 8 / 0.94). `vexart-core/tests/backdrop_blur.rs` pins a uniform image of any size (including smaller than the factor in one or both directions) staying as it is,
the antisymmetry of a blurred step (no half-texel shift of the box, grid or upsample), and the impulse response's density, symmetry and bound at factors 2, 4, 6 and 8;
`tests/surface_filter.rs` compares odd and one-texel surfaces of every factor, batched next to one another, with the same surfaces filtered alone.

**Where the time of a blur goes.** On the Apple GPU (1080p, blur 48 = 32 on four 384 x 864 panels, `--emit full`) the fused design this replaced
(the horizontal Gaussian taken over boxes, `ceil(factor / 2)` squared fetches per tap, then the vertical Gaussian and the upsample fused at full resolution) spent
2.3 ms in the horizontal pass and 0.8 ms in the vertical one of a 5.5 ms frame, measured by skipping each draw: 13 taps x 9 fetches per grid texel and 7 fetches per pixel.
At factor 2 (blur 16) the vertical pass was the larger, 1.3 ms of 4.5. The four-pass plan does the box once (1 to 16 fetches per grid texel), the two directions on `1 / factor^2` of the pixels (at most 17 fetches per texel
horizontally and 9 vertically, 9 and 5 for the usual `sigma` of 2 texels), and fetches once per pixel at full resolution; skipping draws again, the Gaussian passes on the grid are unmeasurable (under 0.05 ms),
the upsample costs 0.4 ms. Frame p50, same scenes: blur 48 5.5 to 3.4 ms, blur 16 4.5 to 3.4 ms; the price is two more passes per batch (the Metal driver keeps about 2 MB
per render pass) and three small textures. Straight-alpha images (`filter_backdrop` on an image) take the load-per-texel path (modes 0 and 1 of
`backdrop_blur_core.wgsl`; the premultiplied ones are 4 and 3; 2 is the vertical pass at full resolution, 5 the vertical pass on the grid, 6 the upsample). Wire kind 15 takes the same modes with the kernel in
texels of the grid (1 and 3 used to be the fused down-sampling horizontal pass, whose job is now mode 4 on the grid); its `_pad` is `sigma` (zero: the full-resolution default).

**Intermediates** (the blur's temporary, the filter's output) come from the texture pool and go
back to it once the submission that reads them is recorded; the first pass of a reduced blur
writes a texture `1 / factor^2` the size of the region (plus its border), and two more of that size hold the Gaussian's passes.

**Backdrop sets** (`composite/backdrop.rs`, `composite/filter_batch.rs`). The Metal driver keeps ~2 MB of
its own memory per render pass until the GPU retires it, whatever the size of the pass, and a backdrop box
used to cost about six passes (end the layer, copy, two blur passes, mask, composite) plus a submit of the
whole target: 12 blurred panels were ~75 passes and ~250 MB. Boxes that see the same pixels now share
everything:

1. `Context::capture_backdrops(target, &[BackdropBox])` ends the target's open layer (so the filters, recorded after it,
   see everything drawn so far; nothing is submitted), filters all the boxes in the same passes (`FilterJob`s: one instanced draw per stage, each
   instance reads its own region of the source and writes its own region of the destination, edge texels
   repeating inside the region so neighbours never mix) and reopens the layer (`LoadMode::Load`, same
   scissor). Stages no box needs are not recorded: a blur-only set is two passes however many boxes it has
   when every blur is at most 8 px (horizontal, vertical) and four when any is wider (box average, the
   Gaussian on the grid in two passes, upsample; narrow blurs of the same set take part in the first and last).
   The first pass reads the target as it is (it holds premultiplied colour,
   which bilinear fetches average correctly: this is most of what the pass used to cost, see below); only a box
   with a colour filter and no blur is copied to straight alpha first (the snapshot pass, which the colour pass
   reads), and a colour filter is one more pass. Atlases are packed in rows
   (`shelf_pack`), split in more than one set of textures only when they exceed the device's texture limit.
2. `Context::draw_backdrop(target, set, index)` draws one box as a quad in the layer's open pass
   (`backdrop_composite.wgsl`: texel-for-texel copy, corners rounded by the SDF of `image_mask.wgsl`, the blend
   of the image pipeline). It records no pass of its own, so the box lands in paint order among the draws
   before and after it.
3. `Context::release_backdrops(set)` returns the atlases to the pool. A layer that drew the set holds them
   until it ends (`ActiveLayerRecord::backdrop_sets`, as `retained_sources` does for targets), so a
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
   the batched blur and colour passes. A blur-only batch is two passes (four when a blur is wider than 8 px) however many surfaces it has. The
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
parent's group and is drawn after its own children's group was filtered (inside out). A group has no size cap: all the filtered children of
a parent are one group (the engine splits a batch only where its atlases would exceed the device's texture limit). Groups were capped at a quarter
of the target's pixels so that the GPU could overlap one group's chain with the drawing of later surfaces; that
overlap needs the work to be submitted in pieces, and a frame is one submit now (section 4.4), so the cap bought nothing and cost
passes, driver memory and CPU. Measured (1080p, blur 16, `--emit full`, release, ring-sim, medians of 5 interleaved runs of 1000
frames, load 2 to 6; frame p50 / CPU per frame / footprint / render passes, per-surface groups, groups of a quarter, of a half, one group):
`surface-blur-4` 4.54 / 3.27 / 125 / 27, 4.51 / 3.26 / 125 / 27, 3.53 / 2.58 / 99 / 17, **3.37 / 2.29 / 87 / 12**;
`surface-blur-12` 9.04 / 6.33 / 253 / 75, 4.84 / 3.34 / 133 / 30, 4.42 / 3.28 / 121 / 25, **4.48 / 3.12 / 109 / 20**;
`surface-mixed` 7.89 / 5.67 / 222 / 63, 5.43 / 3.98 / 159 / 36, 4.81 / 3.51 / 146 / 29, **4.67 / 3.23 / 126 / 22**.
One group is equal or better on all three measures on all three scenes (twelve panels: p50 equal to the half within noise), so the cap
(`GROUP_AREA_DIVISOR`) and what existed only for it (the area bookkeeping of `SurfaceBatches`) are gone. Backdrop groups never had a cap: they are split only
where the overlap invariant above says so. Measured with the `surface-blur-12` scene of the `dashboard` example (1080p, blur 16): 63 passes per frame to 25 (what is left is one pass per surface for its own content and two per group), frame p50 8.2 to 5.6 ms (and to 5.2 ms with the premultiplied horizontal pass below), CPU per frame 8.2 to 4.0 ms, memory footprint 217 to 131 MB; four tall surfaces and the existing `blur-regions`, `shadows` and `dashboard` scenes are unchanged within noise (that measurement was taken with groups of a quarter: 25 passes). `vexart-rs/src/app.rs` (tests) compare batched,
one-by-one and the old per-surface path pixel for pixel (at most 2 levels apart); `tests/surface_filter.rs` of
the engine does the same through the public API.

**Target views** (`Context::create_target_view`, `composite/target.rs`: `ViewRecord`, `Frame`). A view is a handle that
aliases a rectangle of a parent target's texture, so the surfaces of a filter batch can be drawn into cells of one
atlas target in the one render pass of its layer instead of one target and one pass each. A view owns no texture and has no
layer: the parent's layer is the one that is open, and `recorder.shared_pass` is keyed by the parent, with the pass's
viewport moved to the view's rectangle (only when it changes). Draws into a view lay out for the view's size (the
frontend's clip-space coordinates and `render_text_batch`'s glyph quads use it as the target size), the scissor is the view's own
(`set_scissor` on a view is in its coordinates; the parent's scissor does not apply) offset by its origin, and the viewport cuts
everything else at the cell, so content that overflows its box cannot land in a neighbour (`tests/target_views.rs`, a 3 x 3 block
of touching cells in several draw orders, with shadow, glow, text and a picture overflowing). Cells need no gutter: the draws never
leave the cell and every filter pass reads only its own region (the clamp above), `filter_surfaces` takes a view as a source
(`source_region`: the parent's texture, the view's rectangle).

Accepted by a view: `submit`/`dispatch`, `render_text`/`render_text_batch`, `render_image_transform_layer`, `set_scissor`/`reset_scissor`,
`filter_surfaces`, `destroy_target`, and only while the parent's layer is open (a view is drawn into it). Everything else (layers, readback,
copies, composites to or from it, backdrops, `draw_filtered_surface`, being the parent of a view, being presented) fails with `Error::InvalidHandle`,
because the registry resolves views only on those paths. Destroying a parent removes its views (a handle never aliases a texture
that went back to the pool); destroying a view leaves the parent alone.

**Two builds of the paint shaders (why a view has its own).** A fragment shader that reads an interpolated varying (a UV, a
local position) does not compute the same value in every place of a target: the rasterizer's precision follows the quad's absolute
position, so a surface drawn at another place of an atlas differed from the same surface drawn alone, measured on Apple Metal in 10
to 20 % of random surfaces (up to 8 levels for shapes, 16 for a picture, 1 level of alpha on glyph edges), while at (0, 0) it was
exact. A view's offset is only in the viewport, so `@builtin(position)` is absolute in the atlas. Every pipeline a view can draw
(shape_rect and its clip-emulating entry, rect_corners, glow, shadow, the three gradients, glyph, image, image_transform) therefore
has two builds, made from one source each (`pipelines::Variant`, `shaders/frame_interpolated.wgsl`, `shaders/frame_exact.wgsl`,
`shaders/frame_common.wgsl`; `pipelines::shader_source` puts the variant's prelude, which defines `const EXACT`, in front of the
shader, and the shader branches on `EXACT`, which the compiler folds):

* **Interpolated** is what the shaders always were: a varying carries the quad's coordinate and the rasterizer interpolates it.
  Every standalone target and the main target are drawn with it, as before views (the `scene_parity` snapshots did not change and the
  frame time is that of the build without views, below). It reads no immediate data and its pipeline layouts have none.
* **Exact** derives where a fragment is in its quad from integers: `frame_pixel` (the whole pixel minus the window's origin) and
  `frame_point` (a vertex in the same pixels). The vertex stage turns the per-quad constants into one flat value (`center`, or `map`:
  `uv = pixel * map.xy + map.zw`; image_transform uses the inverse affine map of the quad's triangle, whose rates also replace
  `dpdx`/`dpdy`/`fwidth`, and text's `fwidth` is `|map.xy|`) and the fragment evaluates it at its pixel, so the same inputs give the
  same bits at any origin. A draw into a view uses it (`pipeline_for_kind(kind, registry, Variant::for_view(frame.is_view))`). The
  window's origin and size reach it as immediate data (push constants, 16 bytes), set when a shared pass starts on a view and
  whenever its window changes (`FrameRecorder::shared_pass`, `pipelines::set_frame`). The instance's size lanes must be the quad's size
  in pixels, which the exact shape shaders measure by (the interpolated ones scale the quad to them, so they are free there).

The exact pipelines are created on first use and are not part of the warm-up thread, so an app that never draws into a view neither
compiles nor holds them; the first filtered-surface frame pays their creation. A draw into a view that the exact build cannot do is
refused with `Error::InvalidArg` (`view_draws_kind`): circles, polygons and beziers have no exact build, and backdrop blur/filter, image mask and self filter
read other targets. `Features::IMMEDIATES` is required of the device whether or not a view is ever made (only the exact build reads it, but
a context without it would need a second shader module for every interpolated pipeline and a fallback in the frontend to standalone
targets, which has no adapter to test it on here; Metal has the feature).

**Invariants.** (1) A surface drawn in a view has the same bytes at any origin, in an atlas of any size, beside any neighbours
(`tests/target_views.rs`, tie-heavy content: a stroke exactly 2.5 wide, the hard texels of a checkerboard picture, 400 random surfaces,
neighbours that overflow into the cell). (2) Standalone targets render exactly as before views (`scene_parity`, and the unmodified
tests that leave the size lanes free). (3) Partial frames equal full repaints, which holds only if a surface's variant never changes
with what is drawn beside it: a view is not byte for byte a standalone target (the two draw the same picture and differ where
rounding breaks a tie the other way, measured at up to 4.7 % of the bytes of a surface with a picture, 0.7 % of one of shapes and
2 levels of premultiplied alpha on text), so the frontend decides view or standalone for a surface from the surface alone
(`surfaces::view_size`: its size and whether it holds only plain draws and pictures) and never from the frame, the batch or how many
there are. The atlas packer only decides which page and cell (`surfaces::Atlas::pack`: shelves, a new page when one is full, a page
of exactly its size for a surface larger than the main target's larger side), never whether; `surfaces.rs` tests pin both.

**Cost.** Flat varyings are expensive on Apple GPUs (all-flat varyings made `text-heavy` 60 % slower, measured by switching shaders one at a
time), and an all-exact build (every target drawn with the exact shaders) cost the scenes that have no views 2 to 11 % of frame time; that
is why the interpolated build stays for everything but views. Both builds declare both sets of varyings in one `VSOut` and branch on
`EXACT`; the interpolated build compiles to what it was (measured below), so the unused flat members cost nothing. The frontend
(`vexart-rs` `App::filter_group`) draws the surfaces of a filter batch that hold only plain draws and pictures into cells of atlas targets (one
render pass per page, all cells laid out before anything is drawn, the page cleared once) and the others onto targets of their own.
Measured on 1080p, shm ring-sim, `--emit partial`, interleaved, 7 runs of 2000 frames each, machine load mean 3.0 (it was not quiet: a rerun
with an identical copy of the baseline binary differs from it by up to 3.6 % on min p50 and 13 % on min CPU, so only medians are read);
frame p50 ms (min of runs), then CPU ms per frame (median):

| scene | before views | all-exact (previous build) | two variants | CPU: before / all-exact / two variants |
|---|---|---|---|---|
| text-heavy | 1.26 (1.17) | 1.34 (1.27) | 1.29 (1.19) | 0.71 / 0.73 / 0.75 |
| dashboard | 2.23 (2.20) | 2.37 (2.35) | 2.23 (2.21) | 1.89 / 1.95 / 1.89 |
| shadows | 3.13 (3.00) | 3.48 (3.33) | 3.17 (3.11) | 1.66 / 1.82 / 1.68 |
| blur-regions | 3.19 (3.15) | 3.42 (3.38) | 3.20 (3.15) | 1.63 / 1.79 / 1.64 |
| corners | 1.09 (1.05) | 1.11 (1.01) | 1.09 (1.07) | 0.65 / 0.61 / 0.63 |
| heavy-bg | 3.74 (3.60) | 3.98 (3.91) | 3.65 (3.52) | 2.23 / 2.29 / 2.19 |
| surface-blur-4 | 3.31 (3.25) | 3.50 (3.39) | 3.26 (3.20) | 1.77 / 1.78 / 1.66 |
| surface-blur-12 | 4.58 (4.38) | 3.57 (3.48) | 3.34 (3.28) | 2.69 / 1.73 / 1.67 |
| surface-mixed | 5.21 (5.19) | 4.36 (4.25) | 4.14 (4.02) | 2.94 / 2.04 / 1.98 |

The scenes without filtered surfaces are within noise of the build before views (medians within 0.1 to 2.5 %; a second round of
`text-heavy`, `shadows` and `corners`, 9 runs with a control copy of the baseline: -3.3 to +0.5 %); the scenes with surfaces keep what
views gave (`surface-blur-12` p50 4.58 to 3.34 ms and CPU 2.69 to 1.67 ms; `surface-mixed` 5.21 to 4.14 ms and 2.94 to 1.98 ms) and are at
least as fast as the all-exact build. `surface-blur-4` is not slower than separate targets here (3.26 against 3.31 ms).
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
- **Ring Buffer (`SHM_RING_SLOTS = 3`)**: a fixed pool of 3 reusable slots, each the segments of one presentation (a whole frame is one segment; a frame of patches is one segment per rectangle, all in one slot, which is free again only once the terminal has unlinked every one of them).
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
environment: `ContextConfig::from_env()` and, in the Rust frontend, `AppConfig::from_env()` / `build_app`. A frame is sent as patches while that costs less than sending it whole (a cost model, below: with the
measured constants the crossover on 1080p is a damaged area of about 40 % of the target); past that the frame goes out whole. `VEXART_PARTIAL_EMIT=0` (`false`, `off`) opts out and the emission is then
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

**One readback for all the rectangles.** A region readback is synchronous (wait, consume, unmap; its submit carries the whole frame) and its fixed
cost is about 0.6 to 0.7 ms (submit, the GPU draining the frame's work, map), against about 0.5 ns per pixel read. A frame of k
rectangles is therefore read back in one pass: a rectangle table (`x, y, w, h`, first output pixel, first tile) goes to the GPU and
one compute dispatch (`unpremultiply_pack_rects.wgsl`) unpremultiplies every rectangle, reading the target in 16x16 tiles, and packs
their pixels, rectangle after rectangle and row after row without padding, into one buffer that is mapped once. Each rectangle's pixels
are a contiguous run of that buffer, so the emitter copies a rectangle into its segment with one memcpy and no row gather. The dispatch
spreads its tiles over two dimensions when a target has more than 65535 of them (tested at 4112 x 4112). Before this the planner chose
between reading the box around the rectangles and one readback per rectangle (a second readback cost another 0.6 to 0.7 ms) and merged
to at most three rectangles; both choices are gone.

The paint context owns one set of buffers for all readbacks (`RegionalReadbackPool`): the storage buffer the compute pass writes and, only on the `Staged` readback path, a `MAP_READ`
staging buffer. On the `Mappable` path (the adapter has `MAPPABLE_PRIMARY_BUFFERS`, as the full-frame readback also uses) the storage
buffer is mapped itself: no staging buffer, no GPU copy. The pool starts at 1 MB, grows geometrically only when a frame needs
more, and never past the size of the target being read (the default policy patches only frames whose rectangles hold fewer pixels than the target, because a patch pixel costs more than a whole-frame one). It is released when a
target is destroyed and no live target is as large as the pool (so a resize gives the old size back), by `Context::trim`
and with the paint context; the next region readback builds it again.

**One render pass to recompose all of them.** `Context::recompose` redoes the damaged rectangles in a single render pass: for each, the
scissor is set, the rectangle is reset to transparent through a pipeline that replaces instead of blending, and the layers are drawn.
Doing that as separate passes (the previous design) loaded and stored the whole target for every step.

**Emission of the patches.** Each rectangle is one `a=f,r=1,x,y,s,v,X=1,t=s,S=<bytes>,q=1` escape, written together between one pair of
synchronized-update brackets, and one SHM segment of its own, copied straight from the packed readback. One segment cannot carry
all of a frame's rectangles even though the protocol's `O=` (offset) and `S=` (size) keys could address sub-ranges of it: the terminal
`shm_unlink`s the name as soon as it has read it (Kitty's specification; Ghostty's `readSharedMemory` does the same), so only the first
escape that named the segment would find it. A regular file (`t=f`) is not unlinked and could be shared, but nothing tells the sender when the terminal
has finished reading it. Per rectangle the producer pays a `shm_open`, `ftruncate`, `mmap`, copy, `munmap` and `close`, the ring probes the name once to learn that
it is consumed, and the escape is about 100 bytes (the measured 4.0 us above).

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

**The patch-or-whole decision has one definition, and it is a cost model.** `plan_damage` (`composite/damage.rs`) is the one place
that decides, for the rectangles of a frame's damage, how many patches to send and whether to send the frame whole instead.
`Context::recompose`, the emitter and the per-target ledger (which accumulates damage between emissions) all apply it, and
`Context::plan_recompose(target, damage)` answers it before anything is drawn (`Damaged` only when the mode is armed, the target is
retained and patching costs no more than a whole frame). It has no thresholds of its own: both decisions compare two costs under
`DamagePolicy`, three constants.

* A frame sent as patches pays `rect_ns` for every rectangle and `patch_pixel_ps` for every pixel of every rectangle.
* A frame sent whole pays `full_pixel_ps` for every pixel of the target and nothing per rectangle.
* *Merge* two rectangles into their bounding box when that saves cost: one rectangle fewer saves `rect_ns`, the pixels of the box that
  belong to neither cost `patch_pixel_ps` each, and pixels the two share are no longer sent twice (a saving). The pair with the largest
  saving is merged first and the pairs are re-ranked after each merge (a merge can make the next one cheaper), until no pair saves.
  There is no cap on the number of rectangles and no separate overlap rule: the result is bounded by the costs
  (k rectangles cost k x `rect_ns`, which cannot exceed a whole frame's cost for the frame to be patched at all).
* Send the frame *whole* when the merged rectangles cost more than a whole frame.

Two rectangles that overlap are sent as they are when merging them would cost more than sending their shared pixels twice: both patches
carry the same pixels of the same retained target, so the terminal ends in the same state whichever lands last.

**The measured constants** (Apple M-series, Metal, 1920x1080, SHM ring, release build, `examples/dashboard --scene scatter --rects K
--side S --output ring-sim`, K squares of S pixels each changing every frame, 21 shapes, 3 runs of 400 frames each, medians, least-squares fit
`frame = a0 + k x rect + P x pixel` over the patch frames, the whole-frame time taken from the same scene with the mode forced to
whole frames; the terminal is the emulated SHM consumer of the benchmark, which maps, copies and unlinks each segment):

| | per rectangle | per pixel | fixed |
|---|---|---|---|
| patch frame, producer wall clock | 4.0 us | 1.38 ns | 0.84 ms (`a0`) |
| patch frame, emulated terminal CPU | 3.4 us | 0.47 ns | 0.02 ms |
| whole frame, producer wall clock, beyond `a0` | | 0.42 ns | (1.71 ms in all) |
| whole frame, emulated terminal CPU, beyond its `a0` | | 0.38 ns | (0.80 ms in all) |

`DamagePolicy::default()` sums the producer and the terminal columns: `rect_ns` 7_400, `patch_pixel_ps` 1_850, `full_pixel_ps` 800 (the
whole frame's fixed cost is subtracted because the patch frame pays it too). A patch pixel costs 2.3 times a whole-frame pixel (the
whole-frame path reads the target with one persistent pass, hashes while it copies and paints without a scene target; the patch path
recomposes, packs, copies per segment), so the break-even area is `full_pixel_ps / patch_pixel_ps` = 43 % of the target for a single rectangle (30 % counting the
producer alone), not the 50 % this mode used to apply: scenes measured around it (K, S, damaged pixels, patch frame + terminal CPU against
whole frame + terminal CPU, ms): 8 x 256 (0.66 M pixels, 2.27 against 2.59), 32 x 128 (0.82 M pixels, 2.63 against 2.60: the tie), 100 x 32 (0.42 M pixels, 2.43 against 2.63).
Merging two rectangles pays when the pixels the box adds cost less than a rectangle: under 4000 pixels (`rect_ns / patch_pixel_ps`).
Note the terminal column is a lower bound: a real terminal also converts and uploads, and the SHM consumer's own
costs (`shm_open`, `mmap`, copy, `unlink` per segment) are all it counts. A terminal whose per-edit cost differs (an `a=f` edit
that copies or uploads the whole image costs `rect_ns` more per rectangle) can pass its own `DamagePolicy`.

**The dashboard scene goes whole for a legitimate reason.** Its per-frame damage, as the tile footprint reports it, is 15 to 17
rectangles of 55 % of the target (the animated bars of 18 list rows, whose text slides with the bar width, plus the header badge): over the
43 % break-even by itself, whatever the merge policy. The old planner merged those to three rectangles first, whose boxes cover more still. Forcing patches on
it measures 2.9 ms against 2.2 ms for whole frames.

The Rust frontend (`native/vexart-rs`) is such a frontend: with `AppConfig::partial_emit` (or `VEXART_PARTIAL_EMIT` through
`AppConfig::from_env()`, or `AppOptions::partial_emission`) it derives the damage from the footprints of what it drew (see
`native/vexart-rs/src/damage.rs`) and asks `Context::plan_recompose` what the frame can be before drawing. A patchable frame is
painted on a scene target and the retained final target is updated with `Context::recompose`; a frame that cannot be a patch
(damage unknown, costing more as patches than whole, the probe not answered, target not retained) is painted straight onto the presented target exactly as with
the mode off and declared with `Context::mark_composed`, so it costs what a whole frame costs, allocates no scene target, and the next
frame can be a patch without an extra whole recomposition. The frontend forwards terminal input to `observe_terminal_input`. A frame
whose footprints did not change draws and sends nothing. `native/vexart-rs/tests/partial_emit.rs` checks the retained target against a full
repaint, including across transitions between the two paths.

**Automatic fallbacks (a full frame is sent, never a wrong image):** first frame; resize or a new target; image id
change; no patch base after a failed or partial write; the terminal has not answered the capability probe;
damage whose patches cost more than a whole frame (the cost model above); tmux / Unicode-placeholder presentation (never patched); and, for the rest of the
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
