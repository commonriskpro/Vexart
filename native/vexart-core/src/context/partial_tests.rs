//! Partial (dirty-region) emission, end to end through the safe `Context` API: a layer scene
//! changes frame by frame, `recompose` redoes only the damage, `emit_frame` sends patches,
//! and a model of the terminal applies the bytes. After every frame the terminal's image
//! must equal a full readback of the final target, byte for byte.

use super::*;
use crate::composite::{DamagePolicy, ImageQuad, LayerQuad, PixelRect};
use crate::error::Error;
use crate::kitty::partial::{probe_image_id, PartialEmit, PartialStatus};
use crate::kitty::writer::test_sink::TestSink;
use crate::paint::instances::BridgeShapeRectInstance;
use crate::wire::{GRAPH_MAGIC, GRAPH_VERSION};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use std::io::Read;

static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

const W: u32 = 320;
const H: u32 = 200;
const IMAGE_ID: u32 = 77;

// ─── A model of the terminal ──────────────────────────────────────────────

/// What a Kitty graphics terminal keeps for one image: the pixels of its root frame, changed
/// only by whole transmits and by `a=f` edits of rectangles, exactly as the spec says.
#[derive(Default)]
struct Terminal {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
    fulls: usize,
    patches: usize,
    patch_pixels: u64,
    chunk: Option<(String, Vec<u8>)>,
    log: Vec<String>,
}

fn key<'a>(control: &'a str, name: &str) -> Option<&'a str> {
    control.split(',').find_map(|pair| pair.strip_prefix(name)?.strip_prefix('='))
}

impl Terminal {
    fn feed(&mut self, bytes: &[u8]) {
        let mut rest = bytes;
        while let Some(start) = rest.windows(3).position(|w| w == b"\x1b_G") {
            let after = &rest[start + 3..];
            let end = after.windows(2).position(|w| w == b"\x1b\\").expect("an unterminated APC");
            let body = std::str::from_utf8(&after[..end]).expect("APC bodies are ASCII");
            let (control, payload) = body.split_once(';').unwrap_or((body, ""));
            self.command(control, payload);
            rest = &after[end + 2..];
        }
    }

    fn command(&mut self, control: &str, payload: &str) {
        self.log.push(control.to_string());
        let (head, mut data) = match self.chunk.take() {
            Some(pending) if key(control, "i").is_none() => pending,
            Some(_) => panic!("a command arrived inside a chunked transfer: {control}"),
            None => (control.to_string(), Vec::new()),
        };
        let action = key(&head, "a").unwrap_or("t").to_string();
        if !matches!(action.as_str(), "t" | "T" | "f") {
            assert!(!matches!(action.as_str(), "a" | "c"), "no animation control is expected: {control}");
            return;
        }
        if key(&head, "t") == Some("s") {
            let name = String::from_utf8(B64.decode(payload).unwrap()).unwrap();
            let size: usize = key(&head, "S").unwrap().parse().unwrap();
            data = read_shm(&name, size);
        } else {
            data.extend(B64.decode(payload).expect("base64 payload"));
        }
        if key(control, "m") == Some("1") {
            self.chunk = Some((head, data));
            return;
        }
        let pixels = if key(&head, "o") == Some("z") {
            let mut out = Vec::new();
            flate2::read::ZlibDecoder::new(&data[..]).read_to_end(&mut out).expect("valid zlib");
            out
        } else {
            data
        };
        let (s, v): (u32, u32) = (key(&head, "s").unwrap().parse().unwrap(), key(&head, "v").unwrap().parse().unwrap());
        assert_eq!(pixels.len(), (s * v * 4) as usize, "payload size of {head}");
        if action == "f" {
            assert_eq!(key(&head, "r"), Some("1"), "patches edit the root frame: {head}");
            assert_eq!(key(&head, "X"), Some("1"), "patches overwrite: {head}");
            assert_eq!(key(&head, "q"), Some("1"), "patches ask only for error replies: {head}");
            let (x, y): (u32, u32) = (key(&head, "x").unwrap().parse().unwrap(), key(&head, "y").unwrap().parse().unwrap());
            assert!(x + s <= self.width && y + v <= self.height, "patch outside the image: {head}");
            for row in 0..v {
                let dst = (((y + row) * self.width + x) * 4) as usize;
                self.pixels[dst..dst + (s * 4) as usize].copy_from_slice(&pixels[(row * s * 4) as usize..((row + 1) * s * 4) as usize]);
            }
            self.patches += 1;
            self.patch_pixels += u64::from(s) * u64::from(v);
        } else {
            self.width = s;
            self.height = v;
            self.pixels = pixels;
            self.fulls += 1;
        }
    }
}

