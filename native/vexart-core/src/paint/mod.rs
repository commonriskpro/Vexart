// native/vexart-core/src/paint/mod.rs
// PaintContext with real dispatch: parses graph buffer, batches instances by cmd_kind,
// uploads vertex buffers, submits render passes. Per design §8, §17.6, task 5a.16.

pub(crate) mod context;
pub(crate) mod instances;
pub(crate) mod pipeline_cache;
pub(crate) mod pipelines;

use std::collections::HashMap;
use std::time::Instant;

use wgpu::util::DeviceExt;

use crate::error::{Error, Result};
use crate::types::FrameStats;

/// 2MB base vertex buffer capacity to accommodate a full 4K terminal grid without reallocating.
pub(crate) const BASE_VERTEX_BUFFER_CAPACITY: usize = 2 * 1024 * 1024;
/// Number of consecutive idle frames before decayed buffer returns to base capacity.
pub(crate) const VERTEX_BUFFER_COOLDOWN_FRAMES: u32 = 120;
/// Byte alignment requirement for vertex buffer slices.
pub(crate) const VERTEX_BUFFER_ALIGNMENT: usize = 16;
/// In-stream hardware scissor command (kind 21). Payload: x, y, w, h: u32 (16 bytes).
pub(crate) const CMD_SCISSOR_SET: u16 = 21;

/// What one `PaintContext::dispatch` produced.
#[derive(Debug, Clone, Copy, Default)]
pub struct Dispatch {
    pub stats: FrameStats,
    /// The graph buffer ended before `cmd_count` commands: the commands that were
    /// complete were drawn, the rest skipped. Not an error, but worth reporting.
    pub truncated: bool,
}

/// A batch of instances prepared for drawing in a single render pass.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PreparedBatch {
    pub(crate) kind: u16,
    pub(crate) instance_count: u32,
    pub(crate) staging_offset: usize,
    pub(crate) bytes_len: usize,
}

/// Holds a GPU texture + view + bind group for one uploaded image.
pub(crate) struct ImageRecord {
    pub(crate) texture: wgpu::Texture,
    pub(crate) view: wgpu::TextureView,
    pub(crate) bind_group: wgpu::BindGroup,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) references: u32,
}

impl ImageRecord {
    pub(crate) fn size_bytes(&self) -> u64 {
        (self.width as u64) * (self.height as u64) * 4
    }
}

/// Owns the WGPU rendering context, all render pipelines, image registry, and target registry.
///
/// Fields are declared in drop order, and `Drop` stops the pipeline warm-up thread before
/// anything else is released: so the thread is joined first, every texture, image, atlas,
/// pool and buffer goes next, and the device, queue and pipelines (`wgpu`) go last.
pub(crate) struct PaintContext {
    /// Image registry: handle → ImageRecord. Key is monotonically-increasing u64.
    pub(crate) images: HashMap<u64, ImageRecord>,
    /// Target registry: handle → TargetRecord. Embeds registry per design decision
    /// "Target registry lives inside the paint context".
    pub(crate) targets: crate::composite::target::TargetRegistry,
    /// Pooled GPU textures for offscreen targets and intermediate effect passes.
    pub(crate) texture_pool: crate::composite::pool::TexturePool,
    /// MSDF atlas registry: font_id (1-15) → AtlasRecord (GPU texture + metrics).
    /// Phase 2b Slice 4 addition per REQ-2B-202.
    pub(crate) atlases: crate::text::atlas::AtlasRegistry,
    /// Default 64×64 offscreen target for dispatch when target=0 is passed.
    pub(crate) target_texture: wgpu::Texture,
    pub(crate) target_view: wgpu::TextureView,
    /// Fallback bind group for texture-sampling pipelines (backdrop_blur, backdrop_filter,
    /// image_mask, glyph) when no explicit source image is provided. A 1×1 transparent RGBA texture.
    pub(crate) fallback_bind_group: wgpu::BindGroup,
    /// Persistent vertex buffer for instance data, avoiding per-batch GPU allocation thrashing.
    pub(crate) vertex_buffer: wgpu::Buffer,
    /// Current capacity in bytes of `vertex_buffer`.
    pub(crate) vertex_buffer_capacity: usize,
    /// Bump allocation offset within `vertex_buffer` for the active frame/layer.
    pub(crate) vertex_buffer_offset: usize,
    /// Idle frame counter for cooldown decay back to BASE_VERTEX_BUFFER_CAPACITY.
    pub(crate) vertex_buffer_idle_frames: u32,
    /// Peak bytes requested during the current frame.
    pub(crate) vertex_buffer_peak_frame_bytes: usize,
    /// CPU-side staging buffer for packing instance data prior to GPU upload.
    pub(crate) staging_buffer: Vec<u8>,
    /// Pooled batch list for dispatching render commands without per-dispatch heap allocation.
    pub(crate) prepared_batches: Vec<PreparedBatch>,
    /// Pooled GPU buffers for regional readback, eliminating per-frame buffer allocations.
    #[cfg(test)]
    pub(crate) regional_pool: Option<crate::composite::readback::RegionalReadbackPool>,
    /// Presentation frame counter: the clock of the texture pool's TTL. Starts at 1 and
    /// advances once per presented frame (`advance_presentation_frame`).
    pub(crate) frame: u64,
    /// Next image handle. Monotonic and shared by every producer of images (upload,
    /// region copy, filter and mask outputs); never reused within a context.
    next_image_handle: u64,
    /// Device, queue and pipelines. Declared last so it is dropped last.
    pub(crate) wgpu: context::WgpuContext,
}

