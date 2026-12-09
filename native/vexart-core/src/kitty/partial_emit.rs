// native/vexart-core/src/kitty/partial_emit.rs
// Dirty-region emission: plan a frame as patches or a full frame, read back only the damaged
// pixels and write them as `a=f` root-frame edits. See `kitty::partial` for the protocol
// design and the failure handling.
//
// This is a child module of `transport` (it uses the transport's private state): the full
// frame emitters call `plan_partial` first and fall through to their ordinary path when it
// answers `Full`, so a context that never enabled the mode runs none of this.

use std::io::Write;
use std::time::Instant;

use super::{resolve_target_dims, ShmLease, ShmTransferStats, Transport};
use super::{shm_compression_enabled, DIRECT_FLUSH_BYTES};
use crate::composite::damage::{plan_damage, plan_readback, DamagePlan, PixelRect, ReadbackPlan};
use crate::composite::damage::{DamagePolicy, Pending};
use crate::error::{Error, Result};
use crate::kitty::encoder::{ChunkStream, Framing, PixelPayload};
use crate::paint::PaintContext;
use crate::types::NativePresentationStats;

/// Opens and closes a synchronized update (DEC private mode 2026): the terminal shows what
/// arrives in between at once. Used only around several rectangles of one frame.
const SYNC_BEGIN: &[u8] = b"\x1b[?2026h";
const SYNC_END: &[u8] = b"\x1b[?2026l";

/// What the next emission of a target should be.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum EmitPlan {
    /// The ordinary full frame.
    Full,
    /// The terminal already shows the target: nothing to send.
    UpToDate,
    /// Send these disjoint rectangles as patches.
    Patch(Vec<PixelRect>),
}

impl Transport {
    /// Write the capability probe if the mode is configured and the probe is due. A write
    /// failure is not an error of the frame: the probe simply stays unanswered.
    pub(crate) fn send_probe_if_due(&mut self) {
        if let Some(probe) = self.partial.take_probe() {
            let _ = self.write(probe.as_bytes());
        }
    }

    /// The damage policy in force for this transport. A frame's patches are SHM segments and
    /// the ring has `SHM_RING_SLOTS` of them, so more rectangles than that could never be sent
    /// in one frame (the ring would be full and the mode would fall back to whole frames
    /// forever): shared memory plans at most that many.
    pub(crate) fn damage_policy(&self) -> DamagePolicy {
        let mut policy = self.partial.policy();
        if self.mode == super::TransportMode::Shm {
            policy.max_rects = policy.max_rects.min(crate::kitty::shm::shm_ring::SHM_RING_SLOTS as u8);
        }
        policy
    }

    /// Decide how to present `target` as image `image_id`. Everything that could make a patch
    /// wrong answers `Full`: the mode not armed, a target nothing proves retained, an image
    /// the terminal did not receive from this very target at this size, or damage past the
    /// policy's threshold.
    pub(crate) fn plan_partial(
        &self,
        pctx: &PaintContext,
        target: u64,
        image_id: u32,
        width: u32,
        height: u32,
    ) -> EmitPlan {
        if !self.partial.armed() {
            return EmitPlan::Full;
        }
        let Some(record) = pctx.targets.get(target) else { return EmitPlan::Full };
        if !record.ledger.is_retained() || !self.frames.has_patch_base(image_id, target, width, height) {
            return EmitPlan::Full;
        }
        match record.ledger.pending() {
            Pending::Full => EmitPlan::Full,
            Pending::Rects(rects) if rects.is_empty() => EmitPlan::UpToDate,
            Pending::Rects(rects) => match plan_damage(rects, width, height, self.damage_policy()) {
                DamagePlan::Nothing => EmitPlan::UpToDate,
                DamagePlan::Full => EmitPlan::Full,
                DamagePlan::Rects(rects) => EmitPlan::Patch(rects),
            },
        }
    }

    /// A full frame of `target` reached the terminal as image `image_id`: patches may now be
    /// planned against it, and the target has nothing pending.
    pub(crate) fn note_full_frame_emitted(&mut self, pctx: &mut PaintContext, target: u64, image_id: u32) {
        if !self.partial.enabled() {
            return;
        }
        if let Some(record) = pctx.targets.get_mut(target) {
            self.frames.record_patch_base(image_id, target, record.width, record.height);
            record.ledger.emitted();
        }
        self.partial.note_presented(target, image_id, self.mode == super::TransportMode::Shm);
    }

