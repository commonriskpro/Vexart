// native/vexart-core/src/kitty/transport.rs
// Transport mode selection and routing for Kitty frame emission.
// Phase 2b Slice 3, task 3.1. Per REQ-2B-102.
// Phase 2b Native Presentation: extended with stats-bearing variants and
// layer/region/delete presentation exports.
//
// Modes (match vexart_kitty_set_transport param):
//   0 = direct  — base64-chunked inline in escape sequences (default)
//   2 = shm     — POSIX shared memory via existing shm.rs
//
// All state the emitters need lives in one `Transport` value owned by a
// `Context`: the mode, the frame/digest caches, the SHM state, the zlib
// workers and the output sink. Nothing is thread-local or process-global.

use std::collections::HashSet;
use std::io::Write;
use std::time::Instant;

use super::band_zlib::{BandHashes, BandZlib};
use super::shm::{lock_shm, new_shared, SharedShm};
use super::writer::{stdout_sink, Sink};
use crate::error::{Error, Result};
use crate::paint::PaintContext;
use crate::types::NativePresentationStats;

#[path = "frame_cache.rs"]
pub(crate) mod frame_cache;
#[path = "direct_transport.rs"]
pub(crate) mod direct_transport;
#[path = "partial_emit.rs"]
pub(crate) mod partial_emit;

#[cfg(test)]
pub(crate) use direct_transport::DirectEmitStats;
pub(crate) use frame_cache::{next_animation_frame, payload_hash_banded, FrameCache};
#[cfg(test)]
pub(crate) use frame_cache::payload_hash;
#[cfg(test)]
pub(crate) use frame_cache::animation_supported_from_env;

#[cfg(test)]
pub(crate) use frame_cache::{FORCE_ANIMATION_SUPPORT, RGBA_HASH_SCANS};

/// Everything a context needs to put frames on the terminal.
///
/// Created cheap (no thread, no SHM segment, no allocation of note); the zlib
/// workers and the SHM state appear on first use. See `Context` for the drop
/// order this participates in.
/// One RGBA frame handed to a transport: tightly packed pixels and their size.
#[derive(Clone, Copy)]
pub(crate) struct Frame<'a> {
    pub(crate) rgba: &'a [u8],
    pub(crate) width: u32,
    pub(crate) height: u32,
}

/// Where a layer sits on screen: its Kitty image id, cell position and stacking order.
#[derive(Clone, Copy)]
pub(crate) struct Placement {
    pub(crate) image_id: u32,
    pub(crate) col: i32,
    pub(crate) row: i32,
    pub(crate) z: i32,
}

impl Placement {
    /// The origin cell, bottom of the stack: how whole-frame presents are placed.
    pub(crate) fn origin(image_id: u32) -> Self {
        Self { image_id, col: 0, row: 0, z: 0 }
    }
}

/// How a frame's pixels travel to the terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TransportMode {
    /// Base64 inline in the Kitty escape stream.
    #[default]
    Direct,
    /// POSIX shared memory the terminal maps.
    Shm,
}

impl TransportMode {
    /// The id recorded in `NativePresentationStats::transport`.
    pub(crate) fn id(self) -> u32 {
        match self {
            TransportMode::Direct => 0,
            TransportMode::Shm => 2,
        }
    }
}

/// How much escape text a direct emit buffers before writing it out. A typical frame
/// (a few hundred KB compressed) goes out in one write; a frame that compresses poorly goes
/// out in pieces of about this size, so its escape memory does not grow with the frame.
pub(crate) const DIRECT_FLUSH_BYTES: usize = 512 * 1024;

pub(crate) struct Transport {
    /// Active transport mode (direct by default).
    mode: TransportMode,
    pub(crate) frames: FrameCache,
    /// Tmux placeholder image ids this context uploaded successfully. Deliberately
    /// survives `cleanup`: the images persist in the terminal after the GPU resources
    /// are gone, and only the uploader may delete them.
    pub(crate) placeholders: HashSet<u32>,
    shm: Option<SharedShm>,
    pub(crate) zlib: BandZlib,
    writer: Sink,
    /// Escape buffer of the direct emitter, reused from frame to frame.
    direct_buf: Vec<u8>,
    /// Partial (dirty-region) emission: off unless a context configures it.
    pub(crate) partial: super::partial::PartialState,
    /// Row-gather buffer of the patch emitter, reused from frame to frame.
    patch_scratch: Vec<u8>,
}