fn read_shm(name: &str, size: usize) -> Vec<u8> {
    use nix::fcntl::OFlag;
    use nix::sys::mman::{mmap, munmap, shm_open, shm_unlink, MapFlags, ProtFlags};
    use nix::sys::stat::Mode;
    use std::num::NonZeroUsize;
    let name = std::ffi::CString::new(name).unwrap();
    let fd = shm_open(name.as_c_str(), OFlag::O_RDONLY, Mode::empty()).expect("the segment exists");
    let mapped = unsafe {
        mmap(None, NonZeroUsize::new(size).unwrap(), ProtFlags::PROT_READ, MapFlags::MAP_SHARED, &fd, 0).unwrap()
    };
    let bytes = unsafe { std::slice::from_raw_parts(mapped.as_ptr().cast::<u8>(), size) }.to_vec();
    unsafe { munmap(mapped, size).unwrap() };
    shm_unlink(name.as_c_str()).unwrap();
    bytes
}

// ─── A scene ──────────────────────────────────────────────────────────────

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u32) -> u32 {
        (self.next() % u64::from(n.max(1))) as u32
    }
}

fn rect_graph(w: u32, h: u32, rect: PixelRect, color: [f32; 4]) -> Vec<u8> {
    let instance = BridgeShapeRectInstance {
        x: rect.x as f32 / w as f32 * 2.0 - 1.0,
        y: 1.0 - rect.y as f32 / h as f32 * 2.0,
        w: rect.w as f32 / w as f32 * 2.0,
        h: -(rect.h as f32 / h as f32 * 2.0),
        fill_r: color[0],
        fill_g: color[1],
        fill_b: color[2],
        fill_a: color[3],
        has_fill: 1.0,
        size_x: rect.w as f32,
        size_y: rect.h as f32,
        ..Default::default()
    };
    let payload = bytemuck::bytes_of(&instance);
    let total = 8 + payload.len();
    let mut buf = vec![0u8; 16 + total];
    buf[0..4].copy_from_slice(&GRAPH_MAGIC.to_le_bytes());
    buf[4..8].copy_from_slice(&GRAPH_VERSION.to_le_bytes());
    buf[8..12].copy_from_slice(&1u32.to_le_bytes());
    buf[12..16].copy_from_slice(&(total as u32).to_le_bytes());
    buf[16..18].copy_from_slice(&1u16.to_le_bytes());
    buf[20..24].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    buf[24..24 + payload.len()].copy_from_slice(payload);
    buf
}

fn quad(source: TargetId, rect: PixelRect, opacity: f32) -> LayerQuad {
    let ndc = |x: u32, y: u32| [x as f32 / W as f32 * 2.0 - 1.0, 1.0 - y as f32 / H as f32 * 2.0];
    LayerQuad {
        source,
        quad: ImageQuad {
            // The batch layout's order: top-left, top-right, bottom-left, bottom-right.
            corners: [ndc(rect.x, rect.y), ndc(rect.right(), rect.y), ndc(rect.x, rect.bottom()), ndc(rect.right(), rect.bottom())],
            opacity,
            fit: [0.0, 0.0],
            radius: 0.0,
        },
    }
}

/// Three layers: an opaque background, a translucent layer of rectangles that the test
/// edits, and a small translucent layer that moves.
struct Scene {
    background: TargetId,
    overlay: TargetId,
    sprite: TargetId,
    target: TargetId,
    reference: TargetId,
    boxes: Vec<(PixelRect, [f32; 4])>,
    sprite_rect: PixelRect,
}

impl Scene {
    fn new(context: &mut Context) -> Self {
        let background = context.create_target(W, H).unwrap();
        let overlay = context.create_target(W, H).unwrap();
        let sprite = context.create_target(64, 40).unwrap();
        let target = context.create_target(W, H).unwrap();
        let reference = context.create_target(W, H).unwrap();
        // Opaque only above the bottom strip: there the final pixels depend on what the
        // overlay and the sprite leave, so stale pixels would show if a rectangle were not reset.
        context.begin_layer(background, LoadMode::Clear(Color::from_rgba_u32(0))).unwrap();
        context.dispatch(background, &rect_graph(W, H, PixelRect::new(0, 0, W, H - 40), [0.06, 0.09, 0.12, 1.0])).unwrap();
        for (i, y) in (0..H - 40).step_by(20).enumerate() {
            let shade = 0.2 + 0.05 * (i % 5) as f32;
            context.dispatch(background, &rect_graph(W, H, PixelRect::new(0, y, W, 10), [shade, 0.3, 0.5, 1.0])).unwrap();
        }
        context.end_layer(background).unwrap();
        context.begin_layer(sprite, LoadMode::Clear(Color::from_rgba_u32(0xff8000c0))).unwrap();
        context.dispatch(sprite, &rect_graph(64, 40, PixelRect::new(8, 8, 20, 12), [0.0, 1.0, 0.2, 0.6])).unwrap();
        context.end_layer(sprite).unwrap();
        let mut scene = Self { background, overlay, sprite, target, reference, boxes: Vec::new(), sprite_rect: PixelRect::new(10, 10, 64, 40) };
        scene.repaint_overlay(context);
        scene
    }

