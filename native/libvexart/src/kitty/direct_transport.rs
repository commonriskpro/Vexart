// Direct stdout Kitty graphics emission (chunked base64 inline escapes).

#[cfg(test)]
use std::cell::{Cell, RefCell};

use std::io::Write;
use std::time::Instant;

use crate::kitty::band_zlib::BandHashes;
use crate::kitty::encoder::{
    append_animation_frame_direct, append_frame_direct, escape_capacity, PixelPayload,
};
use crate::kitty::writer::write_to_stdout;
use super::frame_cache::{
    image_frame, needs_full_transmit, next_animation_frame, payload_hash_banded,
    payload_unchanged, record_image_frame, record_image_geometry, record_payload,
};
use crate::ffi::error::set_last_error;
use crate::ffi::panic::{ERR_KITTY_TRANSPORT, OK};

thread_local! {
    // Test-only failure injection keeps output-path retry tests independent of
    // the process stdout used by the native transport.
    #[cfg(test)]
    pub static FORCE_WRITE_FAILURE: Cell<bool> = const { Cell::new(false) };
    // Test-only capture: when set, writes append here instead of reaching stdout,
    // so tests can decode exactly what the terminal would have received.
    #[cfg(test)]
    pub static CAPTURED_WRITES: RefCell<Option<Vec<Vec<u8>>>> = const { RefCell::new(None) };
}

#[inline]
pub fn write_transport(data: &[u8]) -> std::io::Result<()> {
    #[cfg(test)]
    if FORCE_WRITE_FAILURE.with(|failure| failure.get()) {
        return Err(std::io::Error::other("forced transport write failure"));
    }
    #[cfg(test)]
    if let Some(captured) = CAPTURED_WRITES.with(|writes| {
        writes.borrow_mut().as_mut().map(|writes| writes.push(data.to_vec()))
    }) {
        return Ok(captured);
    }
    write_to_stdout(data)
}

/// What a direct emit measured. All zero when the frame was skipped as identical
/// to the one the terminal already shows.
#[derive(Clone, Copy, Debug, Default)]
pub struct DirectEmitStats {
    pub compress_us: u64,
    pub write_us: u64,
    pub raw_bytes: u64,
    /// Compressed (or raw, if compression failed) bytes before base64.
    pub payload_bytes: u64,
    pub compressed: bool,
}

/// Emit already-read RGBA data using direct mode (encode → stdout).
pub fn emit_direct_inner(rgba: &[u8], width: u32, height: u32, image_id: u32) -> i32 {
    emit_direct_rgba_at(rgba, width, height, image_id, 0, 0, 0)
}

pub fn emit_direct_rgba_at(
    rgba: &[u8],
    width: u32,
    height: u32,
    image_id: u32,
    col: i32,
    row: i32,
    z: i32,
) -> i32 {
    emit_direct_rgba_at_with_stats(rgba, width, height, image_id, col, row, z).0
}

/// Direct emit with measurements. One scan of the pixels yields the band hashes
/// that serve both the dedup digest and the compressed-band cache; the whole
/// escape sequence (cursor save/position, stale delete, image chunks, restore)
/// is built in a single buffer and written once.
pub fn emit_direct_rgba_at_with_stats(
    rgba: &[u8],
    width: u32,
    height: u32,
    image_id: u32,
    col: i32,
    row: i32,
    z: i32,
) -> (i32, DirectEmitStats) {
    let existing_frame = image_frame(image_id);
    let animation_frame = existing_frame.filter(|_| !needs_full_transmit(image_id, width, height));
    let full_transmit = animation_frame.is_none();
    let bands = BandHashes::scan(rgba, width);
    let digest = payload_hash_banded(&bands, width, height, col, row, z);
    if payload_unchanged(image_id, digest) {
        return (OK, DirectEmitStats::default());
    }
    let mut stats = DirectEmitStats {
        raw_bytes: rgba.len() as u64,
        ..DirectEmitStats::default()
    };
    let t_compress = Instant::now();
    let payload = PixelPayload::encode_banded(rgba, &bands);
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
    let written = write_transport(&escaped);
    stats.write_us = t_write.elapsed().as_micros() as u64;
    match written {
        Ok(()) => {
            record_image_frame(image_id, target_frame);
            record_image_geometry(image_id, width, height);
            record_payload(image_id, digest);
            (OK, stats)
        }
        Err(e) => {
            set_last_error(format!("emit_direct_rgba_at: stdout write failed: {e}"));
            (ERR_KITTY_TRANSPORT, stats)
        }
    }
}