    /// Present the frame as patches (or as nothing, when up to date). `Ok(None)` means the
    /// plan was a full frame and nothing was written: the caller continues with its ordinary
    /// emission. `ring` selects SHM segments from the ring over escape-stream payloads.
    pub(crate) fn try_emit_partial(
        &mut self,
        pctx: &mut PaintContext,
        target: u64,
        image_id: u32,
        ring: bool,
        stats: &mut NativePresentationStats,
    ) -> Result<Option<()>> {
        if !self.partial.enabled() {
            return Ok(None);
        }
        self.send_probe_if_due();
        let (width, height) = resolve_target_dims(pctx, target)
            .ok_or_else(|| Error::transport(format!("emit_frame: invalid target handle {target}")))?;
        let t0 = Instant::now();
        let rects = match self.plan_partial(pctx, target, image_id, width, height) {
            EmitPlan::Full => return Ok(None),
            EmitPlan::UpToDate => {
                self.partial.note_presented(target, image_id, ring);
                *stats = patch_stats(ring, 0, 0, 0, ShmTransferStats::default(), t0.elapsed().as_micros() as u64);
                return Ok(Some(()));
            }
            EmitPlan::Patch(rects) => rects,
        };
        let mut readback_us = 0u64;
        let mut encode_us = 0u64;
        let read = match plan_readback(&rects, self.damage_policy()) {
            // Close rectangles: one readback of their bounding box, patches cut from it.
            ReadbackPlan::Union(bounds) => {
                let t_rb = Instant::now();
                do_region_readback_with(pctx, target, bounds, |mapped| {
                    readback_us = t_rb.elapsed().as_micros() as u64;
                    let t_enc = Instant::now();
                    let outcome = self.write_patches(&PatchSource::Union { mapped, bounds }, &rects, image_id, ring);
                    encode_us = t_enc.elapsed().as_micros() as u64;
                    outcome
                })
            }
            // Distant rectangles: the box between them would be read for nothing, so each is
            // read on its own (a copy of its own pixels is far cheaper than the gap).
            ReadbackPlan::PerRect => {
                let t_rb = Instant::now();
                let pieces: Option<Vec<Vec<u8>>> = rects
                    .iter()
                    .map(|rect| do_region_readback_with(pctx, target, *rect, |mapped| mapped.to_vec()))
                    .collect();
                readback_us = t_rb.elapsed().as_micros() as u64;
                pieces.map(|pieces| {
                    let t_enc = Instant::now();
                    let outcome = self.write_patches(&PatchSource::Pieces(&pieces), &rects, image_id, ring);
                    encode_us = t_enc.elapsed().as_micros() as u64;
                    outcome
                })
            }
        };
        let (outcome, transfer, written) = read
            .ok_or_else(|| Error::transport("emit_frame: GPU region readback returned no bytes"))?;
        let total_us = t0.elapsed().as_micros() as u64;
        *stats = patch_stats(ring, written, readback_us, encode_us, transfer, total_us);
        match outcome {
            Ok(()) => {
                if let Some(record) = pctx.targets.get_mut(target) {
                    record.ledger.emitted();
                }
                self.frames.forget_payload(image_id);
                self.partial.note_patched(image_id);
                self.partial.note_presented(target, image_id, ring);
                Ok(Some(()))
            }
            Err(error) => {
                // A failed write may have left a patch half-sent: the terminal's copy can no
                // longer be assumed to match any target, so the next frame transmits whole.
                self.frames.forget_patch_base(image_id);
                Err(error)
            }
        }
    }

    /// Write one frame's patches from `source` (tightly packed RGBA).
    fn write_patches(
        &mut self,
        source: &PatchSource,
        rects: &[PixelRect],
        image_id: u32,
        ring: bool,
    ) -> (Result<()>, ShmTransferStats, u64) {
        let mut transfer = ShmTransferStats::default();
        let mut scratch = std::mem::take(&mut self.patch_scratch);
        let (outcome, written) = if ring {
            self.write_patches_shm(source, rects, image_id, &mut scratch, &mut transfer)
        } else {
            self.write_patches_direct(source, rects, image_id, &mut scratch, &mut transfer)
        };
        scratch.clear();
        scratch.shrink_to(DIRECT_FLUSH_BYTES * 2);
        self.patch_scratch = scratch;
        (outcome, transfer, written)
    }