    /// The overlay is repainted whole from its list, as the engine repaints a layer.
    fn repaint_overlay(&mut self, context: &mut Context) {
        context.begin_layer(self.overlay, LoadMode::Clear(Color::from_rgba_u32(0))).unwrap();
        for (rect, color) in &self.boxes {
            context.dispatch(self.overlay, &rect_graph(W, H, *rect, *color)).unwrap();
        }
        context.end_layer(self.overlay).unwrap();
    }

    fn layers(&self) -> Vec<LayerQuad> {
        vec![
            quad(self.background, PixelRect::new(0, 0, W, H), 1.0),
            quad(self.overlay, PixelRect::new(0, 0, W, H), 1.0),
            quad(self.sprite, self.sprite_rect, 0.8),
        ]
    }

    /// Apply a random edit; returns the damage it caused (padded by one pixel, as an engine
    /// would pad anti-aliased edges).
    fn mutate(&mut self, context: &mut Context, rng: &mut Rng, big: bool) -> Vec<PixelRect> {
        let pad = |rect: PixelRect| {
            let (x, y) = (rect.x.saturating_sub(1), rect.y.saturating_sub(1));
            PixelRect::new(x, y, (rect.right() + 1).min(W) - x, (rect.bottom() + 1).min(H) - y)
        };
        let mut damage = Vec::new();
        match rng.below(if big { 2 } else { 3 }) {
            0 | 2 => {
                // Add or remove a box in the overlay.
                if !self.boxes.is_empty() && rng.below(3) == 0 {
                    let (gone, _) = self.boxes.remove(rng.below(self.boxes.len() as u32) as usize);
                    damage.push(pad(gone));
                } else {
                    let (w, h) = if big { (W / 2 + rng.below(W / 2), H / 2 + rng.below(H / 2)) } else { (4 + rng.below(60), 4 + rng.below(40)) };
                    let rect = PixelRect::new(rng.below(W - w), rng.below(H - h), w, h);
                    let color = [rng.below(255) as f32 / 255.0, rng.below(255) as f32 / 255.0, rng.below(255) as f32 / 255.0, 0.3 + rng.below(70) as f32 / 100.0];
                    self.boxes.push((rect, color));
                    damage.push(pad(rect));
                }
                self.repaint_overlay(context);
            }
            _ => {
                // Move the sprite: damage is where it was and where it is.
                let old = self.sprite_rect;
                self.sprite_rect = PixelRect::new(rng.below(W - 64), rng.below(H - 40), 64, 40);
                damage.push(pad(old));
                damage.push(pad(self.sprite_rect));
            }
        }
        damage
    }
}

/// Patch exactly when the damaged pixels are at most half of the target, whatever the number of
/// rectangles: the rule these scenes were written against, expressed as costs. The default
/// policy depends on measured constants; the tests that pin boundaries use this one.
const HALF: DamagePolicy = DamagePolicy { rect_ns: 0, patch_pixel_ps: 2_000, full_pixel_ps: 1_000 };

fn context(mode: TransportMode, probe: bool) -> Option<(Context, TestSink)> {
    context_with(mode, probe, HALF)
}

fn context_with(mode: TransportMode, probe: bool, policy: DamagePolicy) -> Option<(Context, TestSink)> {
    let sink = TestSink::default();
    let config = ContextConfig {
        output: Output::Writer(Box::new(sink.clone())),
        transport: mode,
        partial_emit: Some(PartialEmit { probe, policy }),
        ..ContextConfig::default()
    };
    match Context::new(config) {
        Ok(context) => Some((context, sink)),
        Err(Error::GpuInit(_)) => None,
        Err(error) => panic!("unexpected context error: {error}"),
    }
}

fn present(context: &mut Context, scene: &Scene, damage: Option<&[PixelRect]>, mode: TransportMode) -> Recomposed {
    let recomposed = context.recompose(scene.target, &scene.layers(), damage).unwrap();
    match mode {
        TransportMode::Direct => context.emit_frame(scene.target, IMAGE_ID).unwrap(),
        TransportMode::Shm => context.emit_frame_shm_ring(scene.target, IMAGE_ID).unwrap(),
    };
    recomposed
}

/// The oracle: every layer drawn over a cleared target of its own, whole, as a full frame
/// would be composed. Independent of the retained target's history.
fn reference(context: &mut Context, scene: &Scene) -> Vec<u8> {
    let target = scene.reference;
    assert_eq!(context.recompose(target, &scene.layers(), None).unwrap(), Recomposed::Full);
    readback(context, target)
}

fn readback(context: &mut Context, target: TargetId) -> Vec<u8> {
    let mut pixels = vec![0u8; (W * H * 4) as usize];
    context.readback_rgba(target, &mut pixels).unwrap();
    pixels
}

fn assert_same(terminal: &Terminal, expected: &[u8], frame: usize) {
    assert_eq!((terminal.width, terminal.height), (W, H));
    if let Some(at) = terminal.pixels.iter().zip(expected).position(|(a, b)| a != b) {
        let px = at / 4;
        panic!("frame {frame}: terminal differs from the full readback at pixel ({}, {}) channel {}: {} != {}", px as u32 % W, px as u32 / W, at % 4, terminal.pixels[at], expected[at]);
    }
}

