// native/vexart-core/src/kitty/encoder.rs
// zlib compress → base64 encode → Kitty escape-sequence assembly.
// Phase 2b Slice 3, task 3.1. Per REQ-2B-101/103.
//
// Kitty direct-mode chunking (4096-byte base64 chunks):
//   First frame:   \x1b_Ga=T,f=32,s={w},v={h},i={id},p=1,C=1,o=z,m=1;{b64}\x1b\\
//   Middle chunks: \x1b_Gm=1;{b64}\x1b\\
//   Last chunk:   \x1b_Gm=0;{b64}\x1b\\
//   Updates use animation frames (`a=f` + `a=a`) so the visible frame stays
//   on screen while a new payload is uploaded.
//
// The first frame is a complete transmit-and-place command. Subsequent updates
// use the animation protocol so the previous frame remains visible during upload.

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use flate2::write::ZlibEncoder;
use flate2::Compression;
use std::io::Write;

const CHUNK_SIZE: usize = 4096;
const RAW_CHUNK_SIZE: usize = 3072;

/// Compress RGBA bytes with zlib (deflate) and return the compressed bytes.
pub(crate) fn compress_rgba(rgba: &[u8]) -> Result<Vec<u8>, std::io::Error> {
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::fast());
    enc.write_all(rgba)?;
    enc.finish()
}

/// The wire encoding travels with its bytes; headers never infer it from size.
pub(crate) enum PixelPayload<'a> {
    Raw(&'a [u8]),
    Zlib(Vec<u8>),
}

impl<'a> PixelPayload<'a> {
    pub(crate) fn encode(rgba: &'a [u8], compress: bool) -> Self {
        if !compress {
            return Self::Raw(rgba);
        }
        match compress_rgba(rgba) {
            Ok(bytes) => Self::Zlib(bytes),
            // Compression is optional; the raw representation remains valid.
            Err(_) => Self::Raw(rgba),
        }
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        match self {
            Self::Raw(bytes) => bytes,
            Self::Zlib(bytes) => bytes,
        }
    }

    pub(crate) fn parameter(&self) -> &'static str {
        match self {
            Self::Raw(_) => "",
            Self::Zlib(_) => ",o=z",
        }
    }

    pub(crate) fn compressed(&self) -> bool {
        matches!(self, Self::Zlib(_))
    }
}

/// Encode a complete frame for direct Kitty transmission.
///
/// Returns the full byte sequence to be written to stdout, consisting of one
/// or more APC escape sequences (`\x1b_G…\x1b\\`).
///
/// # Arguments
/// * `rgba`     — raw RGBA pixel data (width × height × 4 bytes)
/// * `width`    — frame width in pixels
/// * `height`   — frame height in pixels
/// * `image_id` — Kitty image ID (must be > 0)
#[cfg(any(test, feature = "bench-internals"))]
pub fn encode_frame_direct(rgba: &[u8], width: u32, height: u32, image_id: u32) -> Vec<u8> {
    let payload = PixelPayload::encode(rgba, true);
    let mut out = Vec::with_capacity(escape_capacity(&payload, 32));
    append_frame_direct(&mut out, &payload, width, height, image_id);
    out
}

#[cfg(any(test, feature = "bench-internals"))]
/// Upper bound of the escape bytes `payload` expands to (base64 plus per-chunk
/// framing of `framing` bytes), so a caller can reserve once.
pub(crate) fn escape_capacity(payload: &PixelPayload, framing: usize) -> usize {
    let raw_len = payload.bytes().len();
    raw_len.div_ceil(3) * 4 + raw_len.div_ceil(RAW_CHUNK_SIZE).max(1) * framing + 64
}

/// Which Kitty command a chunk stream transmits, and what its first chunk's header says.
#[derive(Clone, Copy)]
pub(crate) enum Framing {
    /// A whole image: `a=T`, placed at once (`p=1`).
    Transmit { width: u32, height: u32, image_id: u32 },
    /// An animation frame uploaded under the visible one, then shown by a closing `a=a`.
    Animation {
        width: u32,
        height: u32,
        image_id: u32,
        target_frame: u32,
        compose_frame: u32,
        is_replacement: bool,
    },
    /// An in-place edit of the root frame's rectangle (`a=f,r=1,X=1`), the partial-emission
    /// patch (see `kitty::partial`). Replies are limited to errors (`q=1`), on every chunk.
    Patch { image_id: u32, x: u32, y: u32, width: u32, height: u32 },
}

/// Kitty chunking of a payload that arrives in pieces: 3072 raw bytes become one 4096-character
/// base64 chunk, the first chunk carries the command header and the last says `m=0`.
///
/// A full chunk is held back until more bytes arrive, because only then is it known not to be
/// the last one; the held chunk is the only buffering, so a payload of any size passes through
/// in constant memory. Escapes are appended to a caller-owned `Vec`, which the caller may drain
/// whenever it grows (see `push`).
pub(crate) struct ChunkStream {
    framing: Framing,
    compression: &'static str,
    carry: [u8; RAW_CHUNK_SIZE],
    carry_len: usize,
    started: bool,
}

impl ChunkStream {
    pub(crate) fn new(framing: Framing, compression: &'static str) -> Self {
        Self {
            framing,
            compression,
            carry: [0; RAW_CHUNK_SIZE],
            carry_len: 0,
            started: false,
        }
    }