    fn write_patches_direct(
        &mut self,
        source: &PatchSource,
        rects: &[PixelRect],
        image_id: u32,
        scratch: &mut Vec<u8>,
        transfer: &mut ShmTransferStats,
    ) -> (Result<()>, u64) {
        let mut escaped = std::mem::take(&mut self.direct_buf);
        escaped.clear();
        let mut written_bytes = 0u64;
        let mut write_us = 0u64;
        let mut outcome: std::io::Result<()> = Ok(());
        if rects.len() > 1 {
            escaped.extend_from_slice(SYNC_BEGIN);
        }
        for (index, rect) in rects.iter().enumerate() {
            let pixels = source.pixels(index, *rect, scratch);
            let t_compress = Instant::now();
            let bands = self.zlib.scan(pixels, rect.w);
            let compressed = self.zlib.resolve(pixels, &bands);
            transfer.compress_us += t_compress.elapsed().as_micros() as u64;
            transfer.raw_bytes += pixels.len() as u64;
            let (compression, payload_bytes) = match &compressed {
                Ok(stream) => (",o=z", stream.len()),
                Err(_) => ("", pixels.len()),
            };
            transfer.payload_bytes += payload_bytes as u64;
            transfer.compressed = compressed.is_ok();
            let framing = Framing::Patch { image_id, x: rect.x, y: rect.y, width: rect.w, height: rect.h };
            let mut drain = |buf: &mut Vec<u8>| -> std::io::Result<()> {
                let t_write = Instant::now();
                let result = self.writer.write_all(buf);
                write_us += t_write.elapsed().as_micros() as u64;
                written_bytes += buf.len() as u64;
                buf.clear();
                result
            };
            let mut chunks = ChunkStream::new(framing, compression);
            let streamed = match &compressed {
                Ok(stream) => stream
                    .pieces()
                    .try_for_each(|piece| chunks.push(piece, &mut escaped, DIRECT_FLUSH_BYTES, &mut drain)),
                Err(_) => pixels
                    .chunks(DIRECT_FLUSH_BYTES)
                    .try_for_each(|piece| chunks.push(piece, &mut escaped, DIRECT_FLUSH_BYTES, &mut drain)),
            };
            chunks.finish(&mut escaped);
            if let Err(error) = streamed {
                outcome = Err(error);
                break;
            }
        }
        if outcome.is_ok() {
            if rects.len() > 1 {
                escaped.extend_from_slice(SYNC_END);
            }
            let t_write = Instant::now();
            outcome = self.writer.write_all(&escaped);
            write_us += t_write.elapsed().as_micros() as u64;
            written_bytes += escaped.len() as u64;
        }
        transfer.write_us = write_us;
        escaped.clear();
        escaped.shrink_to(DIRECT_FLUSH_BYTES * 2);
        self.direct_buf = escaped;
        (outcome.map_err(|e| Error::transport(format!("emit patch: stdout write failed: {e}"))), written_bytes)
    }

    fn write_patches_shm(
        &mut self,
        source: &PatchSource,
        rects: &[PixelRect],
        image_id: u32,
        scratch: &mut Vec<u8>,
        transfer: &mut ShmTransferStats,
    ) -> (Result<()>, u64) {
        use base64::engine::general_purpose::STANDARD as B64;
        use base64::Engine as _;
        let shm = self.shm().clone();
        let compression = shm_compression_enabled();
        let mut leases: Vec<ShmLease> = Vec::with_capacity(rects.len());
        let mut escape: Vec<u8> = Vec::with_capacity(256 * rects.len() + 32);
        if rects.len() > 1 {
            escape.extend_from_slice(SYNC_BEGIN);
        }
        for (index, rect) in rects.iter().enumerate() {
            let pixels = source.pixels(index, *rect, scratch);
            transfer.raw_bytes += pixels.len() as u64;
            let t_compress = Instant::now();
            let encoded = PixelPayload::encode(pixels, compression);
            if compression {
                transfer.compress_us += t_compress.elapsed().as_micros() as u64;
            }
            transfer.compressed = encoded.compressed();
            let payload = encoded.bytes();
            transfer.payload_bytes += payload.len() as u64;
            let t_shm = Instant::now();
            let prepared = ShmLease::prepare(&shm, &mut self.zlib, payload, false);
            transfer.shm_prepare_us += t_shm.elapsed().as_micros() as u64;
            let (lease, name) = match prepared {
                Ok(prepared) => prepared,
                Err(error) => {
                    // All or nothing: a frame that cannot take every segment (ring full) writes
                    // none. The patches are not retried: the error makes `try_emit_partial`
                    // drop the image's patch base, so the next frame is a full transmit, which
                    // supersedes whatever damage the ledger still lists.
                    leases.into_iter().for_each(|lease| lease.cancel(&shm));
                    return (Err(error), 0);
                }
            };
            leases.push(lease);
            let _ = write!(
                escape,
                "\x1b_Ga=f,i={image_id},r=1,x={},y={},s={},v={},f=32,X=1,t=s{},S={},q=1;{}\x1b\\",
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                encoded.parameter(),
                payload.len(),
                B64.encode(name.as_bytes()),
            );
        }
        if rects.len() > 1 {
            escape.extend_from_slice(SYNC_END);
        }
        let t_write = Instant::now();
        let written = self.write(&escape);
        transfer.write_us = t_write.elapsed().as_micros() as u64;
        match written {
            Ok(()) => {
                leases.into_iter().for_each(|lease| lease.publish(&shm, None));
                (Ok(()), escape.len() as u64)
            }
            Err(error) => {
                leases.into_iter().for_each(|lease| lease.cancel(&shm));
                (Err(Error::transport(format!("emit patch: stdout write failed: {error}"))), 0)
            }
        }
    }