fn run_sequence(mode: TransportMode, seed: u64, frames: usize, big_every: usize) {
    run_sequence_with(mode, seed, frames, big_every, HALF);
}

fn run_sequence_with(mode: TransportMode, seed: u64, frames: usize, big_every: usize, policy: DamagePolicy) {
    let Some((mut context, sink)) = context_with(mode, false, policy) else { return };
    let mut scene = Scene::new(&mut context);
    let mut terminal = Terminal::default();
    let mut rng = Rng(seed);
    // Frame 0: no damage known, so a full compose and a full transmit.
    assert_eq!(present(&mut context, &scene, None, mode), Recomposed::Full);
    terminal.feed(&sink.take_writes().concat());
    assert_eq!(terminal.fulls, 1);
    assert_same(&terminal, &readback(&mut context, scene.target), 0);
    let mut damaged = 0;
    for frame in 1..=frames {
        let big = big_every > 0 && frame % big_every == 0;
        let damage = scene.mutate(&mut context, &mut rng, big);
        let recomposed = present(&mut context, &scene, Some(&damage), mode);
        if recomposed == Recomposed::Damaged {
            damaged += 1;
        }
        terminal.feed(&sink.take_writes().concat());
        let expected = reference(&mut context, &scene);
        let retained = readback(&mut context, scene.target);
        if let Some(at) = retained.iter().zip(&expected).position(|(a, b)| a != b) {
            let n = retained.iter().zip(&expected).filter(|(a, b)| a != b).count();
            let px = at / 4;
            panic!("frame {frame}: the retained target differs from a full recomposition at ({}, {}): {:?} vs {:?} ({n} bytes differ); damage {:?}; sprite {:?}; boxes {:?}; prev frame sprite/boxes see log", px as u32 % W, px as u32 / W, &retained[px * 4..px * 4 + 4], &expected[px * 4..px * 4 + 4], damage, scene.sprite_rect, scene.boxes);
        }
        assert_same(&terminal, &expected, frame);
    }
    assert!(damaged > 0 && terminal.patches > 0, "the sequence never used the partial path ({damaged} damaged, {} patches)", terminal.patches);
    if big_every > 0 {
        assert!(terminal.fulls > 1, "large damage must fall back to full frames ({} fulls)", terminal.fulls);
    }
}

#[test]
fn test_patched_image_equals_full_readback_direct() {
    run_sequence(TransportMode::Direct, 0x9e37_79b9_7f4a_7c15, 120, 0);
}

#[test]
fn test_patched_image_equals_full_readback_shm() {
    let _lock = serial();
    run_sequence(TransportMode::Shm, 0xd1b5_4a32_d192_ed03, 120, 0);
}

/// Patch whatever the damage, and never merge two rectangles that do not already overlap or
/// touch: every rectangle of a frame is its own patch, as the planner would leave scattered
/// ones that are far apart.
const SCATTERED: DamagePolicy = DamagePolicy { rect_ns: 0, patch_pixel_ps: 1_000_000, full_pixel_ps: u32::MAX };

/// Put an opaque-ish box in the overlay at each of `rects` (a visible edit inside every one) and
/// return them as the frame's damage, padded by a pixel as `mutate` does.
fn edit_inside(scene: &mut Scene, context: &mut Context, rects: &[PixelRect], shade: f32) -> Vec<PixelRect> {
    for (i, rect) in rects.iter().enumerate() {
        let color = [shade, 0.2 + 0.1 * (i % 7) as f32, 1.0 - shade, 0.85];
        scene.boxes.push((*rect, color));
    }
    scene.repaint_overlay(context);
    rects
        .iter()
        .map(|rect| {
            let (x, y) = (rect.x.saturating_sub(1), rect.y.saturating_sub(1));
            PixelRect::new(x, y, (rect.right() + 1).min(W) - x, (rect.bottom() + 1).min(H) - y)
        })
        .collect()
}