impl Default for Transport {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ShmTransferStats {
    compress_us: u64,
    shm_prepare_us: u64,
    write_us: u64,
    raw_bytes: u64,
    payload_bytes: u64,
    compressed: bool,
}

impl From<direct_transport::DirectEmitStats> for ShmTransferStats {
    fn from(direct: direct_transport::DirectEmitStats) -> Self {
        Self {
            compress_us: direct.compress_us,
            shm_prepare_us: 0,
            write_us: direct.write_us,
            raw_bytes: direct.raw_bytes,
            payload_bytes: direct.payload_bytes,
            compressed: direct.compressed,
        }
    }
}

fn shm_compression_enabled() -> bool {
    shm_compression_enabled_value(std::env::var("VEXART_KITTY_SHM_COMPRESSION").ok())
}

fn shm_compression_enabled_value(value: Option<String>) -> bool {
    match value {
        Some(value) => {
            value == "1" || value.to_lowercase() == "true" || value.to_lowercase() == "on"
        }
        None => false,
    }
}

fn write_transfer_stats(stats: &mut NativePresentationStats, transfer: ShmTransferStats) {
    stats.compress_us = transfer.compress_us;
    stats.shm_prepare_us = transfer.shm_prepare_us;
    stats.write_us = transfer.write_us;
    stats.raw_bytes = transfer.raw_bytes;
    stats.payload_bytes = transfer.payload_bytes;
    if transfer.compressed {
        stats.flags |= NativePresentationStats::FLAG_COMPRESSED;
    }
}

/// The emitter either hands an owned transfer to its async caller or leaves
/// it in the bounded legacy ring. Both representations retain their names.
enum ShmLease {
    Ring(usize),
    Owned(u64),
}

impl ShmLease {
    /// Create the segment and copy `bytes` into it, the copy spread over `zlib`'s workers.
    fn prepare(
        shm: &SharedShm,
        zlib: &mut BandZlib,
        bytes: &[u8],
        owned: bool,
    ) -> Result<(Self, std::ffi::CString)> {
        let mut state = lock_shm(shm);
        let fill = |dst: &mut [u8]| zlib.copy(dst, bytes);
        if owned {
            state.prepare_native_with(bytes.len(), fill).map(|(handle, name)| (Self::Owned(handle), name))
        } else {
            state.prepare_ring_with(bytes.len(), fill).map(|(slot, name)| (Self::Ring(slot), name))
        }
    }

    /// `prepare` for a ring slot that also hashes the bands of `bytes` while copying them.
    fn prepare_hashed(
        shm: &SharedShm,
        zlib: &mut BandZlib,
        bytes: &[u8],
        width: u32,
    ) -> Result<(Self, std::ffi::CString, BandHashes)> {
        let mut state = lock_shm(shm);
        let mut hashes = None;
        let (slot, name) = state.prepare_ring_with(bytes.len(), |dst| hashes = Some(zlib.copy_hashed(dst, bytes, width)))?;
        let Some(hashes) = hashes else {
            state.ring_fail_closed(slot);
            return Err(Error::transport("SHM fill did not run"));
        };
        Ok((Self::Ring(slot), name, hashes))
    }

    fn publish(self, shm: &SharedShm, owner: Option<&mut u64>) {
        match self {
            Self::Ring(slot) => lock_shm(shm).ring_mark_in_flight(slot),
            Self::Owned(handle) => {
                if let Some(owner) = owner { *owner = handle; }
            }
        }
    }

    fn cancel(self, shm: &SharedShm) {
        match self {
            Self::Ring(slot) => lock_shm(shm).ring_fail_closed(slot),
            Self::Owned(handle) => { let _ = lock_shm(shm).release(handle, true); }
        }
    }
}

impl Transport {
    /// A transport writing to stdout (the default).
    pub(crate) fn new() -> Self {
        Self::with_writer(stdout_sink())
    }

    /// A transport writing to `writer`.
    pub(crate) fn with_writer(writer: Sink) -> Self {
        Self {
            mode: TransportMode::Direct,
            frames: FrameCache::new(),
            placeholders: HashSet::new(),
            shm: None,
            zlib: BandZlib::new(),
            writer,
            direct_buf: Vec::new(),
            partial: Default::default(),
            patch_scratch: Vec::new(),
        }
    }