impl Drop for PaintContext {
    fn drop(&mut self) {
        // Quiesce the one background thread that uses the device before anything is freed.
        self.wgpu.pipelines.stop_warmup();
    }
}

impl Default for PaintContext {
    fn default() -> Self {
        Self::new()
    }
}

impl PaintContext {
    pub(crate) fn new() -> Self {
        Self::try_new().unwrap_or_else(|error| panic!("{error}"))
    }

    /// Fallible constructor: a missing GPU is an `Error::GpuInit`, not a panic.
    pub(crate) fn try_new() -> crate::error::Result<Self> {
        Ok(Self::from_wgpu(context::WgpuContext::try_new()?))
    }

    /// Allocate the next image handle.
    pub(crate) fn alloc_image_handle(&mut self) -> u64 {
        let handle = self.next_image_handle;
        self.next_image_handle += 1;
        handle
    }

    /// Upload `rgba` as a new GPU image under `handle`. Returns false (and registers nothing)
    /// when the size is zero, beyond the device limit, or `rgba` is too short.
    pub(crate) fn upload_image_record(
        &mut self,
        handle: u64,
        rgba: &[u8],
        width: u32,
        height: u32,
    ) -> bool {
        let max_dim = self.wgpu.device.limits().max_texture_dimension_2d;
        if width == 0 || height == 0 || width > max_dim || height > max_dim {
            return false;
        }
        let expected_bytes = match (width as usize).checked_mul(height as usize).and_then(|px| px.checked_mul(4)) {
            Some(b) => b,
            None => return false,
        };
        if rgba.len() < expected_bytes {
            return false;
        }
        let wgpu_ctx = &self.wgpu;
        let texture = wgpu_ctx.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("vexart-image"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });

