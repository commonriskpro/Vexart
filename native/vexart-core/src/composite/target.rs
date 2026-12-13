// native/vexart-core/src/composite/target.rs
// Real offscreen target lifecycle: TargetRecord + TargetRegistry.
// Phase 2b Slice 1, task 1.1. Per design decision: "Target registry lives inside the paint context".

use std::collections::HashMap;

use super::readback::ReadbackPath;
use crate::paint::LoadMode;
use std::sync::atomic::{AtomicU64, Ordering};

/// Holds one offscreen GPU target: texture + view + MAP_READ readback buffer.
pub(crate) struct TargetRecord {
    pub(crate) texture: wgpu::Texture,
    pub(crate) view: wgpu::TextureView,
    /// Storage buffer for compute unpremultiply output (width * height * 4).
    pub(crate) storage_buffer: Option<wgpu::Buffer>,
    /// Double-buffered MAP_READ staging buffers (width * height * 4) for pipelined readback.
    pub(crate) staging_buffers: [Option<wgpu::Buffer>; 2],
    /// Current ping-pong staging buffer index (0 or 1).
    pub(crate) staging_index: usize,
    /// State tracking whether each staging slot is currently in the Mapped state.
    pub(crate) staging_mapped: [bool; 2],
    /// Readback path the readback buffers were allocated for; `None` until
    /// `ensure_readback_buffers` runs. Fixed for the record's lifetime.
    pub(crate) readback_path: Option<ReadbackPath>,
    /// Pending async mapping receivers for double-buffered readback slots.
    pub(crate) staging_rx: [Option<std::sync::mpsc::Receiver<Result<(), wgpu::BufferAsyncError>>>; 2],
    /// Uniform buffer holding width and height for unpremultiply pass.
    pub(crate) uniform_buffer: Option<wgpu::Buffer>,
    /// Cached compute bind group for unpremultiply pass.
    pub(crate) compute_bind_group: Option<wgpu::BindGroup>,
    /// Cached sample bind group for sampling this target as a texture in composite passes.
    pub(crate) sample_bind_group: Option<wgpu::BindGroup>,
    pub(crate) width: u32,
    pub(crate) height: u32,
    /// Some(encoder) when a layer is active; None when rested.
    pub(crate) active_layer: Option<ActiveLayerRecord>,
    pub(crate) scissor: Option<[u32; 4]>,
    /// What changed since the terminal last showed this target (partial emission).
    pub(crate) ledger: crate::composite::damage::DamageLedger,
}

/// State held while a layer is open (between begin_layer and end_layer).
pub(crate) struct ActiveLayerRecord {
    // pass MUST be declared before encoder so it drops first!
    pub(crate) pass: Option<wgpu::RenderPass<'static>>,
    pub(crate) encoder: wgpu::CommandEncoder,
    /// True until the first render pass has been issued (clears on first, loads on rest).
    pub(crate) first_pass: bool,
    /// How the first render pass of this layer starts: clear to a colour or load.
    pub(crate) first_load: LoadMode,
    pub(crate) scissor: Option<[u32; 4]>,
    /// Source targets consumed by `composite_render_clipped_region`. A pass
    /// recorded in `encoder` samples them, so their textures must not return to
    /// the pool (and be overwritten) before the encoder is submitted. Ownership
    /// moves here at record time and `TargetRegistry::end_layer` hands them back
    /// after `queue.submit`, so the invariant holds by construction.
    pub(crate) retained_sources: Vec<TargetRecord>,
    /// Backdrop sets (`composite::backdrop`) a pass of this layer samples: their atlas textures
    /// must outlive the submission, so a release asked for meanwhile waits for it (the registry
    /// hands the list back from `end_layer`, like `retained_sources`).
    pub(crate) backdrop_sets: Vec<u64>,
}

impl TargetRecord {
    pub(crate) fn new(
        texture: wgpu::Texture,
        view: wgpu::TextureView,
        readback_buffer: Option<wgpu::Buffer>,
        width: u32,
        height: u32,
    ) -> Self {
        Self {
            texture,
            view,
            storage_buffer: None,
            staging_buffers: [readback_buffer, None],
            staging_index: 0,
            staging_mapped: [false; 2],
            readback_path: None,
            staging_rx: [None, None],
            uniform_buffer: None,
            compute_bind_group: None,
            sample_bind_group: None,
            width,
            height,
            active_layer: None,
            scissor: None,
            ledger: Default::default(),
        }
    }

