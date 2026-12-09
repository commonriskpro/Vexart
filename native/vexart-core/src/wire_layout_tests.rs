//! The wire format's checked-in descriptions. `wire/wire-layout.json` and
//! `wire/golden-vectors.json` are regenerated here and compared byte for byte with the
//! files on disk, so the Rust table and the typed encoder cannot drift from the checked-in
//! description unnoticed. (The TypeScript tests that read the same files were removed with
//! the TypeScript frontend, DEC-017; the files stay as the format's reference.) After an intentional format change run
//! `VEXART_UPDATE_WIRE=1 cargo test -p vexart-core wire::layout_tests` and review the diff.

use super::*;
use crate::paint::{Color, CommandBuffer, CornerRadii, Glow, Gradient, Radii, Rect, Scissor, Shadow, ShapeRect, Size};
use std::mem::{offset_of, size_of};

const LAYOUT_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/wire/wire-layout.json");
const VECTORS_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/wire/golden-vectors.json");

/// Compare `generated` with the checked-in file, or rewrite the file when asked to.
fn check_file(path: &str, generated: &str) {
    if std::env::var_os("VEXART_UPDATE_WIRE").is_some() {
        std::fs::write(path, generated).expect("write wire file");
        return;
    }
    let on_disk = std::fs::read_to_string(path).expect("wire file exists");
    assert!(
        on_disk == generated,
        "{path} is out of date; run `VEXART_UPDATE_WIRE=1 cargo test -p vexart-core wire::layout_tests` and review the diff"
    );
}

#[test]
fn test_wire_layout_json_matches_the_kind_table() {
    let mut json = String::new();
    json.push_str("{\n");
    json.push_str(&format!("  \"magic\": {GRAPH_MAGIC},\n"));
    json.push_str(&format!("  \"version\": {GRAPH_VERSION},\n"));
    json.push_str(&format!("  \"headerBytes\": {HEADER_BYTES},\n"));
    json.push_str(&format!("  \"commandPrefixBytes\": {COMMAND_PREFIX_BYTES},\n"));
    json.push_str("  \"kinds\": [\n");
    let rows: Vec<String> = KINDS
        .iter()
        .map(|k| format!("    {{ \"kind\": {}, \"name\": \"{}\", \"stride\": {} }}", k.kind, k.name, k.stride))
        .collect();
    json.push_str(&rows.join(",\n"));
    json.push_str("\n  ]\n}\n");
    check_file(LAYOUT_PATH, &json);
}

#[test]
fn test_kind_table_is_consistent() {
    for (index, info) in KINDS.iter().enumerate() {
        assert_eq!(stride_of(info.kind), info.stride, "kind {}", info.kind);
        assert_eq!(info.stride % 16, 0, "kind {} breaks 16-byte batch alignment", info.kind);
        assert!(KINDS[..index].iter().all(|other| other.kind != info.kind), "duplicate kind {}", info.kind);
        assert!(KINDS[..index].iter().all(|other| other.name != info.name), "duplicate name {}", info.name);
    }
    for reserved in [7u16, 8, 11, 23, 24, 100, u16::MAX] {
        assert_eq!(stride_of(reserved), 0, "kind {reserved} must have no stride");
    }
    assert_eq!(size_of::<GraphHeader>(), HEADER_BYTES);
}

#[test]
fn test_instance_field_offsets_match_the_typescript_packer() {
    use crate::paint::instances::*;
    // These offsets are the contract of the wire format.
    assert_eq!(offset_of!(BridgeShapeRectInstance, fill_r), 16);
    assert_eq!(offset_of!(BridgeShapeRectInstance, stroke_r), 32);
    assert_eq!(offset_of!(BridgeShapeRectInstance, radius), 48);
    assert_eq!(offset_of!(BridgeShapeRectInstance, has_stroke), 60);
    assert_eq!(offset_of!(BridgeShapeRectInstance, size_x), 64);
    assert_eq!(offset_of!(BridgeShapeRectCornersInstance, radius_tl), 48);
    assert_eq!(offset_of!(BridgeShapeRectCornersInstance, stroke_width), 64);
    assert_eq!(offset_of!(BridgeShapeRectCornersInstance, has_stroke), 72);
    assert_eq!(offset_of!(BridgeShapeRectCornersInstance, size_x), 76);
    assert_eq!(offset_of!(BridgeShapeRectCornersInstance, size_y), 80);
    assert_eq!(offset_of!(BridgeGlowInstance, color_r), 16);
    assert_eq!(offset_of!(BridgeGlowInstance, intensity), 32);
    assert_eq!(offset_of!(BridgeShadowInstance, color_r), 16);
    assert_eq!(offset_of!(BridgeShadowInstance, radius_tl), 32);
    assert_eq!(offset_of!(BridgeShadowInstance, box_w), 48);
    assert_eq!(offset_of!(BridgeShadowInstance, blur), 64);
    assert_eq!(offset_of!(BridgeLinearGradientInstance, box_w), 16);
    assert_eq!(offset_of!(BridgeLinearGradientInstance, from_r), 32);
    assert_eq!(offset_of!(BridgeLinearGradientInstance, to_r), 48);
    assert_eq!(offset_of!(BridgeLinearGradientInstance, dir_x), 64);
    assert_eq!(offset_of!(BridgeRadialGradientInstance, from_r), 32);
    assert_eq!(offset_of!(BridgeRadialGradientInstance, to_r), 48);
}

