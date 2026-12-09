//! The canvas rasterizer against the TypeScript one: the same command list must give the same
//! bytes (the expected hash and sample come from `rasterizeCanvasCommands` in
//! `packages/engine/src/ffi/canvas-rasterizer.ts`).
use vexart_rs::canvas::*;
use vexart_rs::particles::{ParticleConfig, ParticleSystem, Range};
use vexart_rs::style::rgba;

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3))
}

fn scene() -> CanvasContext {
    let mut ctx = CanvasContext::new();
    ctx.rect(2.0, 2.0, 40.0, 24.0, ShapeStyle::fill(rgba(0x2563ebff)).with_stroke(rgba(0xffffffff), 2.0).radius(6.0));
    ctx.line(0.0, 0.0, 63.0, 47.0, StrokeStyle::new(rgba(0xf59e0bff)).width(3.0));
    ctx.bezier(4.0, 40.0, 30.0, 2.0, 60.0, 40.0, StrokeStyle::new(rgba(0x22c55eff)).width(2.0));
    ctx.circle(32.0, 24.0, 10.0, ShapeStyle::fill(rgba(0xdc2626c0)).with_stroke(rgba(0xffffffff), 1.5));
    ctx.ellipse(20.0, 30.0, 12.0, 6.0, ShapeStyle { stroke: Some(rgba(0x38bdf8ff)), ..ShapeStyle::default() });
    ctx.polygon(44.0, 14.0, 9.0, 5, ShapeStyle::fill(rgba(0xa78bfaff)).with_stroke(rgba(0xffffffff), 1.0).rotation(18.0));
    ctx.text(3.0, 36.0, "Hi vexart", rgba(0xffffffff));
    ctx.glow(50.0, 40.0, 12.0, 8.0, rgba(0xf43f5eff), 70.0);
    ctx.draw_image(4.0, 4.0, 16.0, 16.0, vec![255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 128, 255, 255, 0, 255], 2, 2, 0.8);
    ctx.radial_gradient(50.0, 20.0, 15.0, rgba(0xffffffff), rgba(0x00000000));
    ctx.linear_gradient(0.0, 30.0, 64.0, 18.0, rgba(0x0ea5e9ff), rgba(0x1d4ed8ff), 30.0);
    ctx.nebula(
        0.0,
        0.0,
        64.0,
        48.0,
        &[NebulaStop { color: rgba(0x7c3aedff), position: 0.5 }, NebulaStop { color: rgba(0x2563ebff), position: 0.8 }],
        NebulaOptions { seed: 3, ..NebulaOptions::default() },
    );
    ctx.starfield(0.0, 0.0, 64.0, 48.0, StarfieldOptions { seed: 7, count: 30, ..StarfieldOptions::default() });
    ctx
}

#[test]
fn test_every_command_rasterizes_to_the_bytes_the_typescript_rasterizer_produces() {
    let pm = scene().rasterize(64, 48).expect("small canvas");
    assert_eq!(pm.rgba.len(), 12288);
    let at = 4 * (10 * 64 + 10);
    assert_eq!(&pm.rgba[at..at + 8], &[207, 22, 54, 255, 247, 34, 11, 255], "a sample inside the circle");
    assert_eq!(format!("{:x}", fnv1a(&pm.rgba)), "b46f9803daddea95", "the whole 64x48 canvas");
}

#[test]
fn test_canvases_above_the_limit_are_not_rasterized_and_empty_ones_are_one_pixel() {
    assert!(CanvasContext::new().rasterize(4097, 10).is_none());
    let one = CanvasContext::new().rasterize(0, 0).expect("clamped to one pixel");
    assert_eq!((one.w, one.h), (1, 1));
}

#[test]
fn test_shape_glows_become_a_glow_command_around_the_shape() {
    let mut ctx = CanvasContext::new();
    ctx.circle(10.0, 10.0, 4.0, ShapeStyle::fill(rgba(0xffffffff)).with_glow(ShapeGlow::new(rgba(0xff0000ff), 6.0)));
    ctx.rect(0.0, 0.0, 10.0, 6.0, ShapeStyle::fill(rgba(0xffffffff)).with_glow(ShapeGlow::new(rgba(0xff0000ff), 2.0)));
    assert_eq!(ctx.commands().len(), 4, "shape, glow, shape, glow");
    assert!(matches!(ctx.commands()[1], DrawCmd::Glow { rx, .. } if rx == 10.0), "radius plus the glow reach");
    assert!(matches!(ctx.commands()[3], DrawCmd::Glow { cx, rx, .. } if cx == 5.0 && rx == 7.0), "centred on the rectangle");
}

#[test]
fn test_particles_are_deterministic_wrap_and_respawn() {
    let cfg = ParticleConfig {
        count: 40,
        speed: Range::new(20.0, 60.0),
        lifetime: Range::new(0.5, 1.0),
        twinkle: true,
        glow: true,
        ..ParticleConfig::new([0.0, 0.0, 100.0, 50.0])
    };
    let (mut a, mut b) = (ParticleSystem::new(cfg.clone()), ParticleSystem::new(cfg));
    for _ in 0..120 {
        a.tick(1.0 / 60.0);
        b.tick(1.0 / 60.0);
    }
    let (mut ca, mut cb) = (CanvasContext::new(), CanvasContext::new());
    a.draw(&mut ca);
    b.draw(&mut cb);
    assert_eq!(ca.commands(), cb.commands(), "same seed, same run");
    assert!(!ca.commands().is_empty());
    for cmd in ca.commands() {
        if let DrawCmd::Circle { cx, cy, .. } = cmd {
            assert!((0.0..=100.0).contains(cx) && (0.0..=50.0).contains(cy), "wrapped into the bounds: {cx} {cy}");
        }
    }
    a.reset();
    let mut after = CanvasContext::new();
    a.draw(&mut after);
    assert_ne!(after.commands(), ca.commands(), "reset respawns everything");
}
