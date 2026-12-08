// native/vexart-core/src/wire.rs
// The packed-buffer wire format the TypeScript encoder (vexart-buffer.ts) emits:
// the paint-graph header decoder, plus the `#[repr(C)]` records callers hand over as
// raw bytes (a composite layer batch item, an image transform, and the instances the
// integration tests build graphs from). See design §8 and REQ-NB-003.

pub use crate::composite::BridgeLayerBatchItem;
pub use crate::paint::instances::{
    BridgeImageTransformInstance, BridgeShadowInstance, BridgeShapeRectInstance,
};

/// Every paint command kind the engine draws: its wire number, a name, and the byte
/// stride of one instance. Kinds 7 and 8 (nebula, starfield) are reserved and skipped,
/// 11 is the retired glyph slot (skipped), and anything above 22 is future-reserved.
/// Kinds 9 and 10 exist as instance layouts but are rejected in a paint graph (images
/// go through the composite path).
pub struct KindInfo {
    pub kind: u16,
    pub name: &'static str,
    pub stride: usize,
}

const fn kind(kind: u16, name: &'static str, stride: usize) -> KindInfo {
    KindInfo { kind, name, stride }
}

/// The wire kind table: the single Rust definition of kind numbers and strides.
pub const KINDS: [KindInfo; 20] = {
    use crate::paint::instances::*;
    use std::mem::size_of;
    [
        kind(0, "rect", size_of::<BridgeRectInstance>()),
        kind(1, "shape_rect", size_of::<BridgeShapeRectInstance>()),
        kind(2, "shape_rect_corners", size_of::<BridgeShapeRectCornersInstance>()),
        kind(3, "circle", size_of::<BridgeCircleInstance>()),
        kind(4, "polygon", size_of::<BridgePolygonInstance>()),
        kind(5, "bezier", size_of::<BridgeBezierInstance>()),
        kind(6, "glow", size_of::<BridgeGlowInstance>()),
        kind(9, "image", size_of::<BridgeImageInstance>()),
        kind(10, "image_transform", size_of::<BridgeImageTransformInstance>()),
        kind(12, "gradient_linear", size_of::<BridgeLinearGradientInstance>()),
        kind(13, "gradient_radial", size_of::<BridgeRadialGradientInstance>()),
        kind(14, "gradient_conic", size_of::<ConicGradientInstance>()),
        kind(15, "backdrop_blur", size_of::<BackdropBlurInstance>()),
        kind(16, "backdrop_filter", size_of::<BackdropFilterInstance>()),
        kind(17, "image_mask", size_of::<ImageMaskInstance>()),
        kind(18, "glyph", size_of::<MsdfGlyphInstance>()),
        kind(19, "self_filter", size_of::<SelfFilterInstance>()),
        kind(20, "shadow", size_of::<BridgeShadowInstance>()),
        kind(21, "scissor", 16),
        kind(22, "shape_rect_emulated", size_of::<BridgeShapeRectInstance>()),
    ]
};

/// Highest kind number with a stride (22).
const MAX_KIND: usize = 22;

const STRIDES: [usize; MAX_KIND + 1] = {
    let mut table = [0usize; MAX_KIND + 1];
    let mut i = 0;
    while i < KINDS.len() {
        table[KINDS[i].kind as usize] = KINDS[i].stride;
        i += 1;
    }
    table
};

/// Byte stride of one instance of `kind`; 0 for reserved or unknown kinds.
pub(crate) const fn stride_of(kind: u16) -> usize {
    if (kind as usize) <= MAX_KIND {
        STRIDES[kind as usize]
    } else {
        0
    }
}

pub const GRAPH_MAGIC: u32 = 0x56584152; // "VXAR" — cheap corruption check
pub const GRAPH_VERSION: u32 = 0x00020000; // Phase 2.0

/// Bytes of the graph header (`GraphHeader`) and of each command prefix
/// (u16 kind, u16 flags, u32 payload bytes).
pub const HEADER_BYTES: usize = 16;
pub const COMMAND_PREFIX_BYTES: usize = 8;

/// Header of every paint/composite call buffer (first 16 bytes).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct GraphHeader {
    pub magic: u32,
    pub version: u32,
    pub cmd_count: u32,
    pub payload_bytes: u32,
}

/// Parse the 16-byte graph buffer header from a byte slice.
/// Returns Err with a static message on any validation failure.
pub fn parse_header(bytes: &[u8]) -> Result<GraphHeader, &'static str> {
    if bytes.len() < 16 {
        return Err("graph buffer too small");
    }
    let magic = u32::from_le_bytes(bytes[0..4].try_into().unwrap());
    if magic != GRAPH_MAGIC {
        return Err("graph magic mismatch");
    }
    let version = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
    if version != GRAPH_VERSION {
        return Err("graph version mismatch");
    }
    Ok(GraphHeader {
        magic,
        version,
        cmd_count: u32::from_le_bytes(bytes[8..12].try_into().unwrap()),
        payload_bytes: u32::from_le_bytes(bytes[12..16].try_into().unwrap()),
    })
}

#[cfg(test)]
#[path = "wire_layout_tests.rs"]
mod layout_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn make_valid_header(cmd_count: u32, payload_bytes: u32) -> [u8; 16] {
        let mut buf = [0u8; 16];
        buf[0..4].copy_from_slice(&GRAPH_MAGIC.to_le_bytes());
        buf[4..8].copy_from_slice(&GRAPH_VERSION.to_le_bytes());
        buf[8..12].copy_from_slice(&cmd_count.to_le_bytes());
        buf[12..16].copy_from_slice(&payload_bytes.to_le_bytes());
        buf
    }

    #[test]
    fn test_parse_valid_header() {
        let buf = make_valid_header(3, 128);
        let h = parse_header(&buf).expect("valid header should parse");
        assert_eq!(h.magic, GRAPH_MAGIC);
        assert_eq!(h.version, GRAPH_VERSION);
        assert_eq!(h.cmd_count, 3);
        assert_eq!(h.payload_bytes, 128);
    }

    #[test]
    fn test_parse_header_too_small() {
        let buf = [0u8; 8];
        let err = parse_header(&buf).unwrap_err();
        assert_eq!(err, "graph buffer too small");
    }

    #[test]
    fn test_parse_header_bad_magic() {
        let mut buf = make_valid_header(1, 0);
        buf[0] = 0xFF; // corrupt magic
        let err = parse_header(&buf).unwrap_err();
        assert_eq!(err, "graph magic mismatch");
    }

    #[test]
    fn test_parse_header_bad_version() {
        let mut buf = make_valid_header(1, 0);
        buf[4..8].copy_from_slice(&0x00010000u32.to_le_bytes()); // wrong version
        let err = parse_header(&buf).unwrap_err();
        assert_eq!(err, "graph version mismatch");
    }

    #[test]
    fn test_parse_header_exact_16_bytes() {
        let buf = make_valid_header(0, 0);
        let h = parse_header(&buf).expect("exactly 16 bytes is valid");
        assert_eq!(h.cmd_count, 0);
    }
}
