# Native WGPU Boundary, Pipelines & Transport Architecture

The native runtime is two crates: `native/vexart-core` (the engine, a Rust library with a deliberately small public API) and `native/libvexart` (only the C ABI over it). They compile to a single C dynamic library (`libvexart.dylib` on macOS, `libvexart.so` on Linux, and `vexart.dll` on Windows). It is driven by WGPU 29.0.1, exposing low-level GPU rendering, compositing, MSDF vector typography, GPU resource budgeting, and high-performance Kitty protocol presentation over `bun:ffi`.

---

## 1. Headless WGPU Device & Concurrency Model

Vexart operates entirely headlessly—it does not create a native OS window or display surface. All GPU operations render into offscreen `wgpu::Texture` targets formatted as `Rgba8Unorm`.

### 1.1 Owned `Context`
All native state belongs to one `vexart_core::Context` (`native/vexart-core/src/context/`): the `PaintContext` (WGPU device, pipelines, targets, images, texture pool), the font system and MSDF atlas, and the Kitty/SHM transport (mode, frame caches, zlib workers, SHM segments, output writer). Its safe methods return `Result<T, vexart_core::Error>` (a typed enum with real messages; the numeric C codes exist only in `libvexart/src/ffi/status.rs`), handles are `Copy` newtypes with private fields (`TargetId`, `ImageId`, `ShmHandle`, `FontHandle`; `from_raw`/`raw` are `#[doc(hidden)]` for the C boundary), and there are no raw pointers, C flag words or packed arrays in the public API.

`Context::new(ContextConfig { budget_bytes, transport: TransportMode, output: Output::{Stdout, Writer, Discard}, gpu: Gpu::{Eager, Lazy} })` builds one. `Gpu::Lazy` creates the device on the first GPU method (the C ABI uses it); `Gpu::Eager` fails in `new` when there is no adapter. `Context::render_to_rgba` renders a `CommandBuffer` on a throwaway target and returns pixels, for tests and offline rendering.

**Painting.** A frontend builds a `CommandBuffer` with typed pushes (`push_shape_rect`, `push_glow`, `push_gradient`, `push_shadow`, `push_scissor`; semantic types `Color`, `Rect`, `Radii`, `Gradient`...). Consecutive pushes of one kind coalesce into one batch, like the TypeScript `GeometryStream`, and `Context::submit(target, &CommandBuffer)` draws it. The wire format is only a codec at the edge: `CommandBuffer::decode` reads TypeScript bytes (`Context::dispatch` is decode into a context-owned scratch buffer plus submit, with the same rejection, skip and truncation rules), and `encode_wire` writes them. The `#[repr(C)]` instance structs are crate-private. `wire::KINDS` is the single kind/stride table; `native/vexart-core/wire/wire-layout.json` and `golden-vectors.json` are generated and compared by Rust tests (`cargo test -p vexart-core wire::layout_tests`, regenerate with `VEXART_UPDATE_WIRE=1`) and checked from the TypeScript side by `packages/engine/src/ffi/wire-layout.test.ts`.