/// Frames whose damage is many rectangles: scattered ones, overlapping ones, ones touching every
/// edge and corner of the target, single pixels, whole-width and whole-height strips. Each frame
/// is sent as one patch per rectangle (nothing merges rectangles that do not share pixels) and after each the terminal's image,
/// and the retained target, must equal a full recomposition, byte for byte.
fn run_rect_patterns(mode: TransportMode) {
    let _lock = serial();
    let Some((mut context, sink)) = context_with(mode, false, SCATTERED) else { return };
    let mut scene = Scene::new(&mut context);
    let mut terminal = Terminal::default();
    assert_eq!(present(&mut context, &scene, None, mode), Recomposed::Full);
    terminal.feed(&sink.take_writes().concat());
    let scattered: Vec<PixelRect> = (0..20).map(|i| PixelRect::new(5 + (i % 5) * 61, 4 + (i / 5) * 47, 6 + i % 9, 5 + i % 7)).collect();
    let patterns: Vec<(&str, Vec<PixelRect>)> = vec![
        ("twenty scattered rectangles", scattered),
        ("overlapping rectangles", vec![PixelRect::new(20, 20, 60, 40), PixelRect::new(50, 30, 60, 40), PixelRect::new(40, 10, 20, 90)]),
        ("one inside another", vec![PixelRect::new(100, 60, 80, 60), PixelRect::new(110, 70, 10, 10)]),
        ("the four corners", vec![PixelRect::new(0, 0, 9, 7), PixelRect::new(W - 9, 0, 9, 7), PixelRect::new(0, H - 7, 9, 7), PixelRect::new(W - 9, H - 7, 9, 7)]),
        ("whole-width and whole-height strips", vec![PixelRect::new(0, 90, W, 3), PixelRect::new(150, 0, 3, H)]),
        ("single pixels", vec![PixelRect::new(0, 0, 1, 1), PixelRect::new(W - 1, H - 1, 1, 1), PixelRect::new(77, 33, 1, 1)]),
        ("one rectangle", vec![PixelRect::new(30, 30, 100, 100)]),
    ];
    for (frame, (name, rects)) in patterns.iter().enumerate() {
        let patches_before = terminal.patches;
        let damage = edit_inside(&mut scene, &mut context, rects, 0.2 + 0.1 * frame as f32);
        assert_eq!(present(&mut context, &scene, Some(&damage), mode), Recomposed::Damaged, "{name}");
        terminal.feed(&sink.take_writes().concat());
        let sent = terminal.patches - patches_before;
        if name.contains("overlapping") || name.contains("inside") {
            // Rectangles that share pixels may be sent merged (sending the shared ones twice costs more).
            assert!((1..=rects.len()).contains(&sent), "{name}: {sent} patches");
        } else {
            assert_eq!(sent, rects.len(), "{name}: one patch per rectangle");
        }
        let expected = reference(&mut context, &scene);
        assert_eq!(readback(&mut context, scene.target), expected, "{name}: the retained target");
        assert_same(&terminal, &expected, frame);
    }
    assert_eq!(terminal.fulls, 1, "every frame after the first was patches");
}

#[test]
fn test_scattered_overlapping_and_edge_rects_patch_pixel_exact_direct() {
    run_rect_patterns(TransportMode::Direct);
}

#[test]
fn test_scattered_overlapping_and_edge_rects_patch_pixel_exact_shm() {
    run_rect_patterns(TransportMode::Shm);
}

/// The number of rectangles and their sizes change from frame to frame (one to thirty, a few
/// pixels to most of the target), through the ring: segment groups of every size, taken and
/// released in turn, and the image never differs from a full recomposition.
#[test]
fn test_rect_count_and_sizes_changing_frame_to_frame_stay_exact_shm() {
    let _lock = serial();
    let mode = TransportMode::Shm;
    for policy in [SCATTERED, DamagePolicy::default()] {
        let Some((mut context, sink)) = context_with(mode, false, policy) else { return };
        let mut scene = Scene::new(&mut context);
        let mut terminal = Terminal::default();
        let mut rng = Rng(0xfeed_beef_0bad_f00d);
        present(&mut context, &scene, None, mode);
        terminal.feed(&sink.take_writes().concat());
        let mut most = 0;
        for frame in 1..=60 {
            let count = 1 + rng.below(30) as usize;
            let rects: Vec<PixelRect> = (0..count)
                .map(|_| {
                    let (w, h) = (1 + rng.below(if frame % 7 == 0 { W } else { 50 }), 1 + rng.below(if frame % 7 == 0 { H } else { 40 }));
                    PixelRect::new(rng.below(W - w + 1), rng.below(H - h + 1), w, h)
                })
                .collect();
            let patches_before = terminal.patches;
            let damage = edit_inside(&mut scene, &mut context, &rects, (frame % 10) as f32 / 10.0);
            present(&mut context, &scene, Some(&damage), mode);
            terminal.feed(&sink.take_writes().concat());
            most = most.max(terminal.patches - patches_before);
            let expected = reference(&mut context, &scene);
            assert_eq!(readback(&mut context, scene.target), expected, "frame {frame}: the retained target");
            assert_same(&terminal, &expected, frame);
            // The overlay only grows here; keep it from becoming a wall of boxes.
            if scene.boxes.len() > 120 {
                scene.boxes.drain(..60);
                scene.repaint_overlay(&mut context);
                present(&mut context, &scene, None, mode);
                terminal.feed(&sink.take_writes().concat());
            }
        }
        assert!(most > 3, "frames of more rectangles than the ring has slots were sent as patches ({most})");
    }
}

