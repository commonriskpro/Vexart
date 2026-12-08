// Direct Kitty graphics emission (chunked base64 inline escapes) written to the
// context's output sink.

use std::io::Write;
use std::time::Instant;

use crate::error::{Error, Result};
use crate::kitty::band_zlib::BandHashes;
use crate::kitty::encoder::{
    append_animation_frame_direct, append_frame_direct, escape_capacity, PixelPayload,
};
use super::frame_cache::{next_animation_frame, payload_hash_banded};
use super::{Frame, Placement, Transport};

/// What a direct emit measured. All zero when the frame was skipped as identical
/// to the one the terminal already shows.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct DirectEmitStats {
    pub(crate) compress_us: u64,
    pub(crate) write_us: u64,
    pub(crate) raw_bytes: u64,
    /// Compressed (or raw, if compression failed) bytes before base64.
    pub(crate) payload_bytes: u64,
    pub(crate) compressed: bool,
}

impl Transport {
    /// Emit already-read RGBA data using direct mode (encode → sink).
    #[cfg(test)]
    pub(crate) fn emit_direct_rgba_at(&mut self, frame: Frame<'_>, place: Placement) -> Result<()> {
        self.emit_direct_rgba_at_with_stats(frame, place).0
    }

    /// Direct emit with measurements. One scan of the pixels yields the band hashes
    /// that serve both the dedup digest and the compressed-band cache; the whole
    /// escape sequence (cursor save/position, stale delete, image chunks, restore)
    /// is built in a single buffer and written once.
    pub(crate) fn emit_direct_rgba_at_with_stats(
        &mut self,
        frame: Frame<'_>,
        place: Placement,
    ) -> (Result<()>, DirectEmitStats) {
        let Frame { rgba, width, height } = frame;
        let Placement { image_id, col, row, z } = place;
        let existing_frame = self.frames.image_frame(image_id);
        let animation_frame = existing_frame
            .filter(|_| !self.frames.needs_full_transmit(image_id, width, height));
        let full_transmit = animation_frame.is_none();
        let bands = BandHashes::scan(rgba, width);
        let digest = payload_hash_banded(&bands, width, height, col, row, z);
        if self.frames.payload_unchanged(image_id, digest) {
            return (Ok(()), DirectEmitStats::default());
        }
        let mut stats = DirectEmitStats {
            raw_bytes: rgba.len() as u64,
            ..DirectEmitStats::default()
        };
        let t_compress = Instant::now();
        let payload = PixelPayload::encode_banded(rgba, &bands, &mut self.zlib);
        stats.compress_us = t_compress.elapsed().as_micros() as u64;
        stats.payload_bytes = payload.bytes().len() as u64;
        stats.compressed = payload.compressed();

        let row = row.max(0) + 1;
        let col = col.max(0) + 1;
        let mut escaped = Vec::with_capacity(escape_capacity(&payload, 48) + 96);
        let _ = write!(escaped, "\x1b7\x1b[{row};{col}H");
        if full_transmit {
            let _ = write!(escaped, "\x1b_Ga=d,d=i,i={image_id},q=2;\x1b\\");
        }
        let target_frame = if let Some(existing) = animation_frame {
            let (target_frame, compose_frame, is_replacement) =
                next_animation_frame(Some(existing));
            append_animation_frame_direct(
                &mut escaped,
                &payload,
                width,
                height,
                image_id,
                target_frame,
                compose_frame,
                is_replacement,
            );
            Some(target_frame)
        } else {
            append_frame_direct(&mut escaped, &payload, width, height, image_id);
            None
        };
        escaped.extend_from_slice(b"\x1b8");

        let t_write = Instant::now();
        let written = self.write(&escaped);
        stats.write_us = t_write.elapsed().as_micros() as u64;
        match written {
            Ok(()) => {
                self.frames.record_image_frame(image_id, target_frame);
                self.frames.record_image_geometry(image_id, width, height);
                self.frames.record_payload(image_id, digest);
                (Ok(()), stats)
            }
            Err(e) => (
                Err(Error::transport(format!("emit_direct_rgba_at: stdout write failed: {e}"))),
                stats,
            ),
        }
    }
}