    /// Append the escapes of every chunk that `data` completes (and is followed by more
    /// bytes) to `out`. After each chunk `drain` runs when `out` holds at least `drain_at`
    /// bytes, so the caller can write them out and clear the buffer.
    pub(crate) fn push<E>(
        &mut self,
        mut data: &[u8],
        out: &mut Vec<u8>,
        drain_at: usize,
        drain: &mut impl FnMut(&mut Vec<u8>) -> Result<(), E>,
    ) -> Result<(), E> {
        while !data.is_empty() {
            if self.carry_len == RAW_CHUNK_SIZE {
                // More data follows, so the held chunk is not the last.
                self.emit(out, false);
                self.carry_len = 0;
                if out.len() >= drain_at {
                    drain(out)?;
                }
            }
            let take = (RAW_CHUNK_SIZE - self.carry_len).min(data.len());
            self.carry[self.carry_len..self.carry_len + take].copy_from_slice(&data[..take]);
            self.carry_len += take;
            data = &data[take..];
        }
        Ok(())
    }

    /// Append the final chunk (`m=0`; an empty payload still gets its header) and, for an
    /// animation frame, the command that displays it.
    pub(crate) fn finish(mut self, out: &mut Vec<u8>) {
        self.emit(out, true);
        if let Framing::Animation { image_id, target_frame, .. } = self.framing {
            let _ = write!(out, "\x1b_Ga=a,i={image_id},c={target_frame},q=2;\x1b\\");
        }
    }

    fn emit(&mut self, out: &mut Vec<u8>, last: bool) {
        let m = if last { "0" } else { "1" };
        let compression = self.compression;
        if !self.started {
            match self.framing {
                Framing::Transmit { width, height, image_id } => {
                    let _ = write!(
                        out,
                        "\x1b_Ga=T,f=32,s={width},v={height},i={image_id},p=1,C=1{compression},m={m};"
                    );
                }
                Framing::Patch { image_id, x, y, width, height } => {
                    let _ = write!(
                        out,
                        "\x1b_Ga=f,i={image_id},r=1,x={x},y={y},s={width},v={height},f=32,X=1{compression},q=1,m={m};"
                    );
                }
                Framing::Animation { width, height, image_id, target_frame, compose_frame, is_replacement } => {
                    if is_replacement {
                        let _ = write!(
                            out,
                            "\x1b_Ga=f,i={image_id},r={target_frame},c={compose_frame},f=32,s={width},v={height},C=1{compression},m={m};"
                        );
                    } else {
                        let _ = write!(
                            out,
                            "\x1b_Ga=f,i={image_id},c={compose_frame},f=32,s={width},v={height},C=1{compression},m={m};"
                        );
                    }
                }
            }
            self.started = true;
        } else {
            match self.framing {
                Framing::Transmit { .. } => {
                    let _ = write!(out, "\x1b_Gm={m};");
                }
                Framing::Animation { .. } => {
                    let _ = write!(out, "\x1b_Ga=f,m={m};");
                }
                Framing::Patch { .. } => {
                    let _ = write!(out, "\x1b_Ga=f,q=1,m={m};");
                }
            }
        }
        let mut b64_buf = [0u8; CHUNK_SIZE];
        let written = B64.encode_slice(&self.carry[..self.carry_len], &mut b64_buf).expect("encode slice");
        out.extend_from_slice(&b64_buf[..written]);
        out.extend_from_slice(b"\x1b\\");
    }
}

#[cfg(any(test, feature = "bench-internals"))]
/// Append the whole of `payload` as `framing` chunks to `out`.
fn append_payload(out: &mut Vec<u8>, payload: &PixelPayload, framing: Framing) {
    let mut stream = ChunkStream::new(framing, payload.parameter());
    // Draining never happens (`usize::MAX`), so the closure cannot fail.
    let _ = stream.push::<()>(payload.bytes(), out, usize::MAX, &mut |_| Ok(()));
    stream.finish(out);
}

#[cfg(any(test, feature = "bench-internals"))]
/// Append the full-frame transmit escapes for `payload` to `out`.
pub(crate) fn append_frame_direct(
    out: &mut Vec<u8>,
    payload: &PixelPayload,
    width: u32,
    height: u32,
    image_id: u32,
) {
    append_payload(out, payload, Framing::Transmit { width, height, image_id });
}

/// Encode a complete update as a Kitty animation frame using ping-pong double
/// buffering. The visible frame remains displayed while the payload uploads to
/// `target_frame` composed with `compose_frame`. If `is_replacement` is true,
/// `r={target_frame}` replaces the target frame in-place.
/// The trailing animation-control command atomically displays `target_frame`.
#[cfg(test)]
pub(crate) fn encode_animation_frame_direct(
    rgba: &[u8],
    width: u32,
    height: u32,
    image_id: u32,
    target_frame: u32,
    compose_frame: u32,
    is_replacement: bool,
) -> Vec<u8> {
    let payload = PixelPayload::encode(rgba, true);
    let mut out = Vec::with_capacity(escape_capacity(&payload, 48));
    append_animation_frame_direct(
        &mut out,
        &payload,
        width,
        height,
        image_id,
        target_frame,
        compose_frame,
        is_replacement,
    );
    out
}

#[cfg(any(test, feature = "bench-internals"))]
/// Append the animation-frame escapes for `payload` (plus the trailing display
/// command) to `out`.
pub(crate) fn append_animation_frame_direct(
    out: &mut Vec<u8>,
    payload: &PixelPayload,
    width: u32,
    height: u32,
    image_id: u32,
    target_frame: u32,
    compose_frame: u32,
    is_replacement: bool,
) {
    let framing = Framing::Animation { width, height, image_id, target_frame, compose_frame, is_replacement };
    append_payload(out, payload, framing);
}

// ─── Unit tests ────────────────────────────────────────────────────────────

#[cfg(test)]
#[path = "encoder_tests.rs"]
mod tests;
