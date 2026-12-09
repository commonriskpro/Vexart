use super::*;
use crate::paint::command::Batch;
use crate::wire;

/// xorshift64: a deterministic stream of test values.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound
    }
    fn float(&mut self) -> f32 {
        // Finite values over several magnitudes, including negatives and zero.
        let mantissa = (self.next() >> 40) as f32 / (1u64 << 24) as f32;
        let scale = [0.0f32, 1.0, 16.0, 4096.0][self.below(4) as usize];
        (mantissa * 2.0 - 1.0) * scale
    }
    fn color(&mut self) -> Color {
        Color::from_rgba_u32(self.next() as u32)
    }
    fn rect(&mut self) -> Rect {
        Rect { x: self.float(), y: self.float(), w: self.float(), h: self.float() }
    }
    fn size(&mut self) -> Size {
        Size { w: self.float(), h: self.float() }
    }
    fn radii(&mut self) -> CornerRadii {
        CornerRadii { tl: self.float(), tr: self.float(), br: self.float(), bl: self.float() }
    }
}

/// Push one random typed command (kinds 1, 2, 22, 6, 12, 13, 20 and 21).
fn push_random(buffer: &mut CommandBuffer, rng: &mut Rng) {
    match rng.below(8) {
        0 | 1 => {
            let radii = if rng.below(2) == 0 { Radii::Uniform(rng.float()) } else { Radii::PerCorner(rng.radii()) };
            let emulated_clip = matches!(radii, Radii::Uniform(_)) && rng.below(3) == 0;
            buffer
                .push_shape_rect(&ShapeRect {
                    rect: rng.rect(),
                    size: rng.size(),
                    radii,
                    fill: rng.color(),
                    stroke: rng.color(),
                    stroke_width: rng.float().abs(),
                    emulated_clip,
                })
                .unwrap();
        }
        2 => buffer.push_glow(&Glow { rect: rng.rect(), color: rng.color(), intensity: rng.float() }),
        3 => buffer.push_gradient(&Gradient::Linear {
            rect: rng.rect(),
            size: rng.size(),
            radius: rng.float(),
            from: rng.color(),
            to: rng.color(),
            direction: [rng.float(), rng.float()],
        }),
        4 => buffer.push_gradient(&Gradient::Radial {
            rect: rng.rect(),
            size: rng.size(),
            radius: rng.float(),
            from: rng.color(),
            to: rng.color(),
        }),
        5 => buffer.push_shadow(&Shadow {
            rect: rng.rect(),
            color: rng.color(),
            radii: rng.radii(),
            size: rng.size(),
            offset: [rng.float(), rng.float()],
            blur: rng.float(),
        }),
        _ => buffer.push_scissor(Scissor {
            x: rng.next() as u32,
            y: rng.next() as u32,
            w: rng.next() as u32,
            h: rng.next() as u32,
        }),
    }
}

fn random_buffer(seed: u64, commands: usize) -> CommandBuffer {
    let mut rng = Rng(seed);
    let mut buffer = CommandBuffer::new();
    for _ in 0..commands {
        // Bursts of repeated pushes exercise coalescing as well as kind changes.
        let state = rng.0;
        for _ in 0..=rng.below(3) {
            rng.0 = state;
            push_random(&mut buffer, &mut rng);
        }
        rng.next();
    }
    buffer
}

fn shape(radii: Radii, emulated_clip: bool) -> ShapeRect {
    ShapeRect {
        rect: Rect { x: -1.0, y: 1.0, w: 2.0, h: -2.0 },
        size: Size { w: 64.0, h: 32.0 },
        radii,
        fill: Color::rgba(255, 0, 0, 255),
        stroke: Color::rgba(0, 0, 255, 255),
        stroke_width: 2.0,
        emulated_clip,
    }
}

