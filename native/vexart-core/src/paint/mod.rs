// native/vexart-core/src/paint/mod.rs
// PaintContext with real dispatch: parses graph buffer, batches instances by cmd_kind,
// uploads vertex buffers, submits render passes. Per design §8, §17.6, task 5a.16.

pub(crate) mod command;
pub(crate) mod context;
pub(crate) mod instances;
pub(crate) mod pipeline_cache;
pub(crate) mod pipelines;
pub(crate) mod recorder;
mod shapes;
#[cfg(test)]
pub(crate) mod ts_oracle;

use std::collections::HashMap;
use std::time::Instant;

use wgpu::util::DeviceExt;

use crate::error::{Error, Result};

pub use command::{Command, CommandBuffer, DecodeInfo};
pub use recorder::GpuStats;
use crate::composite::target::Frame;
pub use shapes::{Color, CornerRadii, Glow, Gradient, LoadMode, Radii, Rect, Scissor, Shadow, ShapeRect, Size};
use crate::types::FrameStats;

/// 2MB base vertex buffer capacity to accommodate a full 4K terminal grid without reallocating.
pub(crate) const BASE_VERTEX_BUFFER_CAPACITY: usize = 2 * 1024 * 1024;
/// Number of consecutive idle frames before decayed buffer returns to base capacity.
pub(crate) const VERTEX_BUFFER_COOLDOWN_FRAMES: u32 = 120;
/// Byte alignment requirement for vertex buffer slices.
pub(crate) const VERTEX_BUFFER_ALIGNMENT: usize = command::BATCH_ALIGNMENT;
/// In-stream hardware scissor command (kind 21). Payload: x, y, w, h: u32 (16 bytes).
pub(crate) const CMD_SCISSOR_SET: u16 = 21;