/// One typed draw call, with the TypeScript `GeometryStream` method it corresponds to.
/// Numbers are f64 as TypeScript sees them; colours are `0xRRGGBBAA` words.
enum Op {
    ShapeRect([f64; 7], u32, u32, f64),
    ShapeRectEmulated([f64; 7], u32, u32, f64),
    ShapeRectCorners([f64; 6], [f64; 4], u32, u32, f64),
    Glow([f64; 4], u32, f64),
    Shadow([f64; 4], u32, [f64; 4], [f64; 2], [f64; 3]),
    LinearGradient([f64; 7], u32, u32, [f64; 2]),
    RadialGradient([f64; 7], u32, u32),
    Scissor([u32; 4]),
}

fn rect(v: &[f64]) -> Rect {
    Rect { x: v[0] as f32, y: v[1] as f32, w: v[2] as f32, h: v[3] as f32 }
}

fn size(v: &[f64]) -> Size {
    Size { w: v[0] as f32, h: v[1] as f32 }
}

fn radii(v: [f64; 4]) -> CornerRadii {
    CornerRadii { tl: v[0] as f32, tr: v[1] as f32, br: v[2] as f32, bl: v[3] as f32 }
}

fn num_list(values: &[f64]) -> String {
    values.iter().map(|v| format!("{v}")).collect::<Vec<_>>().join(", ")
}

impl Op {
    fn apply(&self, buffer: &mut CommandBuffer) {
        match self {
            Op::ShapeRect(a, fill, stroke, stroke_width) | Op::ShapeRectEmulated(a, fill, stroke, stroke_width) => {
                let emulated_clip = matches!(self, Op::ShapeRectEmulated(..));
                buffer
                    .push_shape_rect(&ShapeRect {
                        rect: rect(&a[0..4]),
                        size: size(&a[4..6]),
                        radii: Radii::Uniform(a[6] as f32),
                        fill: Color::from_rgba_u32(*fill),
                        stroke: Color::from_rgba_u32(*stroke),
                        stroke_width: *stroke_width as f32,
                        emulated_clip,
                    })
                    .unwrap();
            }
            Op::ShapeRectCorners(a, r, fill, stroke, stroke_width) => {
                buffer
                    .push_shape_rect(&ShapeRect {
                        rect: rect(&a[0..4]),
                        size: size(&a[4..6]),
                        radii: Radii::PerCorner(radii(*r)),
                        fill: Color::from_rgba_u32(*fill),
                        stroke: Color::from_rgba_u32(*stroke),
                        stroke_width: *stroke_width as f32,
                        emulated_clip: false,
                    })
                    .unwrap();
            }
            Op::Glow(a, color, intensity) => buffer.push_glow(&Glow {
                rect: rect(a),
                color: Color::from_rgba_u32(*color),
                intensity: *intensity as f32,
            }),
            Op::Shadow(a, color, r, offset, tail) => buffer.push_shadow(&Shadow {
                rect: rect(a),
                color: Color::from_rgba_u32(*color),
                radii: radii(*r),
                size: Size { w: tail[0] as f32, h: tail[1] as f32 },
                offset: [offset[0] as f32, offset[1] as f32],
                blur: tail[2] as f32,
            }),
            Op::LinearGradient(a, from, to, dir) => buffer.push_gradient(&Gradient::Linear {
                rect: rect(&a[0..4]),
                size: size(&a[4..6]),
                radius: a[6] as f32,
                from: Color::from_rgba_u32(*from),
                to: Color::from_rgba_u32(*to),
                direction: [dir[0] as f32, dir[1] as f32],
            }),
            Op::RadialGradient(a, from, to) => buffer.push_gradient(&Gradient::Radial {
                rect: rect(&a[0..4]),
                size: size(&a[4..6]),
                radius: a[6] as f32,
                from: Color::from_rgba_u32(*from),
                to: Color::from_rgba_u32(*to),
            }),
            Op::Scissor([x, y, w, h]) => buffer.push_scissor(Scissor { x: *x, y: *y, w: *w, h: *h }),
        }
    }