        wgpu_ctx.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );

        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let sampler = wgpu_ctx.device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("vexart-image-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });
        let bind_group = wgpu_ctx
            .device
            .create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("vexart-image-bind-group"),
                layout: &wgpu_ctx.image_bind_group_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&sampler),
                    },
                ],
            });
        let _ = sampler;
        self.images.insert(
            handle,
            ImageRecord {
                texture,
                view,
                bind_group,
                width,
                height,
                references: 1,
            },
        );
        true
    }

    /// The next handle `alloc_image_handle` will return.
    pub(crate) fn next_image_handle(&self) -> u64 {
        self.next_image_handle
    }

    /// Continue an earlier context's handle sequence: handles stay unique across a
    /// reset, so a handle a caller kept from before can never alias a new image.
    pub(crate) fn set_next_image_handle(&mut self, next: u64) {
        self.next_image_handle = self.next_image_handle.max(next);
    }

    /// One frame was presented: advance the texture pool's clock and retire textures
    /// unused for longer than its TTL.
    pub(crate) fn advance_presentation_frame(&mut self) {
        let presented = self.frame;
        self.frame += 1;
        self.texture_pool.trim_unused(presented);
    }

    fn from_wgpu(wgpu: context::WgpuContext) -> Self {

        // Create a minimal 64×64 offscreen target for smoke-test dispatch.
        let target_texture = wgpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("vexart-default-target"),
            size: wgpu::Extent3d {
                width: 64,
                height: 64,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let target_view = target_texture.create_view(&wgpu::TextureViewDescriptor::default());

        // Create 1×1 transparent fallback texture + bind group for texture-sampling pipelines.
        let fallback_texture = wgpu.device.create_texture_with_data(
            &wgpu.queue,
            &wgpu::TextureDescriptor {
                label: Some("vexart-fallback-texture"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &[0u8, 0, 0, 0], // transparent black 1×1
        );
        let fallback_view = fallback_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let fallback_sampler = wgpu.device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("vexart-fallback-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });
        let fallback_bind_group = wgpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vexart-fallback-bind-group"),
            layout: &wgpu.image_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&fallback_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&fallback_sampler),
                },
            ],
        });

        let vertex_buffer = wgpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vexart-persistent-vertex-buffer"),
            size: BASE_VERTEX_BUFFER_CAPACITY as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        #[cfg(test)]
        let regional_pool = Some(crate::composite::readback::RegionalReadbackPool::new(
            &wgpu.device,
            crate::composite::readback::RegionalReadbackPool::DEFAULT_CAPACITY_BYTES,
        ));

        Self {
            wgpu,
            images: HashMap::new(),
            targets: crate::composite::target::TargetRegistry::new(),
            texture_pool: crate::composite::pool::TexturePool::new(),
            atlases: crate::text::atlas::AtlasRegistry::new(),
            target_texture,
            target_view,
            fallback_bind_group,
            vertex_buffer,
            vertex_buffer_capacity: BASE_VERTEX_BUFFER_CAPACITY,
            vertex_buffer_offset: 0,
            vertex_buffer_idle_frames: 0,
            vertex_buffer_peak_frame_bytes: 0,
            staging_buffer: Vec::new(),
            prepared_batches: Vec::new(),
            #[cfg(test)]
            regional_pool,
            frame: 1,
            next_image_handle: 1,
        }
    }

    /// Ensure regional readback pool is allocated and return a mutable reference.
    #[cfg(test)]
    pub(crate) fn ensure_regional_pool(&mut self) -> &mut crate::composite::readback::RegionalReadbackPool {
        if self.regional_pool.is_none() {
            self.regional_pool = Some(crate::composite::readback::RegionalReadbackPool::new(
                &self.wgpu.device,
                crate::composite::readback::RegionalReadbackPool::DEFAULT_CAPACITY_BYTES,
            ));
        }
        self.regional_pool.as_mut().unwrap()
    }

    /// Allocate space in the persistent vertex buffer, aligning to 16 bytes.
    /// Tracks peak frame bytes and dynamically doubles capacity if needed.
    pub(crate) fn alloc_vertex_space(&mut self, required_bytes: usize) -> usize {
        let aligned_offset = (self.vertex_buffer_offset + (VERTEX_BUFFER_ALIGNMENT - 1))
            & !(VERTEX_BUFFER_ALIGNMENT - 1);
        let needed = aligned_offset.saturating_add(required_bytes);
        if needed > self.vertex_buffer_peak_frame_bytes {
            self.vertex_buffer_peak_frame_bytes = needed;
        }
        if needed > self.vertex_buffer_capacity {
            self.targets.finish_active_passes();
            let mut new_capacity = self.vertex_buffer_capacity.max(BASE_VERTEX_BUFFER_CAPACITY);
            while new_capacity < needed {
                new_capacity = match new_capacity.checked_mul(2) {
                    Some(c) => c,
                    None => {
                        new_capacity = usize::MAX;
                        break;
                    }
                };
            }
            self.vertex_buffer = self.wgpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("vexart-persistent-vertex-buffer"),
                size: new_capacity as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.vertex_buffer_capacity = new_capacity;
            self.vertex_buffer_idle_frames = 0;
        }
        self.vertex_buffer_offset = needed;
        aligned_offset
    }

    /// Reset offset and handle hysteresis cooldown decay back to base capacity.
    pub(crate) fn on_frame_complete(&mut self) {
        // A nested target may submit before its parent. The parent's encoder
        // still references this buffer, so its ranges cannot be reused yet.
        if self.targets.has_active_layers() {
            return;
        }
        self.vertex_buffer_offset = 0;
        if self.vertex_buffer_capacity > BASE_VERTEX_BUFFER_CAPACITY {
            if self.vertex_buffer_peak_frame_bytes <= BASE_VERTEX_BUFFER_CAPACITY {
                self.vertex_buffer_idle_frames += 1;
                if self.vertex_buffer_idle_frames >= VERTEX_BUFFER_COOLDOWN_FRAMES {
                    self.vertex_buffer = self.wgpu.device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("vexart-persistent-vertex-buffer"),
                        size: BASE_VERTEX_BUFFER_CAPACITY as u64,
                        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    });
                    self.vertex_buffer_capacity = BASE_VERTEX_BUFFER_CAPACITY;
                    self.vertex_buffer_idle_frames = 0;
                }
            } else {
                self.vertex_buffer_idle_frames = 0;
            }
        }
        self.vertex_buffer_peak_frame_bytes = 0;
    }

    /// Parse the graph buffer per design §8 and dispatch render commands.
    /// cmd_kind allocation (§17.6, as deployed across Slice 5a + 5b):
    ///   Slice 5a (ported pipelines):
    ///     0=rect, 1=shape_rect, 2=shape_rect_corners, 3=circle, 4=polygon,
    ///     5=bezier, 6=glow, 7=nebula, 8=starfield, 9=image, 10=image_transform,
    ///     11=reserved (glyph, DEC-011 — skipped), 12=gradient_linear, 13=gradient_radial
    ///   Slice 5b (NEW GPU pipelines, DEC-012):
    ///     14=gradient_conic, 15=backdrop_blur, 16=backdrop_filter, 17=image_mask
    ///   Phase 2b Slice 4:
    ///     18=glyph (MSDF text, REQ-2B-203/204)
    ///   Phase 2b Slice 5:
    ///     19=self_filter (REQ-2B-402/403/404)
    ///   Phase 4+:
    ///     20=shadow (analytic box-shadow)
    ///     21 = in-stream scissor, 22 = shape_rect with clip-chain emulation