/// The frame's upload buffer: vertex ranges for the draws, and the parameter ranges (a uniform and
/// a storage binding) of the readback pass, so the whole frame is uploaded with one write.
fn create_upload_buffer(device: &wgpu::Device, size: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("vexart-persistent-vertex-buffer"),
        size: size as u64,
        usage: wgpu::BufferUsages::VERTEX
            | wgpu::BufferUsages::UNIFORM
            | wgpu::BufferUsages::STORAGE
            | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// What one `PaintContext::dispatch` produced.
#[derive(Debug, Clone, Copy, Default)]
pub struct Dispatch {
    pub stats: FrameStats,
    /// The graph buffer ended before `cmd_count` commands: the commands that were
    /// complete were drawn, the rest skipped. Not an error, but worth reporting.
    pub truncated: bool,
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
    /// The one command encoder of the presentation in progress: every pass of every layer, every
    /// composite, filter, copy and readback pass is recorded here and submitted together by
    /// `submit_recorded`. First, so whatever it holds is released before the resources it names.
    pub(crate) recorder: recorder::FrameRecorder,
    /// Image registry: handle → ImageRecord. Key is monotonically-increasing u64.
    pub(crate) images: HashMap<u64, ImageRecord>,
    /// Target registry: handle → TargetRecord. Embeds registry per design decision
    /// "Target registry lives inside the paint context".
    pub(crate) targets: crate::composite::target::TargetRegistry,
    /// Pooled GPU textures for offscreen targets and intermediate effect passes.
    pub(crate) texture_pool: crate::composite::pool::TexturePool,
    /// Backdrop sets: the filtered images of `Context::capture_backdrops`, until released.
    pub(crate) backdrops: crate::composite::backdrop::BackdropRegistry,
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
    /// CPU side of the frame's upload: what was staged for `vertex_buffer`, at the offsets
    /// `alloc_vertex_space` handed out. Written to the GPU once per submission (`flush_uploads`).
    staged: Vec<u8>,
    /// Bytes of `staged` already queued to the GPU.
    staged_flushed: usize,
    /// Offset alignment of a buffer binding (uniform and storage) on this device.
    binding_alignment: usize,
    /// `queue.submit` calls, `queue.write_buffer` calls and the bytes they carried (`GpuStats`).
    submits: u64,
    uploads: u64,
    upload_bytes: u64,
    /// Command buffer the byte-graph path (`dispatch`) decodes into, kept across calls so
    /// it stops allocating once warm.
    scratch: CommandBuffer,
    /// Grouping and draw-list buffers of `text::dispatch_glyph_instances`, kept across calls.
    pub(crate) glyph_scratch: crate::text::GlyphDispatchScratch,
    /// Pooled GPU buffers for regional readback, eliminating per-frame buffer allocations.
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
            texture_binding_view_dimension: None,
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
        // Nothing recorded outlives the frame it belongs to.
        self.submit_recorded();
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
            texture_binding_view_dimension: None,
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
                texture_binding_view_dimension: None,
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

        let vertex_buffer = create_upload_buffer(&wgpu.device, BASE_VERTEX_BUFFER_CAPACITY);
        let limits = wgpu.device.limits();
        let binding_alignment = (limits.min_uniform_buffer_offset_alignment.max(limits.min_storage_buffer_offset_alignment) as usize)
            .max(VERTEX_BUFFER_ALIGNMENT);

        Self {
            recorder: Default::default(),
            wgpu,
            images: HashMap::new(),
            targets: crate::composite::target::TargetRegistry::new(),
            texture_pool: crate::composite::pool::TexturePool::new(),
            backdrops: Default::default(),
            atlases: crate::text::atlas::AtlasRegistry::new(),
            target_texture,
            target_view,
            fallback_bind_group,
            vertex_buffer,
            vertex_buffer_capacity: BASE_VERTEX_BUFFER_CAPACITY,
            vertex_buffer_offset: 0,
            vertex_buffer_idle_frames: 0,
            vertex_buffer_peak_frame_bytes: 0,
            staged: Vec::new(),
            staged_flushed: 0,
            binding_alignment,
            submits: 0,
            uploads: 0,
            upload_bytes: 0,
            scratch: CommandBuffer::new(),
            glyph_scratch: Default::default(),
            regional_pool: None,
            frame: 1,
            next_image_handle: 1,
        }
    }

    /// The regional readback pool, created on first use for this device's readback path (and
    /// rebuilt if that path changed, which only a test can do).
    pub(crate) fn ensure_regional_pool(&mut self) -> &mut crate::composite::readback::RegionalReadbackPool {
        use crate::composite::readback::RegionalReadbackPool;
        let path = self.wgpu.readback_path;
        if self.regional_pool.as_ref().is_some_and(|pool| pool.path() != path) {
            self.regional_pool = None;
        }
        let device = &self.wgpu.device;
        self.regional_pool
            .get_or_insert_with(|| RegionalReadbackPool::new(device, path, RegionalReadbackPool::DEFAULT_CAPACITY_BYTES))
    }

    /// Release the regional readback pool when it holds more than any live target could ask
    /// of it (a region is at most a whole target), so destroying or replacing the largest
    /// target (a resize) gives the memory back. Called whenever a target goes away.
    pub(crate) fn shrink_regional_pool(&mut self) {
        use crate::composite::readback::RegionalReadbackPool;
        let bound = self.targets.largest_bytes().max(RegionalReadbackPool::DEFAULT_CAPACITY_BYTES);
        if self.regional_pool.as_ref().is_some_and(|pool| pool.capacity_bytes > bound) {
            self.regional_pool = None;
        }
    }

    /// Allocate space in the persistent upload buffer for a vertex range, aligning to 16 bytes.
    /// Tracks peak frame bytes and dynamically doubles capacity if needed.
    pub(crate) fn alloc_vertex_space(&mut self, required_bytes: usize) -> usize {
        self.alloc_upload_space(required_bytes, VERTEX_BUFFER_ALIGNMENT)
    }

    /// Offset alignment of a uniform or storage binding into the upload buffer.
    pub(crate) fn binding_alignment(&self) -> usize {
        self.binding_alignment
    }

    /// Allocate space in the upload buffer for a uniform or storage binding (`binding_alignment`).
    pub(crate) fn alloc_binding_space(&mut self, required_bytes: usize) -> usize {
        self.alloc_upload_space(required_bytes, self.binding_alignment)
    }

    fn alloc_upload_space(&mut self, required_bytes: usize, alignment: usize) -> usize {
        let aligned_offset = (self.vertex_buffer_offset + (alignment - 1)) & !(alignment - 1);
        let needed = aligned_offset.saturating_add(required_bytes);
        if needed > self.vertex_buffer_peak_frame_bytes {
            self.vertex_buffer_peak_frame_bytes = needed;
        }
        if needed > self.vertex_buffer_capacity {
            // What was staged goes to the buffer the recorded passes read it from, then the
            // pass that holds that buffer ends: later ranges live in the new one.
            self.flush_uploads();
            self.recorder.close_pass();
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
            self.vertex_buffer = create_upload_buffer(&self.wgpu.device, new_capacity);
            self.vertex_buffer_capacity = new_capacity;
            self.vertex_buffer_idle_frames = 0;
        }
        self.vertex_buffer_offset = needed;
        aligned_offset
    }

    /// Put `bytes` in the frame's upload at `offset` (a range `alloc_vertex_space` or
    /// `alloc_binding_space` returned). Nothing reaches the GPU until the next submission.
    pub(crate) fn stage_upload(&mut self, offset: usize, bytes: &[u8]) {
        let end = offset + bytes.len();
        if self.staged.len() < end {
            self.staged.resize(end, 0);
        }
        self.staged[offset..end].copy_from_slice(bytes);
    }

    /// Queue what was staged since the last flush to the upload buffer: one `write_buffer`, however
    /// many ranges the frame allocated. Runs before every submission, so the passes it feeds read
    /// the bytes (a write is applied ahead of the commands of the next submit).
    pub(crate) fn flush_uploads(&mut self) {
        let end = self.staged.len().next_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT as usize);
        self.staged.resize(end, 0);
        if end <= self.staged_flushed {
            return;
        }
        let pending = &self.staged[self.staged_flushed..end];
        self.wgpu.queue.write_buffer(&self.vertex_buffer, self.staged_flushed as u64, pending);
        self.uploads += 1;
        self.upload_bytes += pending.len() as u64;
        self.staged_flushed = end;
    }

    /// Submit everything recorded since the last submission, once, with the frame's upload ahead
    /// of it, and start the next frame's ranges from the beginning of the upload buffer. Does
    /// nothing when nothing was recorded.
    pub(crate) fn submit_recorded(&mut self) {
        if let Some(cmd) = self.recorder.finish() {
            self.flush_uploads();
            self.wgpu.queue.submit(std::iter::once(cmd));
            self.submits += 1;
        }
        self.on_frame_complete();
    }

    /// What the context has submitted, recorded and uploaded so far.
    pub(crate) fn gpu_stats(&self) -> GpuStats {
        let (render_passes, compute_passes) = self.recorder.pass_counts();
        GpuStats { submits: self.submits, render_passes, compute_passes, uploads: self.uploads, upload_bytes: self.upload_bytes }
    }

    /// The submission is done with the frame's ranges: reset the offset and decay the buffer back
    /// to base capacity after a long enough run of small frames.
    pub(crate) fn on_frame_complete(&mut self) {
        // A layer still open has not recorded all of its frame: its ranges stay allocated.
        if self.targets.has_active_layers() {
            return;
        }
        self.vertex_buffer_offset = 0;
        self.staged.clear();
        self.staged_flushed = 0;
        if self.vertex_buffer_capacity > BASE_VERTEX_BUFFER_CAPACITY {
            if self.vertex_buffer_peak_frame_bytes <= BASE_VERTEX_BUFFER_CAPACITY {
                self.vertex_buffer_idle_frames += 1;
                if self.vertex_buffer_idle_frames >= VERTEX_BUFFER_COOLDOWN_FRAMES {
                    self.vertex_buffer = create_upload_buffer(&self.wgpu.device, BASE_VERTEX_BUFFER_CAPACITY);
                    self.vertex_buffer_capacity = BASE_VERTEX_BUFFER_CAPACITY;
                    self.vertex_buffer_idle_frames = 0;
                    self.staged.shrink_to(BASE_VERTEX_BUFFER_CAPACITY);
                }
            } else {
                self.vertex_buffer_idle_frames = 0;
            }
        }
        self.vertex_buffer_peak_frame_bytes = 0;
    }

    /// Decode a packed paint graph (`wire` format) into the scratch command buffer and
    /// draw it onto `target`.
    ///
    /// cmd_kind allocation (§17.6, as deployed across Slice 5a + 5b), see `wire::KINDS`:
    ///     0=rect, 1=shape_rect, 2=shape_rect_corners, 3=circle, 4=polygon,
    ///     5=bezier, 6=glow, 7=nebula, 8=starfield, 9=image, 10=image_transform,
    ///     11=reserved (glyph, DEC-011 — skipped), 12=gradient_linear, 13=gradient_radial,
    ///     14=gradient_conic, 15=backdrop_blur, 16=backdrop_filter, 17=image_mask,
    ///     18=glyph (MSDF text), 19=self_filter, 20=shadow (analytic box-shadow),
    ///     21=in-stream scissor, 22=shape_rect with clip-chain emulation;
    ///     23..=31 reserved for future pipelines.
    ///
    /// If target=0 (or unknown), falls back to the PaintContext default offscreen texture.
    pub(crate) fn dispatch(&mut self, target: u64, graph: &[u8]) -> Result<Dispatch> {
        let t_start = Instant::now();
        // The scratch buffer is moved out so `submit` can borrow `self` mutably; its
        // allocations come back with it.
        let mut scratch = std::mem::take(&mut self.scratch);
        let result = scratch.decode(graph).and_then(|info| {
            let mut stats = self.submit(target, &scratch)?;
            if !scratch.is_empty() {
                stats.cpu_time_us = t_start.elapsed().as_micros() as u64;
            }
            Ok(Dispatch { stats, truncated: info.truncated })
        });
        self.scratch = scratch;
        result
    }

    /// Draw a command buffer onto `target`: upload its staged instances to the vertex
    /// buffer and record one render pass (or continue the target's active layer pass).
    pub(crate) fn submit(&mut self, target: u64, commands: &CommandBuffer) -> Result<FrameStats> {
        let t_start = Instant::now();
        if commands.is_empty() {
            return Ok(FrameStats::default());
        }

        // Resolve what the draw needs of its target: where it lands (the whole texture, or the
        // window of a view), whether the layer it draws into is open, and its scissor. A target
        // without an open layer, or the default target, is drawn in a pass of its own that clears
        // first; a view has no pass of its own, so its parent's layer must be open.
        let (has_layer, frame) = match (target != 0).then(|| self.targets.frame(target)).flatten() {
            Some(frame) => {
                let has_layer = self.targets.get(frame.owner).is_some_and(|rec| rec.active_layer.is_some());
                if frame.is_view && !has_layer {
                    return Err(Error::invalid("a view is drawn while its parent has an open layer: the parent has none"));
                }
                (has_layer, frame)
            }
            None => {
                let size = (self.target_texture.width(), self.target_texture.height());
                (false, Frame::whole(0, size))
            }
        };

        if frame.is_view {
            if let Some(batch) = commands.batches().iter().find(|b| !view_draws_kind(b.kind)) {
                return Err(Error::invalid(format!(
                    "a view cannot draw command kind {}: it is drawn from a quad's interpolated varyings, which are not the same at every place of an atlas",
                    batch.kind
                )));
            }
        }

        let t_gpu_start = Instant::now();

        // Step 4: stage the instances in the frame's upload (written to the GPU with the submit).
        let base_offset = self.alloc_vertex_space(commands.staging().len());
        self.stage_upload(base_offset, commands.staging());

        // Step 5: record with pipeline switching, into the layer's shared pass or a pass of its own.
        let PaintContext { targets, recorder, wgpu, target_view, fallback_bind_group, vertex_buffer, .. } = self;
        let draw = BatchDraw {
            commands,
            pipelines: &wgpu.pipelines,
            fallback: fallback_bind_group,
            vertex_buffer,
            base_offset,
            frame,
        };
        if has_layer {
            let rec = targets.get_mut(frame.owner).ok_or(Error::InvalidHandle)?;
            let extent = (rec.width, rec.height);
            let Some(layer) = rec.active_layer.as_mut() else {
                return Err(Error::invalid("paint_dispatch: target has no active layer"));
            };
            // The pass stays open for subsequent dispatches: the frame is submitted by whoever
            // presents it (`submit_recorded`), not here.
            let pass = recorder.shared_pass(&wgpu.device, frame.owner, &rec.view, extent, &frame, || layer.take_first_load_op());
            draw.record(pass);
        } else {
            let view = match (target != 0).then(|| targets.get(target)).flatten() {
                Some(rec) => &rec.view,
                None => &*target_view,
            };
            let mut pass = recorder.render_pass(
                &wgpu.device,
                &wgpu::RenderPassDescriptor {
                    label: Some("vexart-render-pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                        depth_slice: None,
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                },
            );
            draw.record(&mut pass);
        }

        let gpu_us = t_gpu_start.elapsed().as_micros() as u64;
        let cpu_us = t_start.elapsed().as_micros() as u64;

        // Step 6: Report stats.
        let (primitives, draw_calls) = commands
            .batches()
            .iter()
            .filter(|b| b.kind != CMD_SCISSOR_SET)
            .fold((0u32, 0u32), |(prims, calls), b| (prims + b.count, calls + 1));
        Ok(FrameStats {
            draw_calls,
            primitives,
            gpu_time_us: gpu_us,
            cpu_time_us: cpu_us,
        })
    }
}