    /// `{"method": "...", "args": [...]}`: the call the TypeScript test replays.
    fn json(&self) -> String {
        let (method, args) = match self {
            Op::ShapeRect(a, fill, stroke, width) => {
                ("appendShapeRect", format!("{}, {fill}, {stroke}, {width}", num_list(a)))
            }
            Op::ShapeRectEmulated(a, fill, stroke, width) => {
                ("appendShapeRectEmulated", format!("{}, {fill}, {stroke}, {width}", num_list(a)))
            }
            Op::ShapeRectCorners(a, r, fill, stroke, width) => (
                "appendShapeRectCorners",
                format!("{}, [{}], {fill}, {stroke}, {width}", num_list(a), num_list(r)),
            ),
            Op::Glow(a, color, intensity) => ("appendGlow", format!("{}, {color}, {intensity}", num_list(a))),
            Op::Shadow(a, color, r, offset, tail) => (
                "appendShadow",
                format!(
                    "{}, {color}, [{}], {}, {}, {}, {}, {}",
                    num_list(a),
                    num_list(r),
                    tail[0],
                    tail[1],
                    offset[0],
                    offset[1],
                    tail[2]
                ),
            ),
            Op::LinearGradient(a, from, to, dir) => (
                "appendLinearGradient",
                format!("{}, {from}, {to}, {}, {}", num_list(a), dir[0], dir[1]),
            ),
            Op::RadialGradient(a, from, to) => ("appendRadialGradient", format!("{}, {from}, {to}", num_list(a))),
            Op::Scissor(a) => (
                "appendScissor",
                a.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(", "),
            ),
        };
        format!("{{ \"method\": \"{method}\", \"args\": [{args}] }}")
    }
}