///   23..=31 reserved for future pipelines (blend, gradient_stroke, etc.)
    ///
    /// Phase 2b: `target` is resolved from the TargetRegistry.
    /// If target=0, falls back to the PaintContext default offscreen texture.
    pub(crate) fn dispatch(&mut self, target: u64, graph: &[u8]) -> Result<Dispatch> {
        let t_start = Instant::now();

        if graph.is_empty() {
            return Ok(Dispatch::default());
        }

        // Step 1: Parse §8 GraphHeader.
        let header = match crate::wire::parse_header(graph) {
            Ok(h) => h,
            Err(reason) => return Err(Error::invalid(format!("paint_dispatch: {reason}"))),
        };

        if header.cmd_count == 0 {
            return Ok(Dispatch::default());
        }

        // Step 2: Iterate commands and stage into staging_buffer.
        // Per-command prefix (8 bytes): u16 cmd_kind | u16 flags | u32 payload_bytes
        let mut offset = 16usize; // skip header
        let body_end = 16 + header.payload_bytes as usize;

        self.staging_buffer.clear();
        self.prepared_batches.clear();

        let mut truncated = false;
        for _ in 0..header.cmd_count {
            if offset + 8 > graph.len() {
                truncated = true;
                break;
            }
            let cmd_kind = u16::from_le_bytes([graph[offset], graph[offset + 1]]);
            let payload_bytes = u32::from_le_bytes([
                graph[offset + 4],
                graph[offset + 5],
                graph[offset + 6],
                graph[offset + 7],
            ]) as usize;
            offset += 8;

            if cmd_kind == 9 || cmd_kind == 10 {
                return Err(Error::invalid(
                    "paint_dispatch: image commands (kinds 9, 10) are prohibited in geometry paint graph; use composite image layers (vexart_composite_render_image_layer)",
                ));
            }

            let payload_end = offset + payload_bytes;
            if payload_end > graph.len() || payload_end > body_end {
                truncated = true;
                break;
            }
            let payload = &graph[offset..payload_end];
            offset = payload_end;

            // cmd_kind 11 is the legacy glyph slot (unused); 22+ are future — silently skip.
            if cmd_kind == 11 || cmd_kind > 22 {
                continue;
            }
            if payload.is_empty() {
                continue;
            }
            let instance_stride = instance_stride_for_kind(cmd_kind);
            if instance_stride == 0 {
                continue;
            }
            let instance_count = (payload.len() / instance_stride) as u32;
            if instance_count == 0 {
                continue;
            }

            // Align staging buffer to 16 bytes for each batch
            let unaligned = self.staging_buffer.len();
            let aligned = (unaligned + (VERTEX_BUFFER_ALIGNMENT - 1)) & !(VERTEX_BUFFER_ALIGNMENT - 1);
            if aligned > unaligned {
                self.staging_buffer.resize(aligned, 0);
            }
            let staging_offset = self.staging_buffer.len();
            self.staging_buffer.extend_from_slice(payload);
            self.prepared_batches.push(PreparedBatch {
                kind: cmd_kind,
                instance_count,
                staging_offset,
                bytes_len: payload.len(),
            });
        }

        if self.prepared_batches.is_empty() {
            return Ok(Dispatch {
                stats: FrameStats::default(),
                truncated,
            });
        }

        // Step 3: Resolve the render target view.
        // SAFETY: We extract raw pointers to fields inside `self` to work around Rust's
        // split-borrow limitation. All raw pointers remain valid for the duration of this
        // function — the pointed-to values are owned by `self` which outlives the block.
        // Bun FFI is single-threaded; no concurrent mutation occurs.
        let (render_view_ptr, use_active_encoder, target_dims, target_scissor): (
            *const wgpu::TextureView,
            bool,
            (u32, u32),
            Option<[u32; 4]>,
        ) = if target != 0 {
            if let Some(rec) = self.targets.get(target) {
                let has_layer = rec.active_layer.is_some();
                let scissor = rec
                    .active_layer
                    .as_ref()
                    .and_then(|l| l.scissor)
                    .or(rec.scissor);
                (
                    &rec.view as *const wgpu::TextureView,
                    has_layer,
                    (rec.width, rec.height),
                    scissor,
                )
            } else {
                (
                    &self.target_view as *const wgpu::TextureView,
                    false,
                    (self.target_texture.width(), self.target_texture.height()),
                    None,
                )
            }
        } else {
            (
                &self.target_view as *const wgpu::TextureView,
                false,
                (self.target_texture.width(), self.target_texture.height()),
                None,
            )
        };

        let t_gpu_start = Instant::now();

        // Step 4: Allocate vertex space & upload staging buffer in a single copy
        let base_offset = self.alloc_vertex_space(self.staging_buffer.len());
        self.wgpu.queue.write_buffer(
            &self.vertex_buffer,
            base_offset as u64,
            &self.staging_buffer,
        );

        // Step 5: Execute with a single render pass and pipeline switching
        if use_active_encoder {
            let rec_ptr: *mut crate::composite::target::TargetRecord =
                match self.targets.get_mut(target) {
                    Some(r) => r as *mut _,
                    None => return Err(Error::InvalidHandle),
                };

            let view_ref: &wgpu::TextureView = unsafe { &(*rec_ptr).view };
            let layer: &mut crate::composite::target::ActiveLayerRecord =
                match unsafe { (*rec_ptr).active_layer.as_mut() } {
                    Some(l) => l,
                    None => return Err(Error::invalid("paint_dispatch: target has no active layer")),
                };

            if layer.pass.is_none() {
                let load_op = if layer.first_pass {
                    layer.first_pass = false;
                    if layer.first_load_mode == 0 {
                        let c = layer.clear_rgba;
                        wgpu::LoadOp::Clear(wgpu::Color {
                            r: ((c >> 24) & 0xff) as f64 / 255.0,
                            g: ((c >> 16) & 0xff) as f64 / 255.0,
                            b: ((c >> 8) & 0xff) as f64 / 255.0,
                            a: (c & 0xff) as f64 / 255.0,
                        })
                    } else {
                        wgpu::LoadOp::Load
                    }
                } else {
                    wgpu::LoadOp::Load
                };

                let raw_pass = layer
                    .encoder
                    .begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("vexart-layer-render-pass"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: view_ref,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: load_op,
                                store: wgpu::StoreOp::Store,
                            },
                            depth_slice: None,
                        })],
                        depth_stencil_attachment: None,
                        timestamp_writes: None,
                        occlusion_query_set: None,
                        multiview_mask: None,
                    });
                layer.pass = Some(raw_pass.forget_lifetime());
            }

            let pass = layer.pass.as_mut().unwrap();

            let mut current_can_draw = match resolve_scissor(None, target_scissor, target_dims.0, target_dims.1) {
                Some([sx, sy, sw, sh]) => {
                    pass.set_scissor_rect(sx, sy, sw, sh);
                    true
                }
                None => false,
            };

            let mut active_kind: Option<u16> = None;
            for b in &self.prepared_batches {
                if b.kind == CMD_SCISSOR_SET {
                    for i in 0..b.instance_count {
                        let off = b.staging_offset + (i as usize * 16);
                        let sx = u32::from_le_bytes(self.staging_buffer[off..off + 4].try_into().unwrap());
                        let sy = u32::from_le_bytes(self.staging_buffer[off + 4..off + 8].try_into().unwrap());
                        let sw = u32::from_le_bytes(self.staging_buffer[off + 8..off + 12].try_into().unwrap());
                        let sh = u32::from_le_bytes(self.staging_buffer[off + 12..off + 16].try_into().unwrap());
                        match resolve_scissor(Some([sx, sy, sw, sh]), target_scissor, target_dims.0, target_dims.1) {
                            Some([rx, ry, rw, rh]) => {
                                pass.set_scissor_rect(rx, ry, rw, rh);
                                current_can_draw = true;
                            }
                            None => {
                                current_can_draw = false;
                            }
                        }
                    }
                    continue;
                }

                if !current_can_draw {
                    continue;
                }

                if active_kind != Some(b.kind) {
                    let pipeline = pipeline_for_kind(b.kind, &self.wgpu.pipelines);
                    pass.set_pipeline(pipeline);
                    if needs_fallback_bind_group(b.kind) {
                        pass.set_bind_group(0, &self.fallback_bind_group, &[]);
                    }
                    active_kind = Some(b.kind);
                }
                let start = (base_offset + b.staging_offset) as u64;
                let end = start + b.bytes_len as u64;
                pass.set_vertex_buffer(0, self.vertex_buffer.slice(start..end));
                pass.draw(0..6, 0..b.instance_count);
            }

            // Restore scissor baseline at end of dispatch
            if let Some([sx, sy, sw, sh]) = resolve_scissor(None, target_scissor, target_dims.0, target_dims.1) {
                pass.set_scissor_rect(sx, sy, sw, sh);
            }
            // Do NOT drop the pass! It stays open for subsequent dispatches.
            // Do NOT submit or complete frame here — happens in target_end_layer.
        } else {
            let render_view: &wgpu::TextureView = unsafe { &*render_view_ptr };
            let mut encoder =
                self.wgpu
                    .device
                    .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                        label: Some("vexart-frame-encoder"),
                    });

            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("vexart-render-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: render_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });

            let mut current_can_draw = match resolve_scissor(None, target_scissor, target_dims.0, target_dims.1) {
                Some([sx, sy, sw, sh]) => {
                    pass.set_scissor_rect(sx, sy, sw, sh);
                    true
                }
                None => false,
            };

            let mut active_kind: Option<u16> = None;
            for b in &self.prepared_batches {
                if b.kind == CMD_SCISSOR_SET {
                    for i in 0..b.instance_count {
                        let off = b.staging_offset + (i as usize * 16);
                        let sx = u32::from_le_bytes(self.staging_buffer[off..off + 4].try_into().unwrap());
                        let sy = u32::from_le_bytes(self.staging_buffer[off + 4..off + 8].try_into().unwrap());
                        let sw = u32::from_le_bytes(self.staging_buffer[off + 8..off + 12].try_into().unwrap());
                        let sh = u32::from_le_bytes(self.staging_buffer[off + 12..off + 16].try_into().unwrap());
                        match resolve_scissor(Some([sx, sy, sw, sh]), target_scissor, target_dims.0, target_dims.1) {
                            Some([rx, ry, rw, rh]) => {
                                pass.set_scissor_rect(rx, ry, rw, rh);
                                current_can_draw = true;
                            }
                            None => {
                                current_can_draw = false;
                            }
                        }
                    }
                    continue;
                }

                if !current_can_draw {
                    continue;
                }

                if active_kind != Some(b.kind) {
                    let pipeline = pipeline_for_kind(b.kind, &self.wgpu.pipelines);
                    pass.set_pipeline(pipeline);
                    if needs_fallback_bind_group(b.kind) {
                        pass.set_bind_group(0, &self.fallback_bind_group, &[]);
                    }
                    active_kind = Some(b.kind);
                }
                let start = (base_offset + b.staging_offset) as u64;
                let end = start + b.bytes_len as u64;
                pass.set_vertex_buffer(0, self.vertex_buffer.slice(start..end));
                pass.draw(0..6, 0..b.instance_count);
            }
            drop(pass);

            let cmd = encoder.finish();
            self.wgpu.queue.submit(std::iter::once(cmd));
            self.on_frame_complete();
        }

        let gpu_us = t_gpu_start.elapsed().as_micros() as u64;
        let cpu_us = t_start.elapsed().as_micros() as u64;

        // Step 6: Report stats.
        let total_prims: u32 = self
            .prepared_batches
            .iter()
            .filter(|b| b.kind != CMD_SCISSOR_SET)
            .map(|b| b.instance_count)
            .sum();
        let draw_calls: u32 = self
            .prepared_batches
            .iter()
            .filter(|b| b.kind != CMD_SCISSOR_SET)
            .count() as u32;
        Ok(Dispatch {
            stats: FrameStats {
                draw_calls,
                primitives: total_prims,
                gpu_time_us: gpu_us,
                cpu_time_us: cpu_us,
            },
            truncated,
        })
    }
}

