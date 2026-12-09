// Direct Kitty graphics emission (chunked base64 inline escapes) written to the
// context's output sink.

use std::io::Write;
use std::time::Instant;

use crate::error::{Error, Result};
use crate::kitty::encoder::{ChunkStream, Framing};
use super::frame_cache::{next_animation_frame, payload_hash_banded};
use super::{Frame, Placement, Transport, DIRECT_FLUSH_BYTES};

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
            .filter(|_| self.full_frames_may_animate() && !self.frames.needs_full_transmit(image_id, width, height));
        let full_transmit = animation_frame.is_none();
        let bands = self.zlib.scan(rgba, width);
        let digest = payload_hash_banded(&bands, width, height, col, row, z);
        if self.frames.payload_unchanged(image_id, digest) {
            return (Ok(()), DirectEmitStats::default());
        }
        let mut stats = DirectEmitStats {
            raw_bytes: rgba.len() as u64,
            ..DirectEmitStats::default()
        };
        let t_compress = Instant::now();
        // Compress the bands that changed (this is the cache lookup and the parallel zlib).
        // The stream stays in pieces: nothing below ever holds the whole compressed frame,
        // or its base64, in one buffer.
        let compressed = self.zlib.resolve(rgba, &bands);
        stats.compress_us = t_compress.elapsed().as_micros() as u64;
        // Compression is optional: when it fails the raw pixels are a valid payload.
        let (compression, payload_bytes) = match &compressed {
            Ok(stream) => (",o=z", stream.len()),
            Err(_) => ("", rgba.len()),
        };
        stats.payload_bytes = payload_bytes as u64;
        stats.compressed = compressed.is_ok();

        let row = row.max(0) + 1;
        let col = col.max(0) + 1;
        // Escapes are built in one reusable buffer and written when it fills (a typical frame
        // is a single write), so a frame costs at most `DIRECT_FLUSH_BYTES` of escape memory.
        let mut escaped = std::mem::take(&mut self.direct_buf);
        escaped.clear();
        let _ = write!(escaped, "\x1b7\x1b[{row};{col}H");
        if full_transmit {
            let _ = write!(escaped, "\x1b_Ga=d,d=i,i={image_id},q=2;\x1b\\");
        }
        let (framing, target_frame) = match animation_frame {
            Some(existing) => {
                let (target_frame, compose_frame, is_replacement) =
                    next_animation_frame(Some(existing));
                let framing = Framing::Animation {
                    width,
                    height,
                    image_id,
                    target_frame,
                    compose_frame,
                    is_replacement,
                };
                (framing, Some(target_frame))
            }
            None => (Framing::Transmit { width, height, image_id }, None),
        };
        let mut write_us = 0u64;
        let mut drain = |buf: &mut Vec<u8>| -> std::io::Result<()> {
            let t_write = Instant::now();
            let written = self.writer.write_all(buf);
            write_us += t_write.elapsed().as_micros() as u64;
            buf.clear();
            written
        };
        let mut chunks = ChunkStream::new(framing, compression);
        let streamed = match &compressed {
            Ok(stream) => stream
                .pieces()
                .try_for_each(|piece| chunks.push(piece, &mut escaped, DIRECT_FLUSH_BYTES, &mut drain)),
            Err(_) => rgba
                .chunks(DIRECT_FLUSH_BYTES)
                .try_for_each(|piece| chunks.push(piece, &mut escaped, DIRECT_FLUSH_BYTES, &mut drain)),
        };
        chunks.finish(&mut escaped);
        escaped.extend_from_slice(b"\x1b8");
        let written = streamed.and_then(|()| drain(&mut escaped));
        stats.write_us = write_us;
        // Keep the buffer for the next frame, but not the high-water mark of a huge one.
        escaped.shrink_to(DIRECT_FLUSH_BYTES * 2);
        self.direct_buf = escaped;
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