fn vectors() -> Vec<(&'static str, Vec<Op>)> {
    let ndc = [-1.0, 1.0, 2.0, -2.0];
    let r7 = |box_w: f64, box_h: f64, radius: f64| [ndc[0], ndc[1], ndc[2], ndc[3], box_w, box_h, radius];
    vec![
        ("shape rect with stroke", vec![Op::ShapeRect(r7(64.0, 32.0, 6.0), 0x3366ccff, 0xffcc00ff, 2.0)]),
        ("shape rect without stroke width", vec![Op::ShapeRect(r7(64.0, 32.0, 0.0), 0x11223344, 0xffffffff, 0.0)]),
        ("shape rect transparent fill and stroke", vec![Op::ShapeRect(r7(8.0, 8.0, 1.5), 0x11223300, 0x44556600, 3.0)]),
        (
            "shape rect fractional coordinates",
            vec![Op::ShapeRect([-0.3, 0.7, 0.1, -0.2, 12.5, 7.25, 3.3], 0x7f7f7f7f, 0x01020304, 0.1)],
        ),
        ("shape rect emulated clip", vec![Op::ShapeRectEmulated(r7(40.0, 40.0, 8.0), 0x4080c0a0, 0xffffffff, 1.0)]),
        (
            "per-corner shape rect",
            vec![Op::ShapeRectCorners(
                [-0.5, 0.5, 1.0, -1.0, 30.0, 30.0],
                [12.0, 0.0, 6.5, 4.0],
                0xee5522ff,
                0x112233ff,
                2.0,
            )],
        ),
        ("glow", vec![Op::Glow([-0.25, 0.25, 0.5, -0.5], 0x88aaffff, 0.75)]),
        (
            "shadow",
            vec![Op::Shadow(
                [-0.5, 0.5, 1.0, -1.0],
                0x000000b0,
                [8.0, 8.0, 4.0, 0.0],
                [2.0, 4.0],
                [40.0, 24.0, 6.0],
            )],
        ),
        (
            "linear gradient",
            vec![Op::LinearGradient(r7(64.0, 32.0, 8.0), 0xff0000ff, 0x0000ffff, [0.8191520442889918, 0.573576436351046])],
        ),
        ("radial gradient", vec![Op::RadialGradient(r7(64.0, 64.0, 0.0), 0xffffffff, 0x000000ff)]),
        ("scissor and reset", vec![Op::Scissor([8, 8, 24, 24]), Op::Scissor([0, 0, 0, 0]), Op::Scissor([4294967295, 1, 2, 3])]),
        (
            "coalesced runs",
            vec![
                Op::ShapeRect(r7(10.0, 10.0, 1.0), 0xff0000ff, 0, 0.0),
                Op::ShapeRect(r7(20.0, 20.0, 2.0), 0x00ff00ff, 0, 0.0),
                Op::ShapeRect(r7(30.0, 30.0, 3.0), 0x0000ffff, 0, 0.0),
                Op::Glow([0.0, 0.0, 0.5, -0.5], 0xffffffff, 1.0),
                Op::Glow([0.5, 0.5, 0.5, -0.5], 0xff00ffff, 2.0),
                Op::ShapeRect(r7(40.0, 40.0, 4.0), 0xffff00ff, 0, 0.0),
                Op::ShapeRectEmulated(r7(40.0, 40.0, 4.0), 0xffff00ff, 0, 0.0),
            ],
        ),
        (
            "mixed frame",
            vec![
                Op::Shadow([-0.5, 0.5, 1.0, -1.0], 0x00000080, [8.0; 4], [0.0, 4.0], [32.0, 32.0, 12.0]),
                Op::Scissor([4, 4, 56, 56]),
                Op::ShapeRectCorners([-0.5, 0.5, 1.0, -1.0, 32.0, 32.0], [8.0, 8.0, 0.0, 0.0], 0xffffffff, 0, 0.0),
                Op::LinearGradient(r7(32.0, 32.0, 4.0), 0x102030ff, 0x405060ff, [1.0, 0.0]),
                Op::Scissor([0, 0, 0, 0]),
                Op::Glow([-0.6, 0.6, 1.2, -1.2], 0x88aaff80, 0.5),
            ],
        ),
    ]
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The f32 bits of `channel / 255` for every channel value, read back from an encoded
/// glow so the whole typed path is exercised, not just `Color::to_f32`.
fn color_bits_table() -> Vec<String> {
    (0..=255u8)
        .map(|value| {
            let mut buffer = CommandBuffer::new();
            buffer.push_glow(&Glow {
                rect: Rect::default(),
                color: Color::rgba(value, value, value, value),
                intensity: 0.0,
            });
            let command = buffer.commands().next().unwrap();
            let channel = |i: usize| u32::from_le_bytes(command.instances[16 + i * 4..20 + i * 4].try_into().unwrap());
            let bits = channel(0);
            assert!((1..4).all(|i| channel(i) == bits));
            format!("{bits:08x}")
        })
        .collect()
}

#[test]
fn test_golden_vectors_match_the_checked_in_file() {
    let mut json = String::new();
    json.push_str("{\n  \"colorF32Bits\": [\n");
    let table = color_bits_table();
    let rows: Vec<String> = table
        .chunks(8)
        .map(|row| format!("    {}", row.iter().map(|b| format!("\"{b}\"")).collect::<Vec<_>>().join(", ")))
        .collect();
    json.push_str(&rows.join(",\n"));
    json.push_str("\n  ],\n  \"vectors\": [\n");
    let mut entries = Vec::new();
    for (name, ops) in vectors() {
        let mut buffer = CommandBuffer::new();
        for op in &ops {
            op.apply(&mut buffer);
        }
        let mut bytes = Vec::new();
        buffer.encode_wire(&mut bytes);
        let calls: Vec<String> = ops.iter().map(|op| format!("        {}", op.json())).collect();
        entries.push(format!(
            "    {{\n      \"name\": \"{name}\",\n      \"ops\": [\n{}\n      ],\n      \"hex\": \"{}\"\n    }}",
            calls.join(",\n"),
            hex(&bytes)
        ));
    }
    json.push_str(&entries.join(",\n"));
    json.push_str("\n  ]\n}\n");
    check_file(VECTORS_PATH, &json);
}