    /// Replace the output sink. Frame caches are kept: only the destination changes.
    pub(crate) fn set_writer(&mut self, writer: Sink) {
        self.writer = writer;
    }

    /// One write to the sink. The default (stdout) sink flushes per call.
    pub(crate) fn write(&mut self, data: &[u8]) -> std::io::Result<()> {
        self.writer.write_all(data)
    }

    /// The active transport mode.
    pub(crate) fn mode(&self) -> TransportMode {
        self.mode
    }

    /// Select the transport mode.
    pub(crate) fn set_mode(&mut self, mode: TransportMode) {
        if mode == TransportMode::Shm {
            super::shm::ensure_orphaned_shm_reaped();
        }
        self.mode = mode;
    }

    /// This transport's SHM state, created (and made reachable to emergency cleanup) on first use.
    pub(crate) fn shm(&mut self) -> &SharedShm {
        self.shm.get_or_insert_with(new_shared)
    }

    /// The SHM state if it was ever used.
    pub(crate) fn shm_if_used(&self) -> Option<&SharedShm> {
        self.shm.as_ref()
    }

    /// Unlink every SHM segment, forget what the terminal shows, and join the zlib workers.
    /// The mode, the sink and the placeholder ownership set are kept.
    pub(crate) fn cleanup(&mut self) {
        if let Some(shm) = &self.shm {
            lock_shm(shm).cleanup_all();
        }
        self.frames.clear();
        self.zlib.shutdown();
        self.direct_buf = Vec::new();
        self.patch_scratch = Vec::new();
    }


    /// Free the buffers and caches that only make the next frame cheaper: the band
    /// compressor (worker threads and compressed-band cache) and the reusable escape buffers.
    /// What the terminal shows (frame digests, shm segments, placeholders) is kept.
    pub(crate) fn trim(&mut self) {
        self.zlib.shutdown();
        self.direct_buf = Vec::new();
        self.patch_scratch = Vec::new();
    }

    // ─── Native Presentation (Phase 2b) ────────────────────────────────────

    /// Emit a complete frame with native stats output.
    ///
    /// Populates `stats` whenever the readback itself succeeded, even when the write
    /// failed.
    pub(crate) fn emit_frame_with_stats(
        &mut self,
        pctx: &mut PaintContext,
        target: u64,
        image_id: u32,
        stats: &mut NativePresentationStats,
    ) -> Result<()> {
        self.emit_frame_with_owner(pctx, target, image_id, stats, None)
    }

    /// The caller owns `out_handle` until terminal consumption, then releases it.
    pub(crate) fn emit_frame_shm_owned(
        &mut self,
        pctx: &mut PaintContext,
        target: u64,
        image_id: u32,
        out_handle: &mut u64,
        stats: &mut NativePresentationStats,
    ) -> Result<()> {
        *out_handle = 0;
        self.emit_frame_with_owner(pctx, target, image_id, stats, Some(out_handle))
    }

    /// Emit a frame using the fixed SHM ring buffer with backpressure.
    pub(crate) fn emit_frame_shm_ring(
        &mut self,
        pctx: &mut PaintContext,
        target: u64,
        image_id: u32,
        stats: &mut NativePresentationStats,
    ) -> Result<()> {
        if self.try_emit_partial(pctx, target, image_id, true, stats)?.is_some() {
            return Ok(());
        }
        let t0 = Instant::now();
        let (width, height) = resolve_target_dims(pctx, target).ok_or_else(|| {
            Error::transport(format!(
                "emit_frame_shm_ring: invalid target handle {target}"
            ))
        })?;
        let pixel_count = (width as usize) * (height as usize) * 4;

        let t_rb = Instant::now();
        let mut readback_us = 0u64;
        let mut encode_us = 0u64;
        let result = do_readback_with(pctx, target, width, height, |rgba| {
            readback_us = t_rb.elapsed().as_micros() as u64;
            let t_enc = Instant::now();
            let frame = Frame { rgba, width, height };
            let res = self.emit_shm_rgba_with_owner(frame, Placement::origin(image_id), None);
            encode_us = t_enc.elapsed().as_micros() as u64;
            res
        });
        let (outcome, transfer) = result.ok_or_else(|| {
            Error::transport("emit_frame_shm_ring: GPU readback returned 0 bytes")
        })?;
        let total_us = t0.elapsed().as_micros() as u64;

        stats.version = NativePresentationStats::VERSION;
        stats.mode = NativePresentationStats::MODE_FINAL_FRAME;
        stats.rgba_bytes_read = 0;
        stats.kitty_bytes_emitted = pixel_count as u64;
        stats.readback_us = readback_us;
        stats.encode_us = encode_us;
        stats.write_us = transfer.write_us;
        stats.total_us = total_us;
        stats.transport = NativePresentationStats::TRANSPORT_SHM;
        stats.flags = NativePresentationStats::FLAG_NATIVE_USED;
        if outcome.is_ok() {
            stats.flags |= NativePresentationStats::FLAG_VALID;
        }
        write_transfer_stats(stats, transfer);
        if outcome.is_ok() {
            self.note_full_frame_emitted(pctx, target, image_id);
        }
        outcome
    }