/// Everything the draw loop reads, borrowed from the paint context so the render pass
/// (which borrows a target's encoder mutably) can run while these stay shared.
struct BatchDraw<'a> {
    commands: &'a CommandBuffer,
    pipelines: &'a pipelines::PipelineRegistry,
    fallback: &'a wgpu::BindGroup,
    vertex_buffer: &'a wgpu::Buffer,
    /// Where this command buffer's staging bytes start in `vertex_buffer`.
    base_offset: usize,
    /// Where the draws land: the commands are laid out for `frame.size` and are drawn in the
    /// window of the texture the frame names (the pass's viewport, which the caller set).
    frame: Frame,
}

impl BatchDraw<'_> {
    /// Record every batch into `pass`: in-stream scissors update the scissor rect (a
    /// scissor that clips everything away stops drawing until the next one), the rest
    /// switch pipeline when the kind changes and draw their slice of the vertex buffer.
    fn record(&self, pass: &mut wgpu::RenderPass<'_>) {
        let (width, height) = self.frame.size;
        let target_scissor = self.frame.scissor;
        let variant = pipelines::Variant::for_view(self.frame.is_view);
        // Scissors are in the frame's coordinates; the pass's are the texture's.
        let set_scissor = |pass: &mut wgpu::RenderPass<'_>, rect: [u32; 4]| {
            let [x, y, w, h] = self.frame.absolute(rect);
            pass.set_scissor_rect(x, y, w, h);
        };
        let mut can_draw = match resolve_scissor(None, target_scissor, width, height) {
            Some(rect) => {
                set_scissor(pass, rect);
                true
            }
            None => false,
        };

        let staging = self.commands.staging();
        let mut active_kind: Option<u16> = None;
        for b in self.commands.batches() {
            if b.kind == CMD_SCISSOR_SET {
                for i in 0..b.count as usize {
                    let off = b.offset + i * 16;
                    let word = |at: usize| {
                        u32::from_le_bytes([staging[at], staging[at + 1], staging[at + 2], staging[at + 3]])
                    };
                    let requested = [word(off), word(off + 4), word(off + 8), word(off + 12)];
                    match resolve_scissor(Some(requested), target_scissor, width, height) {
                        Some(rect) => {
                            set_scissor(pass, rect);
                            can_draw = true;
                        }
                        None => can_draw = false,
                    }
                }
                continue;
            }

            if !can_draw {
                continue;
            }

            if active_kind != Some(b.kind) {
                pass.set_pipeline(pipeline_for_kind(b.kind, self.pipelines, variant));
                if needs_fallback_bind_group(b.kind) {
                    pass.set_bind_group(0, self.fallback, &[]);
                }
                active_kind = Some(b.kind);
            }
            let start = (self.base_offset + b.offset) as u64;
            pass.set_vertex_buffer(0, self.vertex_buffer.slice(start..start + b.len as u64));
            pass.draw(0..6, 0..b.count);
        }

        // Restore the scissor baseline at the end of the dispatch.
        if let Some(rect) = resolve_scissor(None, target_scissor, width, height) {
            set_scissor(pass, rect);
        }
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

