// native/vexart-core/src/paint/recorder.rs
// The frame's command recording: one command encoder that every GPU operation of a presentation
// records into, submitted once.

/// What the GPU-facing side of a context has done since it was created: submissions, passes and
/// uploads. Counters, never reset; a caller measures a frame by differencing two readings.
///
/// A presented frame is meant to cost one submission and, whatever its size, one upload: tests and
/// the benchmark read these to keep it that way.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GpuStats {
    /// `queue.submit` calls: each sends everything recorded since the previous one.
    pub submits: u64,
    /// Render passes recorded.
    pub render_passes: u64,
    /// Compute passes recorded.
    pub compute_passes: u64,
    /// `queue.write_buffer` calls: the frame's coalesced instance and parameter upload.
    pub uploads: u64,
    /// Bytes those uploads carried.
    pub upload_bytes: u64,
}

impl GpuStats {
    /// What happened between an `earlier` reading and this one.
    pub fn since(self, earlier: GpuStats) -> GpuStats {
        GpuStats {
            submits: self.submits - earlier.submits,
            render_passes: self.render_passes - earlier.render_passes,
            compute_passes: self.compute_passes - earlier.compute_passes,
            uploads: self.uploads - earlier.uploads,
            upload_bytes: self.upload_bytes - earlier.upload_bytes,
        }
    }
}

/// The render pass a run of draws into one target shares.
struct OpenPass {
    /// The target the pass draws into.
    target: u64,
    pass: wgpu::RenderPass<'static>,
}

/// The one command encoder of a presentation, and the render pass currently open on it.
///
/// Everything a frame does on the GPU (painting every layer, compositing, filters, copies and the
/// readback compute pass) is recorded here, in the order it is called, and `finish` hands the lot
/// over to be submitted once. That order is what makes the frame correct without a submission
/// between its steps: a texture a pass samples was written by an earlier pass of the same
/// encoder, and a pooled texture that is reused is only written after the passes that read it.
///
/// An encoder holds one pass at a time, so the recorder owns the open pass: a draw into a target
/// reuses it when it is that target's, and any other recording (another target's draws, a copy, a
/// filter, a compute pass) closes it first. The pass is dropped before the encoder it was begun on.
///
/// Ownership: whoever records owns nothing; the paint context owns the recorder and is the only
/// one that submits (`PaintContext::submit_recorded`). A recorder that is dropped or `discard`ed
/// with recorded work releases it unsubmitted.
#[derive(Default)]
pub(crate) struct FrameRecorder {
    // MUST be declared before `encoder` so the pass drops first.
    open: Option<OpenPass>,
    encoder: Option<wgpu::CommandEncoder>,
    render_passes: u64,
    compute_passes: u64,
}

fn new_encoder(device: &wgpu::Device) -> wgpu::CommandEncoder {
    device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("vexart-frame-encoder") })
}

impl FrameRecorder {
    /// Render and compute passes recorded so far, for `GpuStats`.
    pub(crate) fn pass_counts(&self) -> (u64, u64) {
        (self.render_passes, self.compute_passes)
    }

    /// The target whose shared pass is open, if one is.
    #[cfg(test)]
    pub(crate) fn open_target(&self) -> Option<u64> {
        self.open.as_ref().map(|open| open.target)
    }

    /// Close the render pass of the draws in progress, if any.
    pub(crate) fn close_pass(&mut self) {
        self.open = None;
    }

    /// Close the open pass when it draws into `target` (which is about to go away).
    pub(crate) fn close_pass_of(&mut self, target: u64) {
        if self.open.as_ref().is_some_and(|open| open.target == target) {
            self.open = None;
        }
    }

    /// The encoder, for a copy or any recording of its own: the open pass is closed first.
    pub(crate) fn encoder(&mut self, device: &wgpu::Device) -> &mut wgpu::CommandEncoder {
        self.close_pass();
        self.encoder.get_or_insert_with(|| new_encoder(device))
    }

    /// A render pass of its own, ended when the caller drops it. The open pass is closed first.
    pub(crate) fn render_pass<'a>(
        &'a mut self,
        device: &wgpu::Device,
        desc: &wgpu::RenderPassDescriptor<'_>,
    ) -> wgpu::RenderPass<'a> {
        self.render_passes += 1;
        self.encoder(device).begin_render_pass(desc)
    }

    /// A compute pass of its own, ended when the caller drops it. The open pass is closed first.
    pub(crate) fn compute_pass<'a>(
        &'a mut self,
        device: &wgpu::Device,
        desc: &wgpu::ComputePassDescriptor<'_>,
    ) -> wgpu::ComputePass<'a> {
        self.compute_passes += 1;
        self.encoder(device).begin_compute_pass(desc)
    }

    /// The pass the draws into `target` share. It stays open across calls until something else is
    /// recorded; `load` says how a pass that has to be opened starts (it is only called then).
    pub(crate) fn shared_pass(
        &mut self,
        device: &wgpu::Device,
        target: u64,
        view: &wgpu::TextureView,
        load: impl FnOnce() -> wgpu::LoadOp<wgpu::Color>,
    ) -> &mut wgpu::RenderPass<'static> {
        if self.open.as_ref().is_some_and(|open| open.target != target) {
            self.open = None;
        }
        let (encoder, render_passes) = (&mut self.encoder, &mut self.render_passes);
        let open = self.open.get_or_insert_with(|| {
            let load = load();
            *render_passes += 1;
            let pass = encoder
                .get_or_insert_with(|| new_encoder(device))
                .begin_render_pass(&wgpu::RenderPassDescriptor {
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
                })
                .forget_lifetime();
            OpenPass { target, pass }
        });
        &mut open.pass
    }

    /// Close the open pass and finish the encoder: everything recorded since the last call, or
    /// `None` when nothing was recorded.
    pub(crate) fn finish(&mut self) -> Option<wgpu::CommandBuffer> {
        self.close_pass();
        self.encoder.take().map(wgpu::CommandEncoder::finish)
    }
}