    fn emit_frame_with_owner(
        &mut self,
        pctx: &mut PaintContext,
        target: u64,
        image_id: u32,
        stats: &mut NativePresentationStats,
        owner: Option<&mut u64>,
    ) -> Result<()> {
        let owned = owner.is_some();
        if !owned && self.try_emit_partial(pctx, target, image_id, self.mode == TransportMode::Shm, stats)?.is_some() {
            return Ok(());
        }
        let t0 = Instant::now();
        let mode = if owner.is_some() { TransportMode::Shm } else { self.mode };
        let transport_id = mode.id();

        // Resolve target dimensions.
        let (width, height) = resolve_target_dims(pctx, target).ok_or_else(|| {
            Error::transport(format!(
                "emit_frame_with_stats: invalid target handle {target}"
            ))
        })?;
        let pixel_count = (width as usize) * (height as usize) * 4;

        // GPU readback — timed. The callback starts encode/hash timing only after
        // the mapped bytes are ready, so readback_us stays independent.
        let t_rb = Instant::now();
        let mut readback_us = 0u64;
        let mut encode_us = 0u64;
        let result = do_readback_with(pctx, target, width, height, |rgba| {
            readback_us = t_rb.elapsed().as_micros() as u64;
            let t_enc = Instant::now();
            let frame = Frame { rgba, width, height };
            let place = Placement::origin(image_id);
            let result = match mode {
                TransportMode::Shm => self.emit_shm_rgba_with_owner(frame, place, owner),
                TransportMode::Direct => {
                    let (outcome, direct) = self.emit_direct_rgba_at_with_stats(frame, place);
                    (outcome, ShmTransferStats::from(direct))
                }
            };
            encode_us = t_enc.elapsed().as_micros() as u64;
            result
        });
        let (outcome, transfer) = result.ok_or_else(|| {
            Error::transport("emit_frame_with_stats: GPU readback returned 0 bytes")
        })?;
        // The direct path reports its own write time (inside `encode_us`, which spans
        // hash, compress and write); SHM fills it through `write_transfer_stats`.
        let write_us = transfer.write_us;
        let total_us = t0.elapsed().as_micros() as u64;
        let kitty_bytes = pixel_count as u64; // approximation

        stats.version = NativePresentationStats::VERSION;
        stats.mode = NativePresentationStats::MODE_FINAL_FRAME;
        stats.rgba_bytes_read = 0;
        stats.kitty_bytes_emitted = kitty_bytes;
        stats.readback_us = readback_us;
        stats.encode_us = encode_us;
        stats.write_us = write_us;
        stats.total_us = total_us;
        stats.transport = transport_id;
        stats.flags =
            NativePresentationStats::FLAG_NATIVE_USED | NativePresentationStats::FLAG_VALID;
        write_transfer_stats(stats, transfer);
        if outcome.is_ok() && !owned {
            self.note_full_frame_emitted(pctx, target, image_id);
        }
        outcome
    }

    /// Delete a Kitty image by ID.
    pub(crate) fn delete_layer(
        &mut self,
        image_id: u32,
        stats: &mut NativePresentationStats,
    ) -> Result<()> {
        let t0 = Instant::now();
        self.frames.forget_image_frame(image_id);
        let escape = format!("\x1b_Ga=d,d=i,i={image_id},q=2;\x1b\\");
        let outcome = self.write(escape.as_bytes()).map_err(|e| {
            Error::transport(format!("delete_layer_native: stdout write failed: {e}"))
        });
        let total_us = t0.elapsed().as_micros() as u64;
        stats.version = NativePresentationStats::VERSION;
        stats.mode = NativePresentationStats::MODE_DELETE;
        stats.rgba_bytes_read = 0;
        stats.kitty_bytes_emitted = escape.len() as u64;
        stats.readback_us = 0;
        stats.encode_us = 0;
        stats.write_us = total_us;
        stats.total_us = total_us;
        stats.transport = self.mode.id();
        stats.flags =
            NativePresentationStats::FLAG_NATIVE_USED | NativePresentationStats::FLAG_VALID;
        outcome
    }