#[test]
fn test_color_f32_matches_the_typescript_formula_for_every_channel_value() {
    for value in 0..=255u8 {
        let expected = (value as f64 / 255.0) as f32;
        let color = Color::rgba(value, value, value, value);
        for channel in color.to_f32() {
            assert_eq!(channel.to_bits(), expected.to_bits(), "channel value {value}");
        }
    }
    assert_eq!(Color::rgba(0, 0, 0, 0).to_f32(), [0.0; 4]);
    assert_eq!(Color::rgba(255, 255, 255, 255).to_f32(), [1.0; 4]);
}

#[test]
fn test_color_packs_and_unpacks_the_rgba_word() {
    assert_eq!(Color::from_rgba_u32(0x11223344), Color::rgba(0x11, 0x22, 0x33, 0x44));
    assert_eq!(Color::rgba(0x11, 0x22, 0x33, 0x44).to_rgba_u32(), 0x11223344);
    for word in [0u32, 1, 0xff, 0xff00_0000, 0xdead_beef, u32::MAX] {
        assert_eq!(Color::from_rgba_u32(word).to_rgba_u32(), word);
    }
}

#[test]
fn test_rect_from_pixels_uses_the_typescript_clip_space_formula() {
    let rect = Rect::from_pixels(10.0, 20.0, 100.0, 50.0, 800.0, 600.0);
    assert_eq!(rect.x, (10.0f64 / 800.0 * 2.0 - 1.0) as f32);
    assert_eq!(rect.y, (1.0f64 - 20.0 / 600.0 * 2.0) as f32);
    assert_eq!(rect.w, (100.0f64 / 800.0 * 2.0) as f32);
    assert_eq!(rect.h, (-(50.0f64 / 600.0 * 2.0)) as f32);
}

#[test]
fn test_shape_rect_picks_its_wire_kind() {
    let mut buffer = CommandBuffer::new();
    buffer.push_shape_rect(&shape(Radii::Uniform(4.0), false)).unwrap();
    buffer.push_shape_rect(&shape(Radii::PerCorner(CornerRadii::uniform(4.0)), false)).unwrap();
    buffer.push_shape_rect(&shape(Radii::Uniform(4.0), true)).unwrap();
    let kinds: Vec<u16> = buffer.commands().map(|c| c.kind).collect();
    assert_eq!(kinds, [1, 2, 22]);
    let strides: Vec<usize> = buffer.commands().map(|c| c.instances.len()).collect();
    assert_eq!(strides, [80, 96, 80]);
}

#[test]
fn test_shape_rect_rejects_emulated_clip_with_per_corner_radii() {
    let mut buffer = CommandBuffer::new();
    let error = buffer.push_shape_rect(&shape(Radii::PerCorner(CornerRadii::uniform(4.0)), true)).unwrap_err();
    assert!(matches!(error, Error::InvalidArg(_)));
    assert!(buffer.is_empty(), "a rejected shape stages nothing");
}

#[test]
fn test_derived_fields_follow_the_typescript_rules() {
    let words = |buffer: &CommandBuffer| -> Vec<f32> {
        let command = buffer.commands().next().unwrap();
        command.instances.chunks_exact(4).map(|w| f32::from_le_bytes(w.try_into().unwrap())).collect()
    };
    let mut buffer = CommandBuffer::new();
    let mut visible = shape(Radii::Uniform(3.0), false);
    buffer.push_shape_rect(&visible).unwrap();
    let w = words(&buffer);
    // x y w h | fill rgba | stroke rgba | radius stroke_width has_fill has_stroke | size | pad
    assert_eq!(&w[12..18], &[3.0, 2.0, 1.0, 1.0, 64.0, 32.0]);

    // No stroke width: has_stroke is off even though the stroke colour is visible.
    buffer.clear();
    visible.stroke_width = 0.0;
    buffer.push_shape_rect(&visible).unwrap();
    assert_eq!(words(&buffer)[15], 0.0);

    // Transparent colours switch fill and stroke off.
    buffer.clear();
    visible.stroke_width = 2.0;
    visible.fill = Color::rgba(9, 9, 9, 0);
    visible.stroke = Color::rgba(9, 9, 9, 0);
    buffer.push_shape_rect(&visible).unwrap();
    let w = words(&buffer);
    assert_eq!((w[14], w[15]), (0.0, 0.0));
    // The colour channels are still written.
    assert_eq!(w[4], (9.0f64 / 255.0) as f32);
}

