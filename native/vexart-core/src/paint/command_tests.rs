use super::*;
use crate::wire::{GRAPH_MAGIC, GRAPH_VERSION};

/// A packed graph from `(kind, payload)` commands, header `payload_bytes` filled in.
fn graph(commands: &[(u16, Vec<u8>)]) -> Vec<u8> {
    let body: usize = commands.iter().map(|(_, payload)| 8 + payload.len()).sum();
    let mut out = Vec::new();
    out.extend_from_slice(&GRAPH_MAGIC.to_le_bytes());
    out.extend_from_slice(&GRAPH_VERSION.to_le_bytes());
    out.extend_from_slice(&(commands.len() as u32).to_le_bytes());
    out.extend_from_slice(&(body as u32).to_le_bytes());
    for (kind, payload) in commands {
        out.extend_from_slice(&kind.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(payload);
    }
    out
}

fn filled(len: usize, byte: u8) -> Vec<u8> {
    vec![byte; len]
}

#[test]
fn test_decode_stages_each_command_as_one_aligned_batch() {
    let wire = graph(&[(1, filled(160, 1)), (6, filled(48, 2)), (21, filled(16, 3))]);
    let mut buffer = CommandBuffer::new();
    let info = buffer.decode(&wire).unwrap();
    assert!(!info.truncated);
    assert_eq!(
        buffer.batches(),
        &[
            Batch { kind: 1, count: 2, offset: 0, len: 160 },
            Batch { kind: 6, count: 1, offset: 160, len: 48 },
            Batch { kind: 21, count: 1, offset: 208, len: 16 },
        ]
    );
    assert_eq!(buffer.staging().len(), 224);
    assert!(buffer.staging()[..160].iter().all(|&b| b == 1));
    assert!(buffer.staging()[160..208].iter().all(|&b| b == 2));
}

#[test]
fn test_decode_pads_each_batch_start_to_16_bytes() {
    // Kind 0 has a 32-byte stride, so build an off-alignment batch with a kind whose
    // payload leaves the staging length unaligned: a trailing partial instance is cut,
    // so every stride here is already a multiple of 16 and padding only appears if a
    // stride is not. Check the invariant over every kind.
    let mut commands = Vec::new();
    for info in crate::wire::KINDS.iter().filter(|k| k.kind != 9 && k.kind != 10) {
        commands.push((info.kind, filled(info.stride, info.kind as u8)));
    }
    let mut buffer = CommandBuffer::new();
    buffer.decode(&graph(&commands)).unwrap();
    assert_eq!(buffer.batch_count(), commands.len());
    assert!(buffer.batches().iter().all(|b| b.offset % BATCH_ALIGNMENT == 0));
}

#[test]
fn test_decode_rejects_image_kinds() {
    for kind in [9u16, 10] {
        let stride = crate::wire::stride_of(kind);
        let mut buffer = CommandBuffer::new();
        let error = buffer.decode(&graph(&[(1, filled(80, 0)), (kind, filled(stride, 0))])).unwrap_err();
        assert!(matches!(error, Error::InvalidArg(message) if message.contains("image commands (kinds 9, 10)")));
        assert!(buffer.is_empty(), "a rejected decode must leave nothing to submit");
        assert_eq!(buffer.staged_bytes(), 0);
    }
}

#[test]
fn test_decode_skips_reserved_unknown_and_empty_commands() {
    let wire = graph(&[
        (7, filled(32, 0)),   // nebula: reserved, no stride
        (8, filled(32, 0)),   // starfield: reserved, no stride
        (11, filled(32, 0)),  // retired glyph slot
        (23, filled(32, 0)),  // future kind
        (1000, filled(32, 0)),
        (1, Vec::new()),      // empty payload
        (1, filled(40, 0)),   // less than one instance
        (6, filled(48, 9)),   // the only real command
    ]);
    let mut buffer = CommandBuffer::new();
    let info = buffer.decode(&wire).unwrap();
    assert!(!info.truncated);
    assert_eq!(buffer.batches(), &[Batch { kind: 6, count: 1, offset: 0, len: 48 }]);
}

#[test]
fn test_decode_cuts_a_trailing_partial_instance() {
    let mut buffer = CommandBuffer::new();
    buffer.decode(&graph(&[(1, filled(80 * 2 + 30, 5))])).unwrap();
    assert_eq!(buffer.batches(), &[Batch { kind: 1, count: 2, offset: 0, len: 160 }]);
    assert_eq!(buffer.staging().len(), 160);
}

#[test]
fn test_decode_reports_truncation_and_keeps_complete_commands() {
    let full = graph(&[(1, filled(80, 1)), (6, filled(48, 2))]);
    let mut buffer = CommandBuffer::new();

    // Cut inside the second command's payload.
    let info = buffer.decode(&full[..full.len() - 10]).unwrap();
    assert!(info.truncated);
    assert_eq!(buffer.batches(), &[Batch { kind: 1, count: 1, offset: 0, len: 80 }]);

    // Cut inside the second command's prefix.
    let info = buffer.decode(&full[..16 + 8 + 80 + 4]).unwrap();
    assert!(info.truncated);
    assert_eq!(buffer.batch_count(), 1);

    // A command whose payload runs past the header's declared body.
    let mut short_body = full.clone();
    short_body[12..16].copy_from_slice(&((8 + 80) as u32).to_le_bytes());
    let info = buffer.decode(&short_body).unwrap();
    assert!(info.truncated);
    assert_eq!(buffer.batch_count(), 1);
}

#[test]
fn test_decode_empty_and_zero_command_graphs_are_not_errors() {
    let mut buffer = CommandBuffer::new();
    buffer.decode(&graph(&[(1, filled(80, 1))])).unwrap();
    assert_eq!(buffer.decode(&[]).unwrap(), DecodeInfo::default());
    assert!(buffer.is_empty(), "decode replaces the previous contents");
    assert_eq!(buffer.decode(&graph(&[])).unwrap(), DecodeInfo::default());
    assert!(buffer.is_empty());
}

#[test]
fn test_decode_rejects_bad_headers() {
    let mut buffer = CommandBuffer::new();
    assert!(matches!(buffer.decode(&[0xde; 32]), Err(Error::InvalidArg(m)) if m.contains("magic")));
    assert!(matches!(buffer.decode(&[1, 2, 3]), Err(Error::InvalidArg(m)) if m.contains("too small")));
}

#[test]
fn test_clear_keeps_allocations() {
    let mut buffer = CommandBuffer::new();
    buffer.decode(&graph(&[(1, filled(80 * 64, 1))])).unwrap();
    let capacity = buffer.staging.capacity();
    buffer.clear();
    assert!(buffer.is_empty());
    assert_eq!(buffer.staged_bytes(), 0);
    assert_eq!(buffer.staging.capacity(), capacity);
}

#[test]
fn test_last_instance_is_the_most_recent_appended_instance() {
    let mut buffer = CommandBuffer::new();
    assert_eq!(buffer.last_instance(), None);
    let stride = crate::wire::stride_of(1);
    // Two instances of one kind coalesce into one batch: the last one is the second.
    let wire = graph(&[(1, [filled(stride, 1), filled(stride, 2)].concat())]);
    buffer.decode(&wire).unwrap();
    let (kind, bytes) = buffer.last_instance().unwrap();
    assert_eq!(kind, 1);
    assert_eq!(bytes.len(), stride);
    assert!(bytes.iter().all(|&b| b == 2));
}