    // ─── Internal helpers ──────────────────────────────────────────────────

    /// Write an RGBA layer to SHM and emit the Kitty escape (the ring variant of
    /// `emit_shm_rgba_with_owner`, as the tests drive it).
    #[cfg(test)]
    pub(crate) fn emit_shm_rgba_at_with_stats(
        &mut self,
        frame: Frame<'_>,
        place: Placement,
    ) -> (Result<()>, ShmTransferStats) {
        self.emit_shm_rgba_with_owner(frame, place, None)
    }

    pub(crate) fn emit_shm_rgba_with_owner(
        &mut self,
        frame: Frame<'_>,
        place: Placement,
        owner: Option<&mut u64>,
    ) -> (Result<()>, ShmTransferStats) {
        let Frame { rgba, width, height } = frame;
        let Placement { image_id, col, row, z } = place;
        use crate::kitty::encoder::PixelPayload;
        use base64::engine::general_purpose::STANDARD as B64;
        use base64::Engine as _;

        // Same coalescing rule as direct: the terminal still shows the last frame
        // recorded for this image id, so an identical payload needs no ring slot,
        // copy or escape. Owned transfers must hand a handle to the caller, so
        // they never skip and drop the digest the new image makes stale.
        let compression = shm_compression_enabled();
        let t_shm = Instant::now();
        // A frame that is probably new is hashed while it is copied into its ring slot (one
        // pass over the pixels); the slot is released again if the digest says the terminal
        // already shows it. After a frame that was identical the next one probably is too, and
        // then hashing first spares the slot and the copy: that is the only case the old order
        // wins. Compressed payloads need the band hashes before they can be built.
        let mut fused = None;
        let digest = if owner.is_none() {
            let mut digest = None;
            if !compression && !self.frames.repeated_last(image_id) {
                let shm = self.shm().clone();
                match ShmLease::prepare_hashed(&shm, &mut self.zlib, rgba, width) {
                    Ok((lease, name, hashes)) => {
                        let hashed = payload_hash_banded(&hashes, width, height, col, row, z);
                        if self.frames.payload_unchanged(image_id, hashed) {
                            lease.cancel(&shm);
                            self.frames.note_repeat(image_id);
                            return (Ok(()), ShmTransferStats::default());
                        }
                        fused = Some((lease, name));
                        digest = Some(hashed);
                    }
                    // No slot is free, but an identical frame needs none: decide by hash.
                    Err(Error::ShmRingFull) => {}
                    Err(error) => return (Err(error), ShmTransferStats::default()),
                }
            }
            let digest = match digest {
                Some(digest) => digest,
                None => {
                    let hashed = payload_hash_banded(&self.zlib.scan(rgba, width), width, height, col, row, z);
                    if self.frames.payload_unchanged(image_id, hashed) {
                        self.frames.note_repeat(image_id);
                        return (Ok(()), ShmTransferStats::default());
                    }
                    hashed
                }
            };
            Some(digest)
        } else {
            self.frames.forget_payload(image_id);
            None
        };
        let mut stats = ShmTransferStats {
            raw_bytes: rgba.len() as u64,
            ..ShmTransferStats::default()
        };
        let existing_frame = self.frames.image_frame(image_id);
        let animation_frame = existing_frame
            .filter(|_| self.full_frames_may_animate() && !self.frames.needs_full_transmit(image_id, width, height));
        let t_compress = Instant::now();
        let encoded = PixelPayload::encode(rgba, compression);
        stats.compress_us = if compression {
            t_compress.elapsed().as_micros() as u64
        } else {
            0
        };
        stats.compressed = encoded.compressed();
        let payload = encoded.bytes();
        stats.payload_bytes = payload.len() as u64;
        let compression_param = encoded.parameter();
        let shm = self.shm().clone();
        let (lease, shm_name) = match fused {
            Some(prepared) => prepared,
            None => match ShmLease::prepare(&shm, &mut self.zlib, payload, owner.is_some()) {
                Ok(res) => res,
                Err(error) => return (Err(error), stats),
            },
        };
        stats.shm_prepare_us = t_shm.elapsed().as_micros() as u64;
        let name_b64 = B64.encode(shm_name.as_bytes());
        let data_len = payload.len();
        let quiet = if owner.is_some() { 1 } else { 2 };
        let (target_frame, escape) = if let Some(existing) = animation_frame {
            let (target_frame, compose_frame, is_replacement) =
                next_animation_frame(Some(existing));
            let frame_params = if is_replacement {
                format!("r={target_frame},c={compose_frame}")
            } else {
                format!("c={compose_frame}")
            };
            (
                Some(target_frame),
                format!(
                    "\x1b7\x1b[{};{}H\x1b_Ga=f,i={image_id},{frame_params},f=32,s={width},v={height},C=1,t=s{compression_param},S={data_len},q={quiet};{name_b64}\x1b\\\x1b_Ga=a,i={image_id},c={target_frame},q=2;\x1b\\\x1b8",
                    row.max(0) + 1,
                    col.max(0) + 1,
                ),
            )
        } else {
            (
                None,
                format!(
                    "\x1b7\x1b[{};{}H\x1b_Ga=d,d=i,i={image_id},q=2;\x1b\\\x1b_Ga=t,f=32,s={width},v={height},i={image_id},C=1,t=s{compression_param},S={data_len},q={quiet};{name_b64}\x1b\\\x1b_Ga=p,i={image_id},p=1,C=1,q=2;\x1b\\\x1b8",
                    row.max(0) + 1,
                    col.max(0) + 1,
                ),
            )
        };
        let t_write = Instant::now();
        let write_result = self.write(escape.as_bytes());
        stats.write_us = t_write.elapsed().as_micros() as u64;
        match write_result {
            Ok(()) => {
                lease.publish(&shm, owner);
                self.frames.record_image_frame(image_id, target_frame);
                self.frames.record_image_geometry(image_id, width, height);
                if let Some(digest) = digest {
                    self.frames.record_payload(image_id, digest);
                }
                (Ok(()), stats)
            }
            Err(e) => {
                lease.cancel(&shm);
                (
                    Err(Error::transport(format!("emit_shm_rgba: stdout write failed: {e}"))),
                    stats,
                )
            }
        }
    }

