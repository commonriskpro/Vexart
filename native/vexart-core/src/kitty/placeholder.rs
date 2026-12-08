//! Kitty Unicode-placeholder presentation for tmux passthrough.
//!
//! Graphics APCs are sent through tmux's DCS passthrough one command at a
//! time. The visible part of a frame is ordinary UTF-8 text: U+10EEEE plus
//! row/column/high-image-id combining marks and a true-colour foreground.
//! This lets tmux (and applications inside it) retain and redraw the image
//! cells without understanding the graphics protocol.

#[path = "placeholder_grid.rs"]
pub(crate) mod placeholder_grid;
#[path = "placeholder_apc.rs"]
pub(crate) mod placeholder_apc;

pub(crate) use placeholder_apc::{assemble_shm_output, delete_apc, encode_shm_upload_apc};
#[cfg(test)]
pub(crate) use placeholder_apc::{assemble_output_for_image, encode_upload_apcs};
pub(crate) use placeholder_grid::{encode_grid, validate_dimensions};

#[cfg(test)]
pub(super) use crate::kitty::diacritics::ROW_COLUMN_DIACRITICS;
#[cfg(test)]
pub(super) use base64::engine::general_purpose::STANDARD as B64;
#[cfg(test)]
pub(super) use base64::Engine;

use std::time::Instant;

use super::shm::lock_shm;
use super::transport::{do_readback_with, resolve_target_dims, Transport};
use super::writer::wrap_tmux_apc;
use crate::error::{Error, Result};
use crate::paint::PaintContext;
use crate::types::NativePresentationStats;

#[derive(Debug, Default)]
struct ShmEmitOutcome {
    result: Option<Error>,
    handle: u64,
    kitty_bytes: u64,
    readback_us: u64,
    encode_us: u64,
    write_us: u64,
    shm_prepare_us: u64,
    raw_bytes: u64,
    payload_bytes: u64,
}

/// Validated parameters of one tmux placeholder SHM upload.
///
/// On the C ABI they arrive as five native-endian `u32`: image ID, virtual-placement
/// token, cell columns, cell rows and a boolean grid-emission flag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlaceholderParams {
    pub(crate) image_id: u32,
    pub(crate) placement_id: u32,
    pub(crate) cols: u32,
    pub(crate) rows: u32,
    pub(crate) emit_grid: bool,
}

impl PlaceholderParams {
    /// Number of `u32` words in the packed C form.
    pub const WORDS: usize = 5;

    /// Parse the packed form. `None` stands for a null pointer or a wrong byte length.
    pub fn from_words(words: Option<&[u32; 5]>) -> Result<Self> {
        let expected_params_len = 5 * std::mem::size_of::<u32>() as u32;
        let Some(slice) = words else {
            return Err(Error::invalid(format!(
                "placeholder SHM params must be non-null and exactly {expected_params_len} bytes"
            )));
        };
        let [image_id, placement_id, cols, rows, emit_grid] = *slice;
        if image_id == 0 || placement_id == 0 {
            return Err(Error::invalid(
                "placeholder SHM image and placement IDs must be non-zero",
            ));
        }
        if emit_grid > 1 {
            return Err(Error::invalid(
                "placeholder SHM grid-emission flag must be 0 or 1",
            ));
        }
        Ok(Self {
            image_id,
            placement_id,
            cols,
            rows,
            emit_grid: emit_grid != 0,
        })
    }
}

#[derive(Copy, Clone)]
enum ShmBackend {
    Native,
    Ring,
}