/// A frame of many patches is one ring slot: the terminal not having read them yet holds the
/// slot, and three such frames in flight hold all three, exactly as three whole frames do.
#[test]
fn test_a_frame_of_many_patches_holds_one_ring_slot_until_every_segment_is_read() {
    let _lock = serial();
    let mode = TransportMode::Shm;
    let Some((mut context, sink)) = context_with(mode, false, SCATTERED) else { return };
    let mut scene = Scene::new(&mut context);
    let mut terminal = Terminal::default();
    present(&mut context, &scene, None, mode);
    terminal.feed(&sink.take_writes().concat());
    let rects: Vec<PixelRect> = (0..12).map(|i| PixelRect::new(8 + (i % 4) * 70, 8 + (i / 4) * 60, 20, 20)).collect();
    // Three frames of twelve segments each, none read: the ring is full for a fourth.
    let mut unread = Vec::new();
    for round in 0..3 {
        let damage = edit_inside(&mut scene, &mut context, &rects, 0.1 * round as f32);
        context.recompose(scene.target, &scene.layers(), Some(&damage)).unwrap();
        context.emit_frame_shm_ring(scene.target, IMAGE_ID).unwrap();
        unread.push(sink.take_writes().concat());
    }
    let damage = edit_inside(&mut scene, &mut context, &rects, 0.9);
    context.recompose(scene.target, &scene.layers(), Some(&damage)).unwrap();
    assert_eq!(context.emit_frame_shm_ring(scene.target, IMAGE_ID).unwrap_err(), Error::ShmRingFull);
    // The terminal reads the oldest frame's segments: its slot is free again.
    terminal.feed(&unread.remove(0));
    context.emit_frame_shm_ring(scene.target, IMAGE_ID).unwrap();
    unread.into_iter().for_each(|bytes| terminal.feed(&bytes));
    terminal.feed(&sink.take_writes().concat());
}

#[test]
fn test_large_damage_falls_back_to_full_frames_and_stays_equal() {
    run_sequence(TransportMode::Direct, 0x2545_f491_4f6c_dd1d, 60, 7);
    let _lock = serial();
    run_sequence(TransportMode::Shm, 0x1234_5678_9abc_def1, 60, 7);
}

/// `plan_recompose` is the same rule `recompose` and the emitter apply, answered before
/// anything is drawn: patch only when armed, retained and within the policy; the threshold is
/// exactly half of the target (here 320 x 100 of 320 x 200 pixels).
#[test]
fn test_plan_recompose_follows_the_policy_and_the_arming_state() {
    let Some((mut context, sink)) = context(TransportMode::Direct, true) else { return };
    let scene = Scene::new(&mut context);
    let small = [PixelRect::new(0, 0, 40, 20)];
    let half = [PixelRect::new(0, 0, W, H / 2)];
    let over = [PixelRect::new(0, 0, W, H / 2 + 1)];
    // Not retained yet: whole.
    assert_eq!(context.plan_recompose(scene.target, &small), Recomposed::Full);
    present(&mut context, &scene, None, TransportMode::Direct);
    // Retained, but the probe is unanswered: the emitter would send the frame whole, so whole.
    assert_eq!(context.partial_emit_status(), PartialStatus::Probing);
    assert_eq!(context.plan_recompose(scene.target, &small), Recomposed::Full);
    context.observe_terminal_input(format!("\x1b_Gi={},r=1;OK\x1b\\", probe_image_id()).as_bytes());
    assert_eq!(context.partial_emit_status(), PartialStatus::Armed);
    assert_eq!(context.plan_recompose(scene.target, &small), Recomposed::Damaged);
    assert_eq!(context.plan_recompose(scene.target, &half), Recomposed::Damaged);
    assert_eq!(context.plan_recompose(scene.target, &over), Recomposed::Full);
    assert_eq!(context.plan_recompose(scene.target, &[]), Recomposed::Unchanged);
    assert_eq!(context.plan_recompose(scene.target, &[PixelRect::new(W + 10, 0, 5, 5)]), Recomposed::Unchanged);
    // The prediction is what recompose then does.
    assert_eq!(context.recompose(scene.target, &scene.layers(), Some(&half)).unwrap(), Recomposed::Damaged);
    assert_eq!(context.recompose(scene.target, &scene.layers(), Some(&over)).unwrap(), Recomposed::Full);
    drop(sink);
}