    /// Emit a region patch (Kitty animation frame protocol `a=f`). Not reachable from the public API; kept and covered by tests as the region-update building block.
    #[allow(dead_code, clippy::too_many_arguments)]
    pub(crate) fn emit_region_rgba_with_stats(
        &mut self,
        rgba: &[u8],
        image_id: u32,
        rx: u32,
        ry: u32,
        rw: u32,
        rh: u32,
        mode: TransportMode,
    ) -> (Result<()>, ShmTransferStats) {
        use crate::kitty::encoder::PixelPayload;
        use base64::engine::general_purpose::STANDARD as B64;
        use base64::Engine as _;

        let mut stats = ShmTransferStats {
            raw_bytes: rgba.len() as u64,
            ..ShmTransferStats::default()
        };
        let existing_frame = self.frames.image_frame(image_id);
        let frame_id = existing_frame.unwrap_or(2);
        let compression = mode != TransportMode::Shm || shm_compression_enabled();
        let t_compress = Instant::now();
        let encoded = PixelPayload::encode(rgba, compression);
        stats.compress_us = if compression {
            t_compress.elapsed().as_micros() as u64
        } else {
            0
        };
        stats.compressed = encoded.compressed();
        let payload = encoded.bytes();
        stats.payload_bytes = payload.len() as u64;
        let compression_param = encoded.parameter();
        let previous_frame = frame_id.saturating_sub(1);
        let meta = format!(
            "a=f,i={image_id},r={frame_id},c={previous_frame},x={rx},y={ry},s={rw},v={rh},f=32,X=1{compression_param},q=2"
        );
        let control = format!("\x1b_Ga=a,i={image_id},c={frame_id},q=2;\x1b\\");

        let shm = (mode == TransportMode::Shm).then(|| self.shm().clone());
        let (escape, shm_slot) = if let Some(shm) = &shm {
            // SHM mode for region patch
            let t_shm = Instant::now();
            let (slot_index, shm_name) = match lock_shm(shm).prepare_ring(payload) {
                Ok(res) => res,
                Err(_) => {
                    return (Err(Error::transport("emit_region_rgba: SHM ring unavailable")), stats)
                }
            };
            stats.shm_prepare_us = t_shm.elapsed().as_micros() as u64;
            let name_b64 = B64.encode(shm_name.as_bytes());
            let prefix = if existing_frame.is_none() {
                format!("\x1b_Ga=d,d=i,i={image_id},q=2;\x1b\\")
            } else {
                String::new()
            };
            let data_len = payload.len();
            (
                format!("{prefix}\x1b_G{meta},t=s,S={data_len};{name_b64}\x1b\\{control}"),
                Some(slot_index),
            )
        } else {
            // Direct mode
            let b64 = B64.encode(payload);
            let prefix = if existing_frame.is_none() {
                format!("\x1b_Ga=d,d=i,i={image_id},q=2;\x1b\\")
            } else {
                String::new()
            };
            (format!("{prefix}\x1b_G{meta};{b64}\x1b\\{control}"), None)
        };

        let t_write = Instant::now();
        match self.write(escape.as_bytes()) {
            Ok(()) => {
                if let (Some(shm), Some(slot_index)) = (&shm, shm_slot) {
                    lock_shm(shm).ring_mark_in_flight(slot_index);
                }
                self.frames.record_image_frame(image_id, Some(frame_id));
                stats.write_us = t_write.elapsed().as_micros() as u64;
                (Ok(()), stats)
            }
            Err(e) => {
                if let (Some(shm), Some(slot_index)) = (&shm, shm_slot) {
                    lock_shm(shm).ring_fail_closed(slot_index);
                }
                stats.write_us = t_write.elapsed().as_micros() as u64;
                (
                    Err(Error::transport(format!("emit_region_rgba: stdout write failed: {e}"))),
                    stats,
                )
            }
        }
    }
}

/// Resolve (width, height) from a target handle.
///
/// Returns `None` if the handle is invalid (not in registry).
pub(super) fn resolve_target_dims(pctx: &PaintContext, target: u64) -> Option<(u32, u32)> {
    if target == 0 {
        // Default singleton target: use the wgpu surface size.
        // Phase 2b: return the singleton target's dimensions if available.
        // For now return None (caller must pass a valid non-zero handle).
        return None;
    }
    let rec = pctx.targets.get(target)?;
    Some((rec.width, rec.height))
}

/// Read a full target and consume packed RGBA bytes while the GPU readback
/// buffer is mapped.
pub(super) fn do_readback_with<R, F>(
    pctx: &mut PaintContext,
    target: u64,
    width: u32,
    height: u32,
    callback: F,
) -> Option<R>
where
    F: FnOnce(&[u8]) -> R,
{
    use crate::composite::readback::{consume_staging_slot, submit_readback_gpu_pass};

    let device_ptr: *const wgpu::Device = &pctx.wgpu.device;
    let queue_ptr: *const wgpu::Queue = &pctx.wgpu.queue;
    let pipeline_ptr: *const wgpu::ComputePipeline = pctx.wgpu.pipelines.unpremultiply_pack();
    let bgl_ptr: *const wgpu::BindGroupLayout = pctx.wgpu.pipelines.unpremultiply_bgl();

    let path = pctx.wgpu.readback_path;
    let rec = pctx.targets.get_mut(target)?;
    let slot = rec.advance_staging_slot();
    let (storage_buf, staging_buf, bind_group) =
        rec.ensure_readback_buffers(unsafe { &*device_ptr }, unsafe { &*bgl_ptr }, path)?;
    let storage_ptr: *const wgpu::Buffer = storage_buf;
    let staging_ptr: *const wgpu::Buffer = staging_buf;
    let bg_ptr: *const wgpu::BindGroup = bind_group;

    let needed = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;

    let rx = unsafe {
        submit_readback_gpu_pass(
            &*device_ptr,
            &*queue_ptr,
            &*pipeline_ptr,
            &*bg_ptr,
            &*storage_ptr,
            &*staging_ptr,
            path,
            width,
            height,
        )?
    };

    rec.staging_mapped[slot] = true;
    let res = unsafe {
        consume_staging_slot(
            &*device_ptr,
            &*staging_ptr,
            rx,
            needed,
            callback,
        )
    };
    rec.staging_mapped[slot] = false;
    res
}


// ─── Unit tests ────────────────────────────────────────────────────────────

#[cfg(test)]
#[path = "transport_tests.rs"]
mod tests;