fn write_shm_stats(stats: &mut NativePresentationStats, outcome: &ShmEmitOutcome, total_us: u64) {
    stats.version = NativePresentationStats::VERSION;
    stats.mode = NativePresentationStats::MODE_FINAL_FRAME;
    stats.rgba_bytes_read = 0;
    stats.kitty_bytes_emitted = outcome.kitty_bytes;
    stats.readback_us = outcome.readback_us;
    stats.encode_us = outcome.encode_us;
    stats.write_us = outcome.write_us;
    stats.total_us = total_us;
    stats.transport = NativePresentationStats::TRANSPORT_SHM;
    stats.flags = NativePresentationStats::FLAG_NATIVE_USED;
    if outcome.result.is_none() {
        stats.flags |= NativePresentationStats::FLAG_VALID;
    }
    stats.compress_us = 0;
    stats.shm_prepare_us = outcome.shm_prepare_us;
    stats.raw_bytes = outcome.raw_bytes;
    stats.payload_bytes = outcome.payload_bytes;
}

impl Transport {
    #[allow(clippy::too_many_arguments)]
    fn emit_shm_readback(
        &mut self,
        rgba: &[u8],
        width: u32,
        height: u32,
        params: &PlaceholderParams,
        expected_len: usize,
        readback_us: u64,
        backend: ShmBackend,
    ) -> ShmEmitOutcome {
        let raw_bytes = rgba.len() as u64;
        if rgba.len() != expected_len {
            return ShmEmitOutcome {
                result: Some(Error::transport(format!(
                    "placeholder SHM readback length {} does not match target RGBA size {expected_len}",
                    rgba.len()
                ))),
                readback_us,
                raw_bytes,
                ..ShmEmitOutcome::default()
            };
        }

        let t_grid = Instant::now();
        let grid = match params
            .emit_grid
            .then(|| encode_grid(params.image_id, params.cols, params.rows))
            .transpose()
        {
            Ok(grid) => grid,
            Err(error) => {
                return ShmEmitOutcome {
                    result: Some(Error::transport(format!(
                        "placeholder SHM grid encoding failed: {error}"
                    ))),
                    readback_us,
                    encode_us: t_grid.elapsed().as_micros() as u64,
                    raw_bytes,
                    ..ShmEmitOutcome::default()
                };
            }
        };
        let grid_encode_us = t_grid.elapsed().as_micros() as u64;

        let t_prepare = Instant::now();
        let shm = self.shm().clone();
        let prepared = {
            let mut state = lock_shm(&shm);
            match backend {
                ShmBackend::Native => state.prepare_native(rgba).map(|(handle, name)| (handle, name, false)),
                ShmBackend::Ring => state
                    .prepare_ring(rgba)
                    .map(|(slot_index, name)| (slot_index as u64, name, true)),
            }
        };
        let (handle, name, is_ring) = match prepared {
            Ok(res) => res,
            Err(error) => {
                return ShmEmitOutcome {
                    result: Some(error),
                    readback_us,
                    encode_us: grid_encode_us,
                    shm_prepare_us: t_prepare.elapsed().as_micros() as u64,
                    raw_bytes,
                    ..ShmEmitOutcome::default()
                };
            }
        };
        let shm_prepare_us = t_prepare.elapsed().as_micros() as u64;

        let t_encode = Instant::now();
        let upload_apc = encode_shm_upload_apc(
            &name,
            rgba.len(),
            width,
            height,
            params.image_id,
            params.placement_id,
            params.cols,
            params.rows,
        );
        let output = assemble_shm_output(&upload_apc, grid.as_deref());
        let encode_us = grid_encode_us + t_encode.elapsed().as_micros() as u64;
        let t_write = Instant::now();
        self.placeholders.insert(params.image_id);
        let write_result = self.write(&output);
        let write_us = t_write.elapsed().as_micros() as u64;
        match write_result {
            Ok(()) => {
                if is_ring {
                    lock_shm(&shm).ring_mark_in_flight(handle as usize);
                }
                ShmEmitOutcome {
                    result: None,
                    handle,
                    kitty_bytes: output.len() as u64,
                    readback_us,
                    encode_us,
                    write_us,
                    shm_prepare_us,
                    raw_bytes,
                    payload_bytes: rgba.len() as u64,
                }
            }
            Err(error) => {
                let _ = self.write(&wrap_tmux_apc(&delete_apc(params.image_id)));
                self.placeholders.remove(&params.image_id);
                if is_ring {
                    lock_shm(&shm).ring_fail_closed(handle as usize);
                } else {
                    let _ = lock_shm(&shm).release(handle, true);
                }
                ShmEmitOutcome {
                    result: Some(Error::transport(format!(
                        "placeholder SHM stdout write failed: {error}"
                    ))),
                    readback_us,
                    encode_us,
                    write_us,
                    shm_prepare_us,
                    raw_bytes,
                    payload_bytes: rgba.len() as u64,
                    ..ShmEmitOutcome::default()
                }
            }
        }
    }