/// Painting a frame straight onto the final target (no scene to recompose from) and declaring
/// it with `mark_composed` keeps patching available: across any mix of the two paths the
/// terminal's image equals a full recomposition after every frame, and a frame painted
/// directly is not followed by a whole recompose.
#[test]
fn test_frames_painted_straight_onto_the_target_interleave_with_patches() {
    for (mode, seed) in [(TransportMode::Direct, 0x9e37_79b9_7f4a_7c15u64), (TransportMode::Shm, 0x0123_4567_89ab_cdef)] {
        let _lock = serial();
        let Some((mut context, sink)) = context(mode, false) else { return };
        let mut scene = Scene::new(&mut context);
        let mut terminal = Terminal::default();
        let mut rng = Rng(seed);
        let (mut direct, mut damaged) = (0, 0);
        let mut damage: Option<Vec<PixelRect>> = None;
        for frame in 0..80 {
            let plan = match &damage {
                Some(damage) => context.plan_recompose(scene.target, damage),
                None => Recomposed::Full,
            };
            if plan == Recomposed::Full {
                // The caller's own paint of the whole target, then the declaration.
                context.begin_layer(scene.target, LoadMode::Clear(Color::from_rgba_u32(0))).unwrap();
                context.composite_layers(scene.target, &scene.layers()).unwrap();
                context.end_layer(scene.target).unwrap();
                context.mark_composed(scene.target).unwrap();
                direct += 1;
            } else {
                assert_eq!(context.recompose(scene.target, &scene.layers(), damage.as_deref()).unwrap(), Recomposed::Damaged);
                damaged += 1;
            }
            match mode {
                TransportMode::Direct => context.emit_frame(scene.target, IMAGE_ID).unwrap(),
                TransportMode::Shm => context.emit_frame_shm_ring(scene.target, IMAGE_ID).unwrap(),
            };
            terminal.feed(&sink.take_writes().concat());
            let expected = reference(&mut context, &scene);
            assert_eq!(readback(&mut context, scene.target), expected, "frame {frame}: the retained target");
            assert_same(&terminal, &expected, frame);
            let mutated = scene.mutate(&mut context, &mut rng, frame % 5 == 4);
            // Every fifth frame reports far more than the policy allows (over-reporting is legal).
            damage = Some(if frame % 5 == 4 { vec![PixelRect::whole(W, H)] } else { mutated });
        }
        assert!(direct > 2 && damaged > 20 && terminal.patches > 0, "{mode:?}: {direct} direct, {damaged} damaged, {} patches", terminal.patches);
        // After the first direct frame a patch follows without an intervening whole frame.
        assert!(terminal.fulls < direct + 1, "{mode:?}: {} whole frames for {direct} direct ones", terminal.fulls);
    }
}

#[test]
fn test_default_context_never_patches() {
    let sink = TestSink::default();
    let config = ContextConfig {
        output: Output::Writer(Box::new(sink.clone())),
        partial_emit: None,
        ..ContextConfig::default()
    };
    let Ok(mut context) = Context::new(config) else { return };
    let mut scene = Scene::new(&mut context);
    let mut terminal = Terminal::default();
    let mut rng = Rng(7);
    assert_eq!(present(&mut context, &scene, None, TransportMode::Direct), Recomposed::Full);
    for _ in 0..10 {
        let damage = scene.mutate(&mut context, &mut rng, false);
        // The damage is ignored: the mode is off, so every frame is composed and sent whole.
        assert_eq!(present(&mut context, &scene, Some(&damage), TransportMode::Direct), Recomposed::Full);
    }
    terminal.feed(&sink.take_writes().concat());
    assert_eq!(terminal.patches, 0);
    assert!(terminal.log.iter().all(|control| !control.starts_with("a=f")), "{:?}", terminal.log);
    assert_eq!(context.partial_emit_status(), PartialStatus::Off);
}

#[test]
fn test_probe_gates_patches_and_a_terminal_error_rejects_for_good() {
    let Some((mut context, sink)) = context(TransportMode::Direct, true) else { return };
    let mut scene = Scene::new(&mut context);
    let mut terminal = Terminal::default();
    let mut rng = Rng(11);
    let mode = TransportMode::Direct;
    assert_eq!(context.partial_emit_status(), PartialStatus::Unprobed);
    present(&mut context, &scene, None, mode);
    assert_eq!(context.partial_emit_status(), PartialStatus::Probing);
    let writes = sink.take_writes();
    let stream: Vec<u8> = writes.concat();
    assert!(String::from_utf8_lossy(&stream).contains(&format!("i={}", probe_image_id())), "the probe went out with the first frame");
    // Without an answer every frame is a full frame, whatever the damage says.
    for _ in 0..3 {
        let damage = scene.mutate(&mut context, &mut rng, false);
        present(&mut context, &scene, Some(&damage), mode);
    }
    terminal.feed(&sink.take_writes().concat());
    assert_eq!((terminal.patches, terminal.fulls), (0, 3));
    // The terminal answers: the next frames are patches.
    context.observe_terminal_input(format!("\x1b_Gi={},r=1;OK\x1b\\", probe_image_id()).as_bytes());
    assert_eq!(context.partial_emit_status(), PartialStatus::Armed);
    for _ in 0..3 {
        let damage = scene.mutate(&mut context, &mut rng, false);
        present(&mut context, &scene, Some(&damage), mode);
    }
    terminal.feed(&sink.take_writes().concat());
    assert_eq!(terminal.patches, 3);
    assert_same(&terminal, &readback(&mut context, scene.target), 0);
    // An error reply for the patched image rejects the mode permanently; the next frame is a
    // whole transmit that repairs the terminal.
    context.observe_terminal_input(format!("\x1b_Gi={IMAGE_ID},r=1;EINVAL: bad frame\x1b\\").as_bytes());
    assert_eq!(context.partial_emit_status(), PartialStatus::Rejected);
    // The rejection repairs the terminal at once with a whole frame, with no new frame needed.
    terminal.feed(&sink.take_writes().concat());
    assert_eq!(terminal.fulls, 4);
    assert_same(&terminal, &readback(&mut context, scene.target), 0);
    for _ in 0..3 {
        let damage = scene.mutate(&mut context, &mut rng, false);
        assert_eq!(present(&mut context, &scene, Some(&damage), mode), Recomposed::Full, "a rejected mode recomposes whole frames");
    }
    terminal.feed(&sink.take_writes().concat());
    assert_eq!(terminal.patches, 3, "no patch after the rejection");
    assert_eq!(terminal.fulls, 7);
    assert_same(&terminal, &readback(&mut context, scene.target), 0);
}