    /// Whether the full-frame emitters may use Kitty animation frames (the opt-in
    /// `VEXART_KITTY_ANIMATION` path): never while partial emission owns the image state.
    pub(crate) fn full_frames_may_animate(&self) -> bool {
        !self.partial.enabled()
    }
}

/// The stats of a patch presentation (`mode` region; `kitty_bytes_emitted` is the exact
/// number of bytes written to the sink, unlike the full-frame approximation).
fn patch_stats(
    ring: bool,
    written: u64,
    readback_us: u64,
    encode_us: u64,
    transfer: ShmTransferStats,
    total_us: u64,
) -> NativePresentationStats {
    let mut stats = NativePresentationStats {
        version: NativePresentationStats::VERSION,
        mode: NativePresentationStats::MODE_REGION,
        rgba_bytes_read: 0,
        kitty_bytes_emitted: written,
        readback_us,
        encode_us,
        write_us: transfer.write_us,
        total_us,
        transport: if ring { NativePresentationStats::TRANSPORT_SHM } else { NativePresentationStats::TRANSPORT_DIRECT },
        flags: NativePresentationStats::FLAG_NATIVE_USED | NativePresentationStats::FLAG_VALID,
        ..NativePresentationStats::default()
    };
    stats.compress_us = transfer.compress_us;
    stats.shm_prepare_us = transfer.shm_prepare_us;
    stats.raw_bytes = transfer.raw_bytes;
    stats.payload_bytes = transfer.payload_bytes;
    if transfer.compressed {
        stats.flags |= NativePresentationStats::FLAG_COMPRESSED;
    }
    stats
}

/// Where a frame's patch pixels come from.
enum PatchSource<'a> {
    /// One readback of `bounds`, the box around every rectangle.
    Union { mapped: &'a [u8], bounds: PixelRect },
    /// One readback per rectangle, in the order of the rectangles.
    Pieces(&'a [Vec<u8>]),
}

impl PatchSource<'_> {
    /// The pixels of rectangle number `index` (`rect`): a view when it is a whole readback,
    /// else its rows gathered into `scratch`.
    fn pixels<'s>(&'s self, index: usize, rect: PixelRect, scratch: &'s mut Vec<u8>) -> &'s [u8] {
        match self {
            Self::Pieces(pieces) => &pieces[index],
            Self::Union { mapped, bounds } => {
                if rect == *bounds {
                    return &mapped[..rect.w as usize * rect.h as usize * 4];
                }
                scratch.clear();
                let row_bytes = rect.w as usize * 4;
                let stride = bounds.w as usize * 4;
                let column = (rect.x - bounds.x) as usize * 4;
                for row in 0..rect.h as usize {
                    let start = (rect.y - bounds.y) as usize * stride + row * stride + column;
                    scratch.extend_from_slice(&mapped[start..start + row_bytes]);
                }
                scratch
            }
        }
    }
}

/// Read back `rect` of `target` (straight-alpha RGBA, tightly packed) and run `callback`
/// over the mapped bytes. `None` when the GPU pass or the mapping failed.
fn do_region_readback_with<R>(
    pctx: &mut PaintContext,
    target: u64,
    rect: PixelRect,
    callback: impl FnOnce(&[u8]) -> R,
) -> Option<R> {
    use crate::composite::readback::{readback_region_with, RegionalReadbackPool};

    let (tw, th) = {
        let record = pctx.targets.get(target)?;
        (record.width, record.height)
    };
    let view_ptr: *const wgpu::TextureView = &pctx.targets.get(target)?.view;
    let pool_ptr: *mut RegionalReadbackPool = pctx.ensure_regional_pool();
    // SAFETY: the view lives in the target registry and the pool is its own field of the paint
    // context; neither is touched through `pctx` while the readback runs, and the device,
    // queue and pipelines are further disjoint fields.
    readback_region_with(
        unsafe { &mut *pool_ptr },
        &pctx.wgpu.device,
        &pctx.wgpu.queue,
        pctx.wgpu.pipelines.unpremultiply_pack(),
        pctx.wgpu.pipelines.unpremultiply_bgl(),
        unsafe { &*view_ptr },
        tw,
        th,
        rect.x,
        rect.y,
        rect.w,
        rect.h,
        callback,
    )
}