    /// Shared body of the two placeholder emitters: validate, read back, upload.
    fn emit_placeholder_shm(
        &mut self,
        pctx: &mut PaintContext,
        target: u64,
        parsed: &PlaceholderParams,
        backend: ShmBackend,
        stats: &mut NativePresentationStats,
    ) -> Result<u64> {
        let total_start = Instant::now();
        let (width, height) = resolve_target_dims(pctx, target).ok_or_else(|| {
            Error::transport(format!("placeholder SHM: invalid target handle {target}"))
        })?;
        let expected_len = validate_dimensions(width, height, parsed.cols, parsed.rows)
            .map_err(|error| Error::invalid(format!("placeholder SHM: {error}")))?;

        let readback_start = Instant::now();
        let outcome = do_readback_with(pctx, target, width, height, |rgba| {
            self.emit_shm_readback(
                rgba,
                width,
                height,
                parsed,
                expected_len,
                readback_start.elapsed().as_micros() as u64,
                backend,
            )
        });
        let Some(outcome) = outcome else {
            let error = Error::transport("placeholder SHM: GPU readback returned no bytes");
            let outcome = ShmEmitOutcome {
                result: Some(error.clone()),
                ..ShmEmitOutcome::default()
            };
            write_shm_stats(stats, &outcome, total_start.elapsed().as_micros() as u64);
            return Err(error);
        };
        write_shm_stats(stats, &outcome, total_start.elapsed().as_micros() as u64);
        match outcome.result {
            Some(error) => Err(error),
            None => Ok(outcome.handle),
        }
    }

    /// Emit a full GPU target through tmux using one Kitty POSIX-SHM upload.
    ///
    /// The returned handle remains registered until the caller observes
    /// `shm_is_consumed` and releases it.
    pub(crate) fn emit_placeholder_shm_frame(
        &mut self,
        pctx: &mut PaintContext,
        target: u64,
        params: &PlaceholderParams,
        stats: &mut NativePresentationStats,
    ) -> Result<u64> {
        self.emit_placeholder_shm(pctx, target, params, ShmBackend::Native, stats)
    }

    /// Emit a full GPU target through tmux using the fixed SHM ring buffer with backpressure.
    pub(crate) fn emit_placeholder_shm_ring(
        &mut self,
        pctx: &mut PaintContext,
        target: u64,
        params: &PlaceholderParams,
        stats: &mut NativePresentationStats,
    ) -> Result<()> {
        self.emit_placeholder_shm(pctx, target, params, ShmBackend::Ring, stats)
            .map(|_| ())
    }

    /// Delete only a placeholder image successfully owned by this transport.
    ///
    /// The uppercase `d=I` action removes the image data as well as its virtual
    /// placement. Unknown IDs are a no-op so another Kitty client cannot be
    /// accidentally deleted. Ownership is removed only after the write succeeds.
    pub(crate) fn delete_placeholder(&mut self, image_id: u32) -> Result<()> {
        if image_id == 0 {
            return Err(Error::invalid("placeholder image id must be non-zero"));
        }
        if !self.placeholders.contains(&image_id) {
            return Ok(());
        }
        let escaped = wrap_tmux_apc(&delete_apc(image_id));
        self.write(&escaped).map_err(|error| {
            Error::transport(format!("placeholder delete stdout write failed: {error}"))
        })?;
        self.placeholders.remove(&image_id);
        Ok(())
    }
}

#[cfg(test)]
#[path = "placeholder_tests.rs"]
mod tests;