/// Whether a command kind can be drawn into a view. A view draws a surface at any place of an atlas
/// and its bytes must not depend on the place (see `shaders/frame_exact.wgsl`): the kinds with an
/// exact variant can; circles, polygons and beziers (interpolated varyings only) and the backdrop,
/// mask and self-filter kinds (which read other targets) cannot.
fn view_draws_kind(kind: u16) -> bool {
    !matches!(kind, 3 | 4 | 5 | 15 | 16 | 17 | 19)
}

/// Return a reference to the pipeline for the given cmd_kind, in the variant of the target the
/// draw goes to (exact for a view, interpolated otherwise). The kinds a view refuses have only the
/// interpolated one.
fn pipeline_for_kind<'a>(
    kind: u16,
    reg: &'a pipelines::PipelineRegistry,
    variant: pipelines::Variant,
) -> &'a wgpu::RenderPipeline {
    match kind {
        // Slice 5a — ported pipelines
        0 => reg.shape_rect(variant),
        1 => reg.shape_rect(variant),
        2 => reg.shape_rect_corners(variant),
        3 => reg.circle(),
        4 => reg.polygon(),
        5 => reg.bezier(),
        6 => reg.glow(variant),
        9 => reg.image(variant),
        10 => reg.image_transform(variant),
        12 => reg.gradient_linear(variant),
        13 => reg.gradient_radial(variant),
        // Slice 5b — NEW GPU pipelines (DEC-012)
        14 => reg.gradient_conic(variant),
        15 => reg.backdrop_blur(),
        16 => reg.backdrop_filter(),
        17 => reg.image_mask(),
        // Phase 2b Slice 4 — MSDF glyph pipeline
        18 => reg.glyph(variant),
        // Phase 4+ — analytic box-shadow pipeline
        20 => reg.shadow(variant),
        21 => reg.shape_rect(variant),
        22 => reg.shape_rect_emul(variant),
        _ => reg.shape_rect(variant),
    }
}

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;

#[cfg(all(test, feature = "gpu-tests"))]
#[path = "roundtrip_tests.rs"]
mod roundtrip_tests;