/// Resolve in-stream scissor rectangle against target baseline scissor and target dimensions.
/// Returns None if the scissor rectangle has zero area or is completely out of bounds.
fn resolve_scissor(
    cmd_scissor: Option<[u32; 4]>,
    target_scissor: Option<[u32; 4]>,
    target_w: u32,
    target_h: u32,
) -> Option<[u32; 4]> {
    let base = if let Some(ts) = target_scissor {
        crate::composite::target::clamp_scissor(ts, target_w, target_h)?
    } else {
        if target_w == 0 || target_h == 0 {
            return None;
        }
        [0, 0, target_w, target_h]
    };

    if let Some([cx, cy, cw, ch]) = cmd_scissor {
        if cw == 0 && ch == 0 {
            Some(base)
        } else {
            let [bx, by, bw, bh] = base;
            let left = cx.max(bx);
            let top = cy.max(by);
            let right = (cx.saturating_add(cw)).min(bx.saturating_add(bw)).min(target_w);
            let bottom = (cy.saturating_add(ch)).min(by.saturating_add(bh)).min(target_h);
            if right <= left || bottom <= top {
                None
            } else {
                Some([left, top, right - left, bottom - top])
            }
        }
    } else {
        Some(base)
    }
}

/// Helper returning true if the command kind requires the fallback texture bind group.
#[inline]
fn needs_fallback_bind_group(kind: u16) -> bool {
    matches!(kind, 15..=17)
}