#[test]
fn test_consecutive_same_kind_pushes_coalesce_like_the_typescript_stream() {
    let mut buffer = CommandBuffer::new();
    for _ in 0..3 {
        buffer.push_shape_rect(&shape(Radii::Uniform(1.0), false)).unwrap();
    }
    buffer.push_glow(&Glow { rect: Rect::default(), color: Color::TRANSPARENT, intensity: 1.0 });
    buffer.push_glow(&Glow { rect: Rect::default(), color: Color::TRANSPARENT, intensity: 2.0 });
    buffer.push_shape_rect(&shape(Radii::Uniform(1.0), false)).unwrap();
    // The emulated kind is its own command even though it shares the instance layout.
    buffer.push_shape_rect(&shape(Radii::Uniform(1.0), true)).unwrap();
    let batches: Vec<(u16, u32)> = buffer.commands().map(|c| (c.kind, c.count)).collect();
    assert_eq!(batches, [(1, 3), (6, 2), (1, 1), (22, 1)]);
    assert_eq!(buffer.batches()[0], Batch { kind: 1, count: 3, offset: 0, len: 240 });
}

#[test]
fn test_scissors_never_coalesce() {
    let mut buffer = CommandBuffer::new();
    buffer.push_scissor(Scissor { x: 1, y: 2, w: 3, h: 4 });
    buffer.push_scissor(Scissor::RESET);
    buffer.push_scissor(Scissor { x: 5, y: 6, w: 7, h: 8 });
    let batches: Vec<(u16, u32)> = buffer.commands().map(|c| (c.kind, c.count)).collect();
    assert_eq!(batches, [(21, 1), (21, 1), (21, 1)]);
    let mut wire_bytes = Vec::new();
    buffer.encode_wire(&mut wire_bytes);
    // Three commands, each with its own 8-byte prefix and 16-byte payload.
    assert_eq!(u32::from_le_bytes(wire_bytes[8..12].try_into().unwrap()), 3);
    assert_eq!(wire_bytes.len(), 16 + 3 * (8 + 16));
}

#[test]
fn test_pushes_extend_a_decoded_batch_of_the_same_kind() {
    let mut buffer = CommandBuffer::new();
    buffer.push_glow(&Glow { rect: Rect::default(), color: Color::TRANSPARENT, intensity: 1.0 });
    let mut bytes = Vec::new();
    buffer.encode_wire(&mut bytes);
    let mut decoded = CommandBuffer::new();
    decoded.decode(&bytes).unwrap();
    decoded.push_glow(&Glow { rect: Rect::default(), color: Color::TRANSPARENT, intensity: 2.0 });
    assert_eq!(decoded.commands().map(|c| c.count).collect::<Vec<_>>(), [2]);
}