**Compositing and text.** Typed parameters replace float/word arrays: `LoadMode::{Load, Clear(Color)}`, `BackdropFilter` (NaN means absent, as TypeScript sends it), `RoundedMask { radii: Radii, region: Option<Rect> }`, `ClippedRegion`, `ImageQuad` and `LayerQuad` (same `repr(C)` layout as the 48- and 56-byte wire records, so `composite_layers` views the caller's bytes without copying; the shim copies only when they are misaligned), `TextRun` with `render_text_batch(&[TextRun])` (the VXTX bytes decode into the same runs via `decode_text_batch`), `TransportMode`, `ShmMode`. Presentation methods return `NativePresentationStats` by value.

`Context` has two consumers: the C ABI below (for the TypeScript engine) and, in-process with no FFI, the experimental pure-Rust frontend `native/vexart-rs` (DEC-016, proposed; see [decision](../decisions/DEC-016-pure-rust-frontend.md)).

The C ABI is a thin layer over it: each `vexart_*` export parses its arguments, locks the single global `Mutex<Option<Context>>` in `ffi/mod.rs`, calls one `Context` method, and maps `Error` to the existing `i32` code and last-error message (`ffi/status.rs`, with tests pinning every code). The shim also owns the word-to-type conversions: layout flag words, transport mode words, the `load_mode == 0` clear rule, mask mode words and the packed float arrays. Create/destroy keep the `CONTEXT_REF_COUNT` semantics; destroying the last reference calls `Context::reset`, which keeps the context object but releases the GPU, SHM segments and zlib workers.

Still process-wide, by nature: the FFI last-error thread-local, `CONTEXT_REF_COUNT` and the global `Context`, the SHM name counters and orphan reaper, the text-run atlas id counter, and the weak registry that lets the `atexit`/panic hook unlink SHM segments without taking the context lock.

Teardown order (`Context` drop, also run by `reset`): paint context (warm-up thread joined first, then targets/images/pipelines, device last), atlas, then transport (SHM segments unlinked, frame caches cleared, zlib workers joined). Lock order: global context lock, then the per-context SHM mutex, then the pipeline `OnceLock`; the warm-up thread takes none of the first two.

### 1.2 Poison-Resistant Mutex Recovery (`lock_or_recover`)
If an operation encounters an internal panic while holding a lock, standard Rust mutexes poison their state, normally causing subsequent calls to crash. Vexart recovers automatically:
```rust
pub fn lock_or_recover<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}
```

### 1.3 Panic Guard (`ffi_guard!`) & Error Thread-Local
Rust unwinding across `extern "C"` triggers undefined behavior in C ABI runtimes. Every FFI entry point is wrapped in `ffi_guard!`:
```rust
macro_rules! ffi_guard {
    ($body:block) => {{
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || $body)) {
            Ok(code) => code,
            Err(payload) => {
                let msg = if let Some(s) = payload.downcast_ref::<&'static str>() {
                    (*s).to_string()
                } else if let Some(s) = payload.downcast_ref::<String>() {
                    s.clone()
                } else {
                    "unknown panic payload".to_string()
                };
                $crate::ffi::error::set_last_error(format!("panic: {msg}"));
                $crate::ffi::panic::ERR_PANIC
            }
        }
    }};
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
| **15** | `backdrop_blur` | `backdrop_blur.wgsl` | **32B** (`BackdropBlurInstance`) | Separable Gaussian blur sampling backdrop |
| **16** | `backdrop_filter` | `backdrop_filter.wgsl`| **48B** (`BackdropFilterInstance`) | Color matrix filters (brightness/contrast) |
| **17** | `image_mask` | `image_mask.wgsl` | **64B** (`ImageMaskInstance`) | Alpha masking texture with rounded shapes |
| **18** | `glyph` | `msdf_text.wgsl` | **64B** (`MsdfGlyphInstance`) | MSDF vector font typography |
| **19** | `self_filter` | `self_filter.wgsl` | **48B** (`SelfFilterInstance`) | Element-level CSS self-filters |
| **20** | `shadow` | `shadow.wgsl` | **80B** (`BridgeShadowInstance`) | Analytic Gaussian drop and inset shadows |

> **Prohibition Invariant (`cmd_kind` 9 & 10)**:
> In `paint::dispatch` (`native/vexart-core/src/paint/mod.rs`), `cmd_kind` 9 (`image`) and 10 (`image_transform`) are **strictly prohibited** in the direct render graph buffer. If encountered, dispatch immediately aborts with an error. Image layers are managed exclusively through native compositing operations (`vexart_composite_render_image_layer` and `vexart_composite_render_image_transform_layer`) to preserve correct z-ordering and target lifecycle.

---

## 3. Wire Format & Binary Command Protocol

Commands are transferred from TypeScript to Rust via a contiguous packed memory buffer passed by pointer (`buf_ptr: *const u8`, `buf_len: u32`).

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
  `x, y, w, h` (16B), `color_r, color_g, color_b, color_a` (16B), `offset_x, offset_y, blur, spread` (16B), `corner_radius` (4B), `inset_flag` (4B), `_pad` (8B).
- **`BridgeLinearGradientInstance` (80 Bytes)**:
  `x, y, w, h` (16B), `from_r, from_g, from_b, from_a` (16B), `to_r, to_g, to_b, to_a` (16B), `angle_degrees` (4B), `_pad` (28B).
- **`BridgeRadialGradientInstance` (80 Bytes)**:
  `x, y, w, h` (16B), `from_r, from_g, from_b, from_a` (16B), `to_r, to_g, to_b, to_a` (16B), `radius_fraction` (4B), `_pad` (28B).
- **`BridgeImageTransformInstance` (48 Bytes)**:
  `x, y, w, h` (16B), `image_handle` (8B), `m00..m22` packed 3x3 transform (24B).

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

## 5. Complete C FFI Export Signatures (Exactly 50 Functions)

Native C API exports are declared `#[no_mangle] pub extern "C"` or `#[no_mangle] pub unsafe extern "C"`. There are exactly 50 functions exported across all native subsystems:

### 5.1 Library Version & Lifecycle (3 Functions)
```rust
pub extern "C" fn vexart_version() -> u32
pub unsafe extern "C" fn vexart_context_create(opts_ptr: *const u8, opts_len: u32, out_ctx: *mut u64) -> i32
pub extern "C" fn vexart_context_destroy(ctx: u64) -> i32
```

### 5.2 Paint & Command Dispatch (3 Functions)
```rust
pub unsafe extern "C" fn vexart_paint_dispatch(ctx: u64, target: u64, buf_ptr: *const u8, buf_len: u32, stats_out: *mut u32) -> i32
pub unsafe extern "C" fn vexart_paint_upload_image(ctx: u64, rgba_ptr: *const u8, rgba_len: u32, width: u32, height: u32, flags: u32, out_handle: *mut u64) -> i32
pub extern "C" fn vexart_paint_remove_image(ctx: u64, image: u64) -> i32
```

### 5.3 Composite Targets & Operations (13 Functions)
```rust
pub unsafe extern "C" fn vexart_composite_target_create(ctx: u64, width: u32, height: u32, out_target: *mut u64) -> i32
pub extern "C" fn vexart_composite_target_destroy(ctx: u64, target: u64) -> i32
pub extern "C" fn vexart_composite_target_begin_layer(ctx: u64, target: u64, clear_color: u32, flags: u32) -> i32
pub extern "C" fn vexart_composite_target_end_layer(ctx: u64, target: u64) -> i32
pub extern "C" fn vexart_composite_target_set_scissor(ctx: u64, target: u64, x: u32, y: u32, w: u32, h: u32) -> i32
pub extern "C" fn vexart_composite_target_reset_scissor(ctx: u64, target: u64) -> i32
pub extern "C" fn vexart_composite_render_image_layer(ctx: u64, target: u64, image: u64, x: f32, y: f32, w: f32, h: f32, flags: u32, opacity_u32: u32) -> i32
pub unsafe extern "C" fn vexart_composite_render_image_transform_layer(ctx: u64, target: u64, image: u64, matrix_ptr: *const f32, flags: u32) -> i32
pub unsafe extern "C" fn vexart_composite_update_uniform(_ctx: u64, target: u64, source_target: u64, params_ptr: *const u8, clear_rgba: u32) -> i32
pub unsafe extern "C" fn vexart_composite_copy_region_to_image(ctx: u64, target: u64, x: u32, y: u32, w: u32, h: u32, out_image: *mut u64) -> i32
pub unsafe extern "C" fn vexart_composite_image_filter_backdrop(ctx: u64, target: u64, params_ptr: *const u8, params_len: u32, stats_out: *mut u32) -> i32
pub unsafe extern "C" fn vexart_composite_image_mask_rounded_rect(ctx: u64, target: u64, rect_ptr: *const f32, radii_ptr: *const f32) -> i32
pub unsafe extern "C" fn vexart_composite_image_mask_rounded_rect_region(_ctx: u64, image: u64, rect_ptr: *const u8, out_image: *mut u64) -> i32
```

### 5.4 Composite Readback Operations (2 Functions)
```rust
pub unsafe extern "C" fn vexart_composite_readback_rgba(ctx: u64, target: u64, out_ptr: *mut u8, out_len: u32, stats_out: *mut u32) -> i32
pub unsafe extern "C" fn vexart_composite_readback_region_rgba(_ctx: u64, target: u64, rect_ptr: *const u8, dst: *mut u8, dst_cap: u32, stats_out: *mut FrameStats) -> i32
```

### 5.5 Text & MSDF Typography (4 Functions)
```rust
pub extern "C" fn vexart_font_init() -> i32
pub unsafe extern "C" fn vexart_font_query(families_ptr: *const u8, families_len: u32, weight: u16, italic: u32, out_handle: *mut u64) -> i32
pub unsafe extern "C" fn vexart_font_render_text(ctx: u64, target: u64, text_ptr: *const u8, text_len: u32, params_ptr: *const u8, params_len: u32, stats_out: *mut u32) -> i32
pub unsafe extern "C" fn vexart_font_measure(text_ptr: *const u8, text_len: u32, families_ptr: *const u8, families_len: u32, font_size: f32, weight: u16, italic: u32, out_w: *mut f32, out_h: *mut f32) -> i32
```

### 5.6 Kitty Presentation & Transport (13 Functions)
```rust
pub unsafe extern "C" fn vexart_kitty_emit_frame_with_stats(ctx: u64, target: u64, image_id: u32, stats_out: *mut u32) -> i32
pub unsafe extern "C" fn vexart_kitty_emit_frame_shm_owned(/* see native/libvexart/src/ffi/kitty.rs */) -> i32
pub unsafe extern "C" fn vexart_kitty_emit_frame_shm_ring(/* see native/libvexart/src/ffi/kitty.rs */) -> i32
pub unsafe extern "C" fn vexart_kitty_delete_layer(ctx: u64, image_id: u32, stats_out: *mut u32) -> i32
pub extern "C" fn vexart_kitty_set_transport(ctx: u64, mode: u32) -> i32
pub unsafe extern "C" fn vexart_kitty_shm_prepare(name_ptr: *const u8, name_len: u32, data_ptr: *const u8, data_len: u32, mode: u32, out_handle: *mut u64) -> i32
pub extern "C" fn vexart_kitty_shm_release(handle: u64, unlink_flag: u32) -> i32
pub unsafe extern "C" fn vexart_kitty_emit_placeholder_shm_frame(ctx: u64, target: u64, params_ptr: *const u8, params_len: u32, out_handle: *mut u64, stats_out: *mut u32) -> i32
pub unsafe extern "C" fn vexart_kitty_emit_placeholder_shm_ring(/* see native/libvexart/src/ffi/kitty.rs */) -> i32
pub extern "C" fn vexart_kitty_shm_is_consumed(handle: u64) -> i32
pub extern "C" fn vexart_kitty_shm_is_drained() -> i32
pub extern "C" fn vexart_kitty_shm_cleanup_all() -> i32
pub extern "C" fn vexart_kitty_delete_placeholder(ctx: u64, image_id: u32) -> i32
```

### 5.7 Native Retained Layer Registry (5 Functions)
```rust
pub unsafe extern "C" fn vexart_layer_upsert(ctx: u64, key_ptr: *const u8, key_len: u32, desc_ptr: *const u8, desc_len: u32, out_ptr: *mut u8) -> i32
pub unsafe extern "C" fn vexart_layer_reuse(ctx: u64, layer_handle: u64, frame: u64, out_image_id: *mut u32) -> i32
pub unsafe extern "C" fn vexart_layer_remove(ctx: u64, layer_handle: u64, out_image_id: *mut u32) -> i32
pub extern "C" fn vexart_layer_clear(ctx: u64) -> i32
pub unsafe extern "C" fn vexart_layer_present_dirty(ctx: u64, layer_handle: u64, frame: u64, out_image_id: *mut u32) -> i32
```

### 5.8 GPU Resource Manager & Image Assets (5 Functions)
```rust
pub unsafe extern "C" fn vexart_resource_get_stats(ctx: u64, buf_ptr: *mut u8, buf_len: u32, stats_out: *mut u32) -> i32
pub extern "C" fn vexart_resource_set_budget(ctx: u64, budget_mb: u32) -> i32
pub unsafe extern "C" fn vexart_image_asset_register(current_frame: u64, key_ptr: *const u8, key_len: u32, rgba_ptr: *const u8, rgba_len: u32, meta_ptr: *const u8, out_handle: *mut u64) -> i32
pub extern "C" fn vexart_image_asset_touch(current_frame: u64, handle: u64) -> i32
pub extern "C" fn vexart_image_asset_release(handle: u64) -> i32
```

### 5.9 Error Diagnostics (2 Functions)
```rust
pub extern "C" fn vexart_get_last_error_length() -> u32
pub extern "C" fn vexart_copy_last_error(dst: *mut u8, cap: u32) -> u32
```

### 5.10 Partial Emission (4 Functions)
```rust
pub unsafe extern "C" fn vexart_composite_recompose(ctx: u64, target: u64, items: *const u8, count: u32, rects: *const u32, rect_count: u32, out_kind: *mut u32) -> i32
pub extern "C" fn vexart_kitty_set_partial_emit(ctx: u64, flags: u32, max_rects: u32, max_area_percent: u32) -> i32
pub unsafe extern "C" fn vexart_kitty_partial_observe_input(ctx: u64, bytes: *const u8, len: u32) -> i32
pub extern "C" fn vexart_kitty_partial_status(ctx: u64) -> i32
```
See section 6.5. These are additive: the 51 exports above are unchanged.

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
- Control code: `\x1b_Ga=T,f=32,s={w},v={h},t=s;{base64_shm_name}\x1b\\`.
- The terminal reads pixels directly from RAM via kernel zero-copy.
- **Panic Cleanup**: Registers a global emergency unwinding hook that invokes `cleanup_all()` on the ring buffer to unlink all active shared memory segments upon unexpected crashes.

### 6.3 Tmux Unicode Placeholder Transport & Double-Buffering
Enables full-resolution graphics inside tmux 3.4+:
1. **DCS Passthrough**: Graphics control APCs are wrapped inside tmux device control strings: `\x1bPtmux;\x1b\x1b_G...;\x1b\x1b\\\x1b\\`.
2. **Double-Buffering (`a=f` / `a=a`)**: Frame image buffers are preloaded with `a=f` (frame upload) and committed synchronously via placement actions (`a=a`), eliminating display flicker during redraws.
3. **Placeholder Grid**: The visible viewport is emitted as a grid of Unicode private-use characters (`U+10EEEE`), each tagged with combining diacritics encoding image ID, cell row, and cell column.
4. **Retention**: Tmux natively stores and scrolls the Unicode text grid while the outer Kitty terminal overlays the GPU graphic at the exact placeholder coordinates.

### 6.5 Partial (dirty-region) emission — default on, probe-gated

**Status.** On by default (owner decision, 2026-12-09) for everything that reads its configuration from the
environment: the TypeScript engine (through `libvexart`, whose contexts are built from `ContextConfig::from_env()`),
`AppConfig::from_env()` / `build_app` in the Rust frontend. It is used while the damaged area is at most 50 % of the
target; above that the frame goes out whole. `VEXART_PARTIAL_EMIT=0` (`false`, `off`) opts out and the emission is then
byte-identical to the whole-frame path described above. It was validated by the owner on Ghostty 1.4.0 (probe
`a=f SUPPORTED`, visual check, the Rust showcase) and against a protocol stand-in (`scripts/terminal-standin.ts`). It has
NOT been tested on Kitty or WezTerm: what protects them is the runtime capability probe (no answer: whole frames, for
the session) and the rejection fallback (an error reply to a patch: whole frames for the session, and the terminal's image is repaired by a whole frame). It is never armed inside tmux.

> **WARNING: the capability probe is NOT an end-to-end check.** The probe edits a scratch image that is
> never displayed. A terminal can answer `OK` and still fail to repaint a *displayed* image after an
> in-place edit, and the mode would then be armed with a frozen or stale screen. No program can see what
> the terminal draws; only a person can. On a terminal that has not been looked at, run
> `bun --conditions=browser scripts/partial-visual-check.tsx` there and compare it with `--mode=full`; if it misbehaves,
> `VEXART_PARTIAL_EMIT=0` is the way out.

**What it does.** Instead of reading back and transmitting the whole final frame, the engine keeps the final
target between frames, recomposes only the damaged rectangles (scissored, after resetting them to transparent),
reads back only that region and sends it as Kitty animation-frame edits (`a=f,r=1,x,y,s,v,X=1,q=1`) of the
root frame of the already-displayed image. The terminal-side image after every frame must equal what a full
frame would have shown, byte for byte.

**Design choice: edit in place, not ping-pong.** The spec's `a=f` with `r=1` edits the root frame in place, and
Ghostty applies it as a rectangle copy into the stored image. A ping-pong scheme (two frames, edit the hidden
one, switch with `a=a`) needs a second full-size frame in the terminal and must re-send the previous frame's damage to keep
both in step; the edited rectangles already are the minimum data. In-place edits are tear-free enough because
every edit batch is bracketed by synchronized updates (`CSI ? 2026 h/l`) where the terminal supports them; a terminal
without 2026 shows the rectangles in order, each internally consistent.

**Enabling and opting out.** One parsing rule, applied by `PartialEmit::from_env` (Rust: `ContextConfig::from_env`,
`AppConfig::from_env`, the framework's `build_app`) and by `partialEmitMode` in `packages/engine/src/ffi/partial-emit.ts`
(the TypeScript shim): unset, empty, `1`, `true`, `on` (and any value not listed here), in any case, mean ON with the probe;
`0`, `false`, `off` mean OFF; `force` means ON without the probe (only where edits are known to work).
- `ContextConfig::default()` and `AppConfig::default()` are pure and leave the mode OFF, deliberately: they are what
  headless tests and embedders with an `Output::Writer`/`Output::Discard` sink use, which have no terminal to answer
  the probe and must not be sent probe bytes or change behaviour behind their backs. `from_env()` is what an
  application that presents to a real terminal calls. An embedder opts in with
  `ContextConfig { partial_emit: Some(PartialEmit::default()), .. }` or `Context::set_partial_emit`.
- TypeScript: `setPartialEmit(ctx, { enabled })` from `packages/engine/src/ffi/partial-emit.ts` (internal) overrides the environment.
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
repaint, including across transitions between the two paths. The TypeScript compositor has no scene target (the final target is composed
from the retained layer targets either way), so a whole recomposition there is the same work as the ordinary path; it recomposes by damage only once
the mode is armed.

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
bun --conditions=browser scripts/kitty-animation-probe.ts   # protocol probe
bun --conditions=browser run scripts/frame-breakdown.tsx --consumer=auto --transport=shm --scenarios=dirty-region,text-heavy,dashboard-animated   # auto = the real terminal you run it in
bun --conditions=browser scripts/partial-equivalence.tsx --transport=shm   # stand-in equivalence (no terminal needed)
bun --conditions=browser scripts/partial-visual-check.tsx --mode=partial   # LOOK at it: moving box, counter, hover; legend says what correct/frozen/stale look like
bun --conditions=browser scripts/partial-visual-check.tsx --mode=full      # the reference (VEXART_PARTIAL_EMIT=0)
cargo run --release -p vexart-rs --example showcase                       # the Rust frontend, default mode
```
Look for tearing, frozen output or stale rectangles while the scene animates, and compare against `VEXART_PARTIAL_EMIT=0`.
The script prints the mode's status on exit. Run it directly in the terminal (not through tmux, which is never patched).

---

## 7. Unified Resource Management & MSDF Atlas Engine

### 7.1 Unified `ResourceManager`
Native GPU assets are monitored under a global memory cap in `native/libvexart/src/resource/mod.rs`:
- **Default Budget**: **512 MB** (`DEFAULT_BUDGET_BYTES = 512 * 1024 * 1024`), configurable via `vexart_resource_set_budget` (enforced minimum: 32 MB).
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