/// Return the byte stride of one instance for the given cmd_kind.
/// Returns 0 for unsupported / reserved kinds.
fn instance_stride_for_kind(kind: u16) -> usize {
    use instances::*;
    use std::mem::size_of;
    match kind {
        // Slice 5a — ported pipelines
        0 => size_of::<BridgeRectInstance>(),
        1 => size_of::<BridgeShapeRectInstance>(),
        2 => size_of::<BridgeShapeRectCornersInstance>(),
        3 => size_of::<BridgeCircleInstance>(),
        4 => size_of::<BridgePolygonInstance>(),
        5 => size_of::<BridgeBezierInstance>(),
        6 => size_of::<BridgeGlowInstance>(),
        9 => size_of::<BridgeImageInstance>(),
        10 => size_of::<BridgeImageTransformInstance>(),
        12 => size_of::<BridgeLinearGradientInstance>(),
        13 => size_of::<BridgeRadialGradientInstance>(),
        // Slice 5b — NEW GPU pipelines (DEC-012)
        14 => size_of::<ConicGradientInstance>(),
        15 => size_of::<BackdropBlurInstance>(),
        16 => size_of::<BackdropFilterInstance>(),
        17 => size_of::<ImageMaskInstance>(),
        // Phase 2b Slice 4 — MSDF glyph pipeline
        18 => size_of::<MsdfGlyphInstance>(),
        // Phase 2b Slice 5 — self-filter pipeline
        19 => size_of::<SelfFilterInstance>(),
        // Phase 4+ — analytic box-shadow pipeline
        20 => size_of::<BridgeShadowInstance>(),
        // In-stream scissor command (x, y, w, h: u32)
        21 => 16,
        // shape_rect with clip-chain emulation (same instance layout as kind 1)
        22 => size_of::<BridgeShapeRectInstance>(),
        _ => 0,
    }
}