    /// Construct a TargetRecord using an acquired pooled texture and view.
    pub(crate) fn new_with_texture(
        texture: wgpu::Texture,
        view: wgpu::TextureView,
        width: u32,
        height: u32,
    ) -> Option<Self> {
        // Rows are padded to the 256-byte WGPU copy alignment when read back; reject
        // sizes whose padded row would overflow before any texture is committed.
        width.checked_mul(4)?.checked_add(255)?;
        Some(Self::new(texture, view, None, width, height))
    }

    /// Deconstructs the TargetRecord, releasing internal passes and unmapping staging buffers,
    /// and returns the texture, view, width, and height for reuse in the texture pool.
    pub(crate) fn into_texture_and_view(mut self) -> (wgpu::Texture, wgpu::TextureView, u32, u32) {
        if let Some(mut layer) = self.active_layer.take() {
            layer.finish_pass();
        }
        self.compute_bind_group = None;
        self.sample_bind_group = None;
        self.unmap_all_staging();
        let width = self.width;
        let height = self.height;
        let mut this = std::mem::ManuallyDrop::new(self);
        // SAFETY: this is ManuallyDrop so TargetRecord::drop will not be called.
        // We extract texture and view, and explicitly drop all other fields that have Drop implementations.
        unsafe {
            let texture = std::ptr::read(&this.texture);
            let view = std::ptr::read(&this.view);
            std::ptr::drop_in_place(&mut this.storage_buffer);
            std::ptr::drop_in_place(&mut this.staging_buffers);
            std::ptr::drop_in_place(&mut this.staging_rx);
            std::ptr::drop_in_place(&mut this.uniform_buffer);
            (texture, view, width, height)
        }
    }

    /// Safely unmap a staging buffer slot if it is currently mapped.
    pub(crate) fn unmap_staging(&mut self, slot: usize) {
        if slot < 2 {
            self.staging_rx[slot] = None;
            if self.staging_mapped[slot] {
                // Mappable path: no staging buffers exist, the mapped one is storage.
                let mapped = match self.readback_path {
                    Some(ReadbackPath::Mappable) => self.storage_buffer.as_ref(),
                    _ => self.staging_buffers[slot].as_ref(),
                };
                if let Some(buf) = mapped {
                    buf.unmap();
                }
                self.staging_mapped[slot] = false;
            }
        }
    }

    /// Safely unmap all staging buffers. Called on drop and target recreation.
    pub(crate) fn unmap_all_staging(&mut self) {
        self.unmap_staging(0);
        self.unmap_staging(1);
    }

    /// Free the readback buffers and the bind group that points at them. They are created
    /// again by `ensure_readback_buffers` at the next full readback, so a target that is not
    /// read back for a while stops costing a frame of memory. Returns the bytes released.
    /// A target with an open layer is left alone.
    pub(crate) fn release_readback_buffers(&mut self) -> u64 {
        if self.active_layer.is_some() {
            return 0;
        }
        self.unmap_all_staging();
        let released = [self.storage_buffer.as_ref(), self.staging_buffers[0].as_ref(), self.staging_buffers[1].as_ref()]
            .into_iter()
            .flatten()
            .map(|buffer| buffer.size())
            .sum();
        self.storage_buffer = None;
        self.staging_buffers = [None, None];
        self.staging_rx = [None, None];
        self.uniform_buffer = None;
        self.compute_bind_group = None;
        self.readback_path = None;
        released
    }

    /// Advance the ping-pong staging slot (alternating 0 and 1).
    /// Unmaps the target slot if it was previously mapped so it is ready for copy.
    pub(crate) fn advance_staging_slot(&mut self) -> usize {
        let slot = self.staging_index;
        self.staging_index = (self.staging_index + 1) % 2;
        self.unmap_staging(slot);
        slot
    }

    /// Lazily allocate the MAP_READ readback buffer on first readback call.
    #[cfg(all(test, feature = "gpu-tests"))]
    pub(crate) fn ensure_readback_buffer(&mut self, device: &wgpu::Device) -> &wgpu::Buffer {
        if self.staging_buffers[0].is_none() {
            let readback_size = (self.width as u64)
                .checked_mul(self.height as u64)
                .and_then(|px| px.checked_mul(4))
                .expect("overflow in readback_size");
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("vexart-readback-staging-buffer-0"),
                size: readback_size,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.staging_buffers[0] = Some(buffer);
        }
        self.staging_buffers[0].as_ref().unwrap()
    }