#[test]
fn test_encode_wire_writes_header_prefixes_and_instances() {
    let mut buffer = CommandBuffer::new();
    buffer.push_glow(&Glow {
        rect: Rect { x: 0.5, y: -0.5, w: 1.0, h: -1.0 },
        color: Color::rgba(255, 0, 0, 255),
        intensity: 0.25,
    });
    buffer.push_scissor(Scissor { x: 1, y: 2, w: 3, h: 4 });
    let mut out = vec![0xaa; 7]; // replaced, not appended to
    buffer.encode_wire(&mut out);

    assert_eq!(u32::from_le_bytes(out[0..4].try_into().unwrap()), wire::GRAPH_MAGIC);
    assert_eq!(u32::from_le_bytes(out[4..8].try_into().unwrap()), wire::GRAPH_VERSION);
    assert_eq!(u32::from_le_bytes(out[8..12].try_into().unwrap()), 2);
    assert_eq!(u32::from_le_bytes(out[12..16].try_into().unwrap()), (8 + 48 + 8 + 16) as u32);
    assert_eq!(u16::from_le_bytes(out[16..18].try_into().unwrap()), 6);
    assert_eq!(u32::from_le_bytes(out[20..24].try_into().unwrap()), 48);
    assert_eq!(f32::from_le_bytes(out[24..28].try_into().unwrap()), 0.5);
    assert_eq!(f32::from_le_bytes(out[24 + 16..24 + 20].try_into().unwrap()), 1.0); // red
    assert_eq!(f32::from_le_bytes(out[24 + 32..24 + 36].try_into().unwrap()), 0.25); // intensity
    assert_eq!(u16::from_le_bytes(out[72..74].try_into().unwrap()), 21);
    assert_eq!(out.len(), 16 + 56 + 24);
}

#[test]
fn test_decode_of_encode_round_trips_random_buffers() {
    for seed in 1..=64u64 {
        let original = random_buffer(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15), 40);
        let mut bytes = Vec::new();
        original.encode_wire(&mut bytes);
        let mut decoded = CommandBuffer::new();
        let info = decoded.decode(&bytes).unwrap();
        assert!(!info.truncated);
        assert_eq!(decoded, original, "seed {seed}");
    }
}

#[test]
fn test_encode_of_decode_round_trips_canonical_bytes() {
    for seed in 1..=64u64 {
        let mut bytes = Vec::new();
        random_buffer(seed.wrapping_mul(0xD1B5_4A32_D192_ED03), 40).encode_wire(&mut bytes);
        let mut decoded = CommandBuffer::new();
        decoded.decode(&bytes).unwrap();
        let mut again = vec![0u8; 3];
        decoded.encode_wire(&mut again);
        assert_eq!(again, bytes, "seed {seed}");
    }
}

#[test]
fn test_wire_stride_table_matches_the_instances_the_typed_api_writes() {
    let mut buffer = random_buffer(7, 200);
    buffer.push_scissor(Scissor::RESET);
    for command in buffer.commands() {
        assert_eq!(
            command.instances.len(),
            command.count as usize * wire::stride_of(command.kind),
            "kind {}",
            command.kind
        );
    }
}

#[test]
fn test_typed_pushes_write_exactly_the_bytes_the_typescript_packer_writes() {
    use crate::paint::ts_oracle::{mixes, Both};
    for (name, build) in mixes() {
        let mut both = Both::new(64, 64);
        build(&mut both);
        let mut typed = Vec::new();
        both.typed.encode_wire(&mut typed);
        assert_eq!(typed, both.oracle.finish(), "mix {name}");
    }
}

#[test]
fn test_conic_gradient_writes_kind_14_with_the_start_angle() {
    let mut buffer = CommandBuffer::new();
    buffer.push_gradient(&Gradient::Conic {
        rect: Rect { x: -1.0, y: 1.0, w: 2.0, h: -2.0 },
        size: Size { w: 100.0, h: 50.0 },
        radius: 8.0,
        from: Color::rgba(255, 0, 0, 255),
        to: Color::rgba(0, 0, 255, 255),
        start_angle: 1.5,
    });
    let command = buffer.commands().next().expect("one command");
    assert_eq!((command.kind, command.count), (14, 1));
    let words: Vec<f32> = command.instances.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
    assert_eq!(&words[4..8], &[100.0, 50.0, 8.0, 0.0]);
    assert_eq!(words[16], 1.5);
    // The typed push and the wire decode agree on the instance layout.
    let mut wire = Vec::new();
    buffer.encode_wire(&mut wire);
    let mut decoded = CommandBuffer::new();
    decoded.decode(&wire).unwrap();
    assert_eq!(decoded, buffer);
}