/// Return a reference to the pipeline for the given cmd_kind.
fn pipeline_for_kind<'a>(
    kind: u16,
    reg: &'a pipelines::PipelineRegistry,
) -> &'a wgpu::RenderPipeline {
    match kind {
        // Slice 5a — ported pipelines
        0 => &reg.shape_rect(),
        1 => &reg.shape_rect(),
        2 => &reg.shape_rect_corners(),
        3 => &reg.circle(),
        4 => &reg.polygon(),
        5 => &reg.bezier(),
        6 => &reg.glow(),
        9 => &reg.image(),
        10 => &reg.image_transform(),
        12 => &reg.gradient_linear(),
        13 => &reg.gradient_radial(),
        // Slice 5b — NEW GPU pipelines (DEC-012)
        14 => &reg.gradient_conic(),
        15 => &reg.backdrop_blur(),
        16 => &reg.backdrop_filter(),
        17 => &reg.image_mask(),
        // Phase 2b Slice 4 — MSDF glyph pipeline
        18 => &reg.glyph(),
        // Phase 4+ — analytic box-shadow pipeline
        20 => &reg.shadow(),
        21 => &reg.shape_rect(),
        22 => &reg.shape_rect_emul(),
        _ => &reg.shape_rect(),
    }
}

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;

#[cfg(all(test, feature = "gpu-tests"))]
#[path = "roundtrip_tests.rs"]
mod roundtrip_tests;