    /// Ensure sample bind group is created and cached for texture sampling.
    pub(crate) fn ensure_sample_bind_group(
        &mut self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
    ) -> &wgpu::BindGroup {
        if self.sample_bind_group.is_none() {
            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("vexart-target-sample-bind-group"),
                layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&self.view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(sampler),
                    },
                ],
            });
            self.sample_bind_group = Some(bg);
        }
        self.sample_bind_group.as_ref().unwrap()
    }

    /// Lazily allocate the storage buffer, uniform buffer and compute bind group on
    /// first readback call, plus the double-buffered MAP_READ staging buffers on the
    /// `Staged` path. Returns `(storage, mapped, bind_group)`: `mapped` is the buffer
    /// to map for this readback (`ReadbackPath::mapped_buffer`): the current staging
    /// slot when staged, the storage buffer itself when mappable.
    pub(crate) fn ensure_readback_buffers(
        &mut self,
        device: &wgpu::Device,
        bgl: &wgpu::BindGroupLayout,
        path: ReadbackPath,
    ) -> Option<(&wgpu::Buffer, &wgpu::Buffer, &wgpu::BindGroup)> {
        debug_assert!(
            self.readback_path.is_none_or(|existing| existing == path),
            "a target's readback path never changes"
        );
        self.readback_path = Some(path);
        let size = (self.width as u64)
            .checked_mul(self.height as u64)?
            .checked_mul(4)?;

        if self.storage_buffer.is_none() {
            let storage_buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("vexart-unpremultiply-storage-buffer"),
                size,
                usage: path.storage_usage(),
                mapped_at_creation: false,
            });
            self.storage_buffer = Some(storage_buffer);
        }

        if path == ReadbackPath::Staged {
            for i in 0..2 {
                if self.staging_buffers[i].is_none() {
                    let staging_buffer = device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some(if i == 0 {
                            "vexart-readback-staging-buffer-0"
                        } else {
                            "vexart-readback-staging-buffer-1"
                        }),
                        size,
                        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    });
                    self.staging_buffers[i] = Some(staging_buffer);
                }
            }
        }

        if self.uniform_buffer.is_none() {
            use wgpu::util::DeviceExt;
            let uniforms: [u32; 4] = [self.width, self.height, 0, 0];
            let uniform_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("vexart-unpremultiply-uniform-buffer"),
                contents: bytemuck::cast_slice(&uniforms),
                usage: wgpu::BufferUsages::UNIFORM,
            });
            self.uniform_buffer = Some(uniform_buffer);
        }

        if self.compute_bind_group.is_none() {
            let storage_buffer = self.storage_buffer.as_ref().unwrap();
            let uniform_buffer = self.uniform_buffer.as_ref().unwrap();
            let compute_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("vexart-unpremultiply-bind-group"),
                layout: bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&self.view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: storage_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: uniform_buffer.as_entire_binding(),
                    },
                ],
            });
            self.compute_bind_group = Some(compute_bind_group);
        }

        self.unmap_staging(self.staging_index);
        let storage = self.storage_buffer.as_ref().unwrap();
        let mapped = path.mapped_buffer(storage, self.staging_buffers[self.staging_index].as_ref())?;
        Some((storage, mapped, self.compute_bind_group.as_ref().unwrap()))
    }

    pub(crate) fn set_scissor(&mut self, x: u32, y: u32, width: u32, height: u32) {
        self.scissor = Some([x, y, width, height]);
        if let Some(layer) = self.active_layer.as_mut() {
            layer.set_scissor(x, y, width, height);
        }
    }

    pub(crate) fn clear_scissor(&mut self) {
        self.scissor = None;
        if let Some(layer) = self.active_layer.as_mut() {
            layer.clear_scissor();
        }
    }
}

impl Drop for TargetRecord {
    fn drop(&mut self) {
        self.unmap_all_staging();
    }
}

impl ActiveLayerRecord {
    pub(crate) fn new(
        encoder: wgpu::CommandEncoder,
        first_load: LoadMode,
        scissor: Option<[u32; 4]>,
    ) -> Self {
        Self {
            pass: None,
            encoder,
            first_pass: true,
            first_load,
            scissor,
            retained_sources: Vec::new(),
            backdrop_sets: Vec::new(),
        }
    }

    /// The layer's persistent render pass, opened on `view` with the layer's pending load
    /// operation when no pass is open (every draw into the layer shares it until something
    /// else records a pass of its own).
    pub(crate) fn pass(&mut self, view: &wgpu::TextureView) -> &mut wgpu::RenderPass<'static> {
        if self.pass.is_none() {
            let load = self.take_first_load_op();
            let pass = self.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("vexart-layer-render-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    resolve_target: None,
                    ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            self.pass = Some(pass.forget_lifetime());
        }
        self.pass.as_mut().expect("the pass was just opened")
    }