#[test]
fn test_unchanged_frames_emit_nothing_and_a_failed_write_forces_a_full_frame() {
    let Some((mut context, sink)) = context(TransportMode::Direct, false) else { return };
    let mut scene = Scene::new(&mut context);
    let mut terminal = Terminal::default();
    let mut rng = Rng(5);
    let mode = TransportMode::Direct;
    present(&mut context, &scene, None, mode);
    assert_eq!(present(&mut context, &scene, Some(&[]), mode), Recomposed::Unchanged);
    terminal.feed(&sink.take_writes().concat());
    assert_eq!(terminal.fulls, 1, "an empty damage list sends nothing");
    // A patch whose write fails leaves the terminal in an unknown state: the next frame is whole.
    let damage = scene.mutate(&mut context, &mut rng, false);
    sink.set_fail(true);
    context.recompose(scene.target, &scene.layers(), Some(&damage)).unwrap();
    assert!(context.emit_frame(scene.target, IMAGE_ID).is_err());
    sink.set_fail(false);
    sink.take_writes();
    context.emit_frame(scene.target, IMAGE_ID).unwrap();
    terminal.feed(&sink.take_writes().concat());
    assert_eq!(terminal.fulls, 2);
    assert_same(&terminal, &readback(&mut context, scene.target), 0);
}

#[test]
fn test_resize_and_a_new_target_start_over_with_a_full_frame() {
    let Some((mut context, sink)) = context(TransportMode::Direct, false) else { return };
    let mut scene = Scene::new(&mut context);
    let mut terminal = Terminal::default();
    present(&mut context, &scene, None, TransportMode::Direct);
    // A different target for the same image id: no patch base, so a full transmit (the scene
    // changed, or the identical-frame dedup would rightly send nothing).
    scene.boxes.push((PixelRect::new(30, 30, 50, 50), [1.0, 0.0, 0.0, 1.0]));
    scene.repaint_overlay(&mut context);
    let other = context.create_target(W, H).unwrap();
    context.recompose(other, &scene.layers(), None).unwrap();
    context.emit_frame(other, IMAGE_ID).unwrap();
    let damaged = context.recompose(other, &scene.layers(), Some(&[PixelRect::new(0, 0, 8, 8)])).unwrap();
    assert_eq!(damaged, Recomposed::Damaged);
    context.emit_frame(other, IMAGE_ID).unwrap();
    terminal.feed(&sink.take_writes().concat());
    assert_eq!((terminal.fulls, terminal.patches), (2, 1));
    assert_same(&terminal, &readback(&mut context, other), 0);
}

#[test]
fn test_readback_reports_its_own_stats() {
    let Some((mut context, _sink)) = context(TransportMode::Direct, false) else { return };
    let scene = Scene::new(&mut context);
    context.recompose(scene.target, &scene.layers(), None).unwrap();
    let mut pixels = vec![0u8; (W * H * 4) as usize];
    let stats = context.readback_rgba(scene.target, &mut pixels).unwrap();
    assert_eq!(stats.draw_calls, 1);
    assert_eq!(stats.primitives, W * H);
    assert!(stats.gpu_time_us > 0 && stats.cpu_time_us >= stats.gpu_time_us, "{stats:?}");
}

/// `ContextConfig::default()` is a pure value: it never reads the environment and never
/// turns the mode on, so a library embedder with a `Writer`/`Discard` sink or a headless test
/// gets no probe bytes it did not ask for. The environment is read only by the explicit
/// `from_env`, where the mode is on by default (behind the probe), `force` skips the probe and
/// `0|false|off` opts out.
#[test]
fn test_default_config_ignores_the_environment_and_from_env_reads_it() {
    let _lock = serial();
    let read = |value: Option<&str>| {
        match value {
            Some(value) => std::env::set_var("VEXART_PARTIAL_EMIT", value),
            None => std::env::remove_var("VEXART_PARTIAL_EMIT"),
        }
        (ContextConfig::default().partial_emit, ContextConfig::from_env().partial_emit)
    };
    let (default, forced) = read(Some("force"));
    assert!(default.is_none());
    assert_eq!(forced.map(|config| config.probe), Some(false));
    let (default, unset) = read(None);
    assert!(default.is_none());
    assert_eq!(unset, Some(PartialEmit::default()), "on by default, behind the probe");
    let (_, opted_out) = read(Some("off"));
    assert!(opted_out.is_none());
    std::env::remove_var("VEXART_PARTIAL_EMIT");
}
