// native/vexart-core/src/paint/command.rs
// The paint command buffer: a caller-owned, reusable list of instance batches ready for
// the GPU. `decode` fills it from the packed wire format; `Context::submit` draws it.
//
// The staging bytes are exactly what the render pass uploads to the vertex buffer: each
// batch starts on a 16-byte boundary and holds whole instances of one kind. `clear` keeps
// the allocations, so a buffer reused every frame does not allocate once warmed up.

use crate::error::{Error, Result};
use crate::wire;

/// Byte alignment of every batch start inside the staging bytes (and in the vertex buffer).
pub(crate) const BATCH_ALIGNMENT: usize = 16;

/// A run of consecutive instances of one command kind, drawn by one draw call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Batch {
    pub(crate) kind: u16,
    pub(crate) count: u32,
    /// Start of the batch in the staging bytes (a multiple of `BATCH_ALIGNMENT`).
    pub(crate) offset: usize,
    /// `count * stride` bytes.
    pub(crate) len: usize,
}

/// What `CommandBuffer::decode` found besides the commands themselves.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DecodeInfo {
    /// The wire buffer ended before its header's command count: the complete commands
    /// were kept, the rest dropped. Not an error, but worth reporting.
    pub truncated: bool,
}

/// A frame's worth of paint commands, already laid out for upload.
#[derive(Debug, Clone, Default)]
pub struct CommandBuffer {
    staging: Vec<u8>,
    batches: Vec<Batch>,
}

impl CommandBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    /// An empty buffer with room for `bytes` of instance data.
    pub fn with_capacity(bytes: usize) -> Self {
        Self { staging: Vec::with_capacity(bytes), batches: Vec::new() }
    }

    /// Drop every command, keeping the allocations.
    pub fn clear(&mut self) {
        self.staging.clear();
        self.batches.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.batches.is_empty()
    }

    /// Number of batches (draw calls plus scissor changes).
    pub fn batch_count(&self) -> usize {
        self.batches.len()
    }

    /// Bytes of instance data staged for upload (including alignment padding).
    pub fn staged_bytes(&self) -> usize {
        self.staging.len()
    }

    pub(crate) fn batches(&self) -> &[Batch] {
        &self.batches
    }

    pub(crate) fn staging(&self) -> &[u8] {
        &self.staging
    }

    /// Append `payload` as a new batch of `count` instances of `kind`, aligned.
    fn push_batch(&mut self, kind: u16, count: u32, payload: &[u8]) {
        let aligned = (self.staging.len() + (BATCH_ALIGNMENT - 1)) & !(BATCH_ALIGNMENT - 1);
        self.staging.resize(aligned, 0);
        self.staging.extend_from_slice(payload);
        self.batches.push(Batch { kind, count, offset: aligned, len: payload.len() });
    }

    /// Replace the contents with the commands of a packed paint graph (`wire` format).
    ///
    /// Kinds 9 and 10 (images) are rejected: images go through the composite path. Kind
    /// 11 and kinds above 22 are skipped, as are kinds without an instance stride and
    /// empty payloads. A payload with a trailing partial instance is cut to whole
    /// instances. A buffer shorter than its header claims is `truncated`, not an error.
    pub fn decode(&mut self, wire_bytes: &[u8]) -> Result<DecodeInfo> {
        self.clear();
        if wire_bytes.is_empty() {
            return Ok(DecodeInfo::default());
        }
        let header = wire::parse_header(wire_bytes)
            .map_err(|reason| Error::invalid(format!("paint_dispatch: {reason}")))?;
        if header.cmd_count == 0 {
            return Ok(DecodeInfo::default());
        }

        // Per-command prefix (8 bytes): u16 kind | u16 flags | u32 payload_bytes.
        let mut offset = 16usize;
        let body_end = 16 + header.payload_bytes as usize;
        let mut truncated = false;
        for _ in 0..header.cmd_count {
            if offset + 8 > wire_bytes.len() {
                truncated = true;
                break;
            }
            let kind = u16::from_le_bytes([wire_bytes[offset], wire_bytes[offset + 1]]);
            let payload_bytes = u32::from_le_bytes([
                wire_bytes[offset + 4],
                wire_bytes[offset + 5],
                wire_bytes[offset + 6],
                wire_bytes[offset + 7],
            ]) as usize;
            offset += 8;

            if kind == 9 || kind == 10 {
                return Err(Error::invalid(
                    "paint_dispatch: image commands (kinds 9, 10) are prohibited in geometry paint graph; use composite image layers (vexart_composite_render_image_layer)",
                ));
            }

            let payload_end = offset + payload_bytes;
            if payload_end > wire_bytes.len() || payload_end > body_end {
                truncated = true;
                break;
            }
            let payload = &wire_bytes[offset..payload_end];
            offset = payload_end;

            // Kind 11 is the retired glyph slot and kinds above 22 are future: skip.
            if kind == 11 || kind > 22 || payload.is_empty() {
                continue;
            }
            let stride = wire::stride_of(kind);
            if stride == 0 {
                continue;
            }
            let count = (payload.len() / stride) as u32;
            if count == 0 {
                continue;
            }
            self.push_batch(kind, count, &payload[..count as usize * stride]);
        }
        Ok(DecodeInfo { truncated })
    }
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