    /// The load operation for the next render pass: the layer's first pass honours
    /// `first_load`, every later pass keeps what is already there.
    pub(crate) fn take_first_load_op(&mut self) -> wgpu::LoadOp<wgpu::Color> {
        if !self.first_pass {
            return wgpu::LoadOp::Load;
        }
        self.first_pass = false;
        self.first_load.op()
    }

    /// Settle a clear that no draw has taken yet. A layer begun with `Clear` clears in the first
    /// render pass it opens, so one that ends without any pass would hand its target on holding
    /// whatever a pooled texture last held. Ending the layer opens that pass empty, with the
    /// layer's clear, and closes it; a layer that drew (or that loads) has nothing pending and
    /// records nothing extra.
    pub(crate) fn resolve_pending_clear(&mut self, view: &wgpu::TextureView) {
        if !self.first_pass || matches!(self.first_load, LoadMode::Load) {
            return;
        }
        self.pass(view);
        self.finish_pass();
    }

    /// Drop the persistent render pass (if any) so that other operations
    /// can open their own render passes on the same encoder.
    /// The next paint dispatch will lazily re-create the persistent pass.
    pub(crate) fn finish_pass(&mut self) {
        if let Some(pass) = self.pass.take() {
            drop(pass);
        }
    }

    pub(crate) fn set_scissor(&mut self, x: u32, y: u32, width: u32, height: u32) {
        self.scissor = Some([x, y, width, height]);
    }

    pub(crate) fn clear_scissor(&mut self) {
        self.scissor = None;
    }
}

/// Clamps a scissor rectangle [x, y, width, height] to target dimensions [target_width, target_height].
/// Returns None if the scissor rectangle is outside target bounds or has zero width or height.
pub(crate) fn clamp_scissor(scissor: [u32; 4], target_width: u32, target_height: u32) -> Option<[u32; 4]> {
    let [sx, sy, sw, sh] = scissor;
    if sx >= target_width || sy >= target_height || sw == 0 || sh == 0 {
        return None;
    }
    let clamped_w = sw.min(target_width - sx);
    let clamped_h = sh.min(target_height - sy);
    if clamped_w == 0 || clamped_h == 0 {
        return None;
    }
    Some([sx, sy, clamped_w, clamped_h])
}

/// Registry that owns all TargetRecord values by opaque u64 handle.
pub(crate) struct TargetRegistry {
    targets: HashMap<u64, TargetRecord>,
    next_handle: AtomicU64,
}

impl Default for TargetRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl TargetRegistry {
    pub(crate) fn new() -> Self {
        Self {
            targets: HashMap::new(),
            next_handle: AtomicU64::new(1), // 0 = null / default, start at 1
        }
    }

    pub(crate) fn stats(&self) -> (u32, u64) {
        let count = self.targets.len() as u32;
        let bytes: u64 = self
            .targets
            .values()
            .map(|t| (t.width as u64) * (t.height as u64) * 4)
            .sum();
        (count, bytes)
    }

    /// Bytes of the largest live target (RGBA8): the most any one region readback can need.
    pub(crate) fn largest_bytes(&self) -> u64 {
        self.targets.values().map(|t| u64::from(t.width) * u64::from(t.height) * 4).max().unwrap_or(0)
    }

    /// Release the readback buffers of every target at rest; returns the bytes freed.
    pub(crate) fn release_readback_buffers(&mut self) -> u64 {
        self.targets.values_mut().map(TargetRecord::release_readback_buffers).sum()
    }

    pub(crate) fn has_active_layers(&self) -> bool {
        self.targets
            .values()
            .any(|target| target.active_layer.is_some())
    }

    pub(crate) fn finish_active_passes(&mut self) {
        for target in self.targets.values_mut() {
            if let Some(layer) = target.active_layer.as_mut() {
                layer.finish_pass();
            }
        }
    }

    /// Allocate a new offscreen RGBA8 target of the given dimensions.
    /// Returns the opaque handle written to `out_handle`.
    #[cfg(all(test, feature = "gpu-tests"))]
    pub(crate) fn create(
        &self,
        device: &wgpu::Device,
        width: u32,
        height: u32,
        out_handle: &mut u64,
    ) -> Option<TargetRecord> {
        let max_dim = device.limits().max_texture_dimension_2d;
        if width == 0 || height == 0 || width > max_dim || height > max_dim {
            return None;
        }

        width.checked_mul(4)?.checked_add(255)?;

        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("vexart-offscreen-target"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });

        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());

        let handle = self.next_handle.fetch_add(1, Ordering::Relaxed);
        *out_handle = handle;

        Some(TargetRecord::new(texture, view, None, width, height))
    }

    /// Create a TargetRecord using provided texture and view.
    pub(crate) fn create_with_texture(
        &self,
        width: u32,
        height: u32,
        texture: wgpu::Texture,
        view: wgpu::TextureView,
        out_handle: &mut u64,
    ) -> Option<TargetRecord> {
        let handle = self.next_handle.fetch_add(1, Ordering::Relaxed);
        *out_handle = handle;
        TargetRecord::new_with_texture(texture, view, width, height)
    }

    /// Insert a TargetRecord that was created via `create()`.
    pub(crate) fn insert(&mut self, handle: u64, record: TargetRecord) {
        self.targets.insert(handle, record);
    }

    /// Remove a target and return the TargetRecord if it existed.
    pub(crate) fn remove(&mut self, handle: u64) -> Option<TargetRecord> {
        self.targets.remove(&handle)
    }

    /// Remove and drop a target. Returns true if the handle existed.
    #[cfg(test)]
    pub(crate) fn destroy(&mut self, handle: u64) -> bool {
        self.remove(handle).is_some()
    }

    /// Immutable lookup.
    pub(crate) fn get(&self, handle: u64) -> Option<&TargetRecord> {
        self.targets.get(&handle)
    }

    /// Mutable lookup.
    pub(crate) fn get_mut(&mut self, handle: u64) -> Option<&mut TargetRecord> {
        self.targets.get_mut(&handle)
    }

    /// Begin a layer on the target: create a CommandEncoder and mark it active.
    /// Returns Err if the handle is invalid or a layer is already active.
    pub(crate) fn begin_layer(
        &mut self,
        device: &wgpu::Device,
        handle: u64,
        load: LoadMode,
    ) -> crate::error::Result<()> {
        self.begin_layer_tracked(device, handle, load, true)
    }

    /// `begin_layer`; `invalidate` says whether the caller may write anything the retained
    /// partial-emission ledger does not know about (every caller but `recompose` does).
    pub(crate) fn begin_layer_tracked(
        &mut self,
        device: &wgpu::Device,
        handle: u64,
        load: LoadMode,
        invalidate: bool,
    ) -> crate::error::Result<()> {
        use crate::error::Error;
        let rec = self.targets.get_mut(&handle).ok_or(Error::InvalidHandle)?;
        if invalidate {
            rec.ledger.invalidate();
        }
        if rec.active_layer.is_some() {
            return Err(Error::invalid("target already has an active layer"));
        }
        let encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("vexart-layer-encoder"),
        });
        rec.active_layer = Some(ActiveLayerRecord::new(
            encoder,
            load,
            rec.scissor,
        ));
        Ok(())
    }

    /// End a layer: submit the encoder to `queue` and return the target to rested state.
    /// Returns Err if the handle is invalid or no layer is active.
    ///
    /// Returns the source targets the layer retained; the caller releases them
    /// to the texture pool now that the encoder that samples them was submitted.
    pub(crate) fn end_layer(&mut self, queue: &wgpu::Queue, handle: u64) -> crate::error::Result<EndedLayer> {
        use crate::error::Error;
        let rec = self.targets.get_mut(&handle).ok_or(Error::InvalidHandle)?;
        let mut layer = rec
            .active_layer
            .take()
            .ok_or_else(|| Error::invalid("target has no active layer"))?;
        // A clear no draw took must still happen before anything reads the target.
        layer.resolve_pending_clear(&rec.view);
        // Explicitly drop the render pass BEFORE finishing the encoder!
        layer.finish_pass();
        let cmd = layer.encoder.finish();
        queue.submit(std::iter::once(cmd));
        Ok(EndedLayer { retained: std::mem::take(&mut layer.retained_sources), backdrop_sets: std::mem::take(&mut layer.backdrop_sets) })
    }

    /// Whether a layer that is still open has a pass that samples backdrop set `set`.
    pub(crate) fn layer_uses_backdrop_set(&self, set: u64) -> bool {
        self.targets.values().any(|t| t.active_layer.as_ref().is_some_and(|l| l.backdrop_sets.contains(&set)))
    }
}

/// What ending a layer hands back to the caller once its encoder is submitted.
pub(crate) struct EndedLayer {
    /// Source targets the layer retained: their textures may return to the pool now.
    pub(crate) retained: Vec<TargetRecord>,
    /// Backdrop sets the layer sampled: a release that waited for the layer can complete.
    pub(crate) backdrop_sets: Vec<u64>,
}

#[cfg(test)]
#[path = "target_tests.rs"]
mod tests;
