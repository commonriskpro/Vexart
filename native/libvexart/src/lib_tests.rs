// FFI-level tests: every call goes through the `extern "C"` exports, and state is observed
// only through the C ABI or the shim's own global context. Tests of engine internals live
// in `vexart-core`.

use super::*;
use std::sync::atomic::Ordering;
use vexart_core::{
    Color, CommandBuffer, NativePresentationStats, Radii, Rect, ShapeRect, Size, DEFAULT_BUDGET_BYTES,
};

use crate::ffi::context::CONTEXT_REF_COUNT;
use crate::ffi::panic::{ERR_INVALID_ARG, ERR_INVALID_HANDLE, OK};
use crate::ffi::with_context;

pub(crate) static TEST_LOCK: Mutex<()> = Mutex::new(());

fn has_gpu() -> bool {
    with_context(|ctx| ctx.has_gpu())
}

/// The wire bytes of a graph with one command: a rect covering the whole target.
fn solid_graph(red: f32, green: f32, blue: f32) -> Vec<u8> {
    let byte = |value: f32| (value * 255.0).round() as u8;
    let mut commands = CommandBuffer::new();
    commands
        .push_shape_rect(&ShapeRect {
            rect: Rect { x: -1.0, y: 1.0, w: 2.0, h: -2.0 },
            size: Size::default(),
            radii: Radii::Uniform(0.0),
            fill: Color::rgba(byte(red), byte(green), byte(blue), 255),
            stroke: Color::TRANSPARENT,
            stroke_width: 0.0,
            emulated_clip: false,
        })
        .unwrap();
    let mut graph = Vec::new();
    commands.encode_wire(&mut graph);
    graph
}

/// The whole C lifecycle: create → target → dispatch → readback → destroy.
#[test]
fn test_ffi_smoke_create_dispatch_readback_destroy() {
    let _lock = lock_or_recover(&TEST_LOCK);
    while CONTEXT_REF_COUNT.load(Ordering::SeqCst) > 0 {
        let _ = vexart_context_destroy(1);
    }

    assert_eq!(vexart_version(), 0x00020B00);

    let mut ctx = 0u64;
    let rc = unsafe { vexart_context_create(std::ptr::null(), 0, &mut ctx) };
    assert_eq!(rc, OK);
    assert_ne!(ctx, 0);

    let mut target = 0u64;
    assert_eq!(unsafe { vexart_composite_target_create(ctx, 8, 8, &mut target) }, OK);
    assert_ne!(target, 0);

    let graph = solid_graph(0.0, 1.0, 0.0);
    let mut stats = vexart_core::FrameStats::default();
    let rc = unsafe { vexart_paint_dispatch(ctx, target, graph.as_ptr(), graph.len() as u32, &mut stats) };
    assert_eq!(rc, OK);
    assert_eq!(stats.primitives, 1);

    let mut pixels = vec![0u8; 8 * 8 * 4];
    let mut read_stats = vexart_core::FrameStats::default();
    let rc = unsafe {
        vexart_composite_readback_rgba(ctx, target, pixels.as_mut_ptr(), pixels.len() as u32, &mut read_stats)
    };
    assert_eq!(rc, OK);
    assert!(pixels.chunks_exact(4).all(|px| px == [0, 255, 0, 255]));

    // A bad handle comes back as a code, with the message on the thread's last-error slot.
    assert_eq!(vexart_composite_target_destroy(ctx, 999_999), ERR_INVALID_HANDLE);
    assert!(vexart_get_last_error_length() > 0);

    assert_eq!(vexart_composite_target_destroy(ctx, target), OK);
    assert_eq!(vexart_context_destroy(ctx), OK);
    assert!(!has_gpu(), "the last destroy must release the GPU");
}

#[test]
fn test_transport_mode_words_map_to_modes_and_reject_the_rest() {
    let _lock = lock_or_recover(&TEST_LOCK);
    let _ = vexart_context_destroy(1);
    assert_eq!(vexart_kitty_set_transport(1, 0), OK);
    assert_eq!(vexart_kitty_set_transport(1, 2), OK);
    assert_eq!(vexart_kitty_set_transport(1, 1), ERR_INVALID_ARG);
    assert_eq!(vexart_kitty_set_transport(1, 3), ERR_INVALID_ARG);
    // A rejected word leaves the previous mode in place.
    let mode = with_context(|ctx| -> vexart_core::Result<_> { Ok(ctx.transport_mode()) }).unwrap();
    assert_eq!(mode, vexart_core::TransportMode::Shm);
    assert_eq!(vexart_kitty_set_transport(1, 0), OK);
    let _ = vexart_context_destroy(1);
}

#[test]
fn test_context_destroy_cleans_all_registries() {
    let _lock = lock_or_recover(&TEST_LOCK);
    let _ = vexart_context_destroy(1);

    // Register an image asset
    let rgba = [255u8; 16];
    let meta = [2u32, 2u32];
    let mut handle = 0u64;
    let rc = unsafe {
        vexart_image_asset_register(
            1,
            "test.png".as_ptr(),
            8,
            rgba.as_ptr(),
            16,
            meta.as_ptr() as *const u8,
            &mut handle,
        )
    };
    assert_eq!(rc, OK);
    assert_ne!(handle, 0);

    // Create a target and set scissor to verify teardown drains it
    let mut target = 0u64;
    let rc = unsafe { vexart_composite_target_create(1, 32, 32, &mut target) };
    assert_eq!(rc, OK);
    assert_ne!(target, 0);
    let rc = vexart_composite_target_set_scissor(1, target, 5, 5, 10, 10);
    assert_eq!(rc, OK);

    // Destroy context
    let rc = vexart_context_destroy(1);
    assert_eq!(rc, OK);

    // The GPU is released, and the budget and statistics are back at their defaults.
    assert!(!has_gpu());
    let stats = with_context(|ctx| ctx.resource_stats()).expect("stats");
    assert_eq!((stats.image_count, stats.target_count), (0, 0));
    assert_eq!(stats.budget_bytes, DEFAULT_BUDGET_BYTES);
    assert_eq!(stats.high_water_mark, 0);
    let _ = vexart_context_destroy(1);
}

#[test]
fn test_context_reference_counting_prevents_premature_teardown() {
    let _lock = lock_or_recover(&TEST_LOCK);
    while CONTEXT_REF_COUNT.load(Ordering::SeqCst) > 0 {
        let _ = vexart_context_destroy(1);
    }
    let _ = vexart_context_destroy(1);

    let mut ctx1 = 0u64;
    let mut ctx2 = 0u64;
    let dummy = [0u8; 1];

    let rc1 = unsafe { vexart_context_create(dummy.as_ptr(), 0, &mut ctx1) };
    assert_eq!(rc1, OK);
    assert_ne!(ctx1, 0);

    let rc2 = unsafe { vexart_context_create(dummy.as_ptr(), 0, &mut ctx2) };
    assert_eq!(rc2, OK);
    assert_ne!(ctx2, 0);

    // The GPU is initialised and the ref count is 2
    assert!(has_gpu());
    assert_eq!(CONTEXT_REF_COUNT.load(Ordering::SeqCst), 2);

    // Destroy first context
    let rc = vexart_context_destroy(ctx1);
    assert_eq!(rc, OK);

    // The shared state must remain alive while ctx2 is active
    assert!(has_gpu(), "the GPU must remain alive while ctx2 is active");
    assert_eq!(CONTEXT_REF_COUNT.load(Ordering::SeqCst), 1);

    // Destroy second context
    let rc = vexart_context_destroy(ctx2);
    assert_eq!(rc, OK);

    // The GPU is released and the ref count is 0
    assert!(!has_gpu(), "the GPU must be released when all contexts are destroyed");
    assert_eq!(CONTEXT_REF_COUNT.load(Ordering::SeqCst), 0);
}

#[test]
fn test_target_scissor_invalid_args() {
    let _lock = lock_or_recover(&TEST_LOCK);
    assert_eq!(
        vexart_composite_target_set_scissor(1, 0, 10, 10, 50, 50),
        ERR_INVALID_ARG
    );
    assert_eq!(
        vexart_composite_target_reset_scissor(1, 0),
        ERR_INVALID_ARG
    );
    assert_eq!(
        vexart_composite_target_set_scissor(1, 999999, 10, 10, 50, 50),
        ERR_INVALID_HANDLE
    );
    assert_eq!(
        vexart_composite_target_reset_scissor(1, 999999),
        ERR_INVALID_HANDLE
    );
}

#[test]
fn test_target_scissor_lifecycle() {
    let _lock = lock_or_recover(&TEST_LOCK);
    let mut target = 0u64;
    let rc = unsafe { vexart_composite_target_create(1, 100, 100, &mut target) };
    assert_eq!(rc, OK);
    assert_ne!(target, 0);

    // Set, begin a layer, update while active, reset, end: every step is accepted.
    assert_eq!(vexart_composite_target_set_scissor(1, target, 10, 20, 30, 40), OK);
    assert_eq!(vexart_composite_target_begin_layer(1, target, 0, 0), OK);
    assert_eq!(vexart_composite_target_set_scissor(1, target, 5, 5, 50, 50), OK);
    assert_eq!(vexart_composite_target_reset_scissor(1, target), OK);
    assert_eq!(vexart_composite_target_end_layer(1, target), OK);
    assert_eq!(vexart_composite_target_destroy(1, target), OK);
}

/// Destroyed targets return their texture to the pool; `vexart_composite_pool_clear`
/// must release them (the pool's tables are asserted in `vexart-core`).
#[test]
fn test_pool_clear_after_target_churn() {
    let _lock = lock_or_recover(&TEST_LOCK);
    let mut targets = [0u64; 3];
    for (i, target) in targets.iter_mut().enumerate() {
        let rc = unsafe { vexart_composite_target_create(1, 800 + i as u32, 600, target) };
        assert_eq!(rc, OK);
    }
    for target in targets {
        assert_eq!(vexart_composite_target_destroy(1, target), OK);
    }
    assert_eq!(vexart_composite_pool_clear(1), OK);
}

#[test]
fn test_allocation_exceeding_budget_warns_and_succeeds() {
    let _lock = lock_or_recover(&TEST_LOCK);
    // Set budget to 32MB (the minimum allowed)
    let rc = vexart_resource_set_budget(1, 32);
    assert_eq!(rc, OK);

    // Attempt to create a target exceeding 32MB (4000 × 3000 × 4 = 48,000,000 bytes ≈ 45.7MB)
    // With eviction disarmed, this succeeds without error.
    let mut target = 0u64;
    let rc = unsafe { vexart_composite_target_create(1, 4000, 3000, &mut target) };
    assert_eq!(rc, OK);
    assert_ne!(target, 0);

    // Symmetrically release target
    let rc = vexart_composite_target_destroy(1, target);
    assert_eq!(rc, OK);

    // Reset context to default state
    let rc = vexart_context_destroy(1);
    assert_eq!(rc, OK);
}

#[test]
fn test_copy_region_to_image_clamps_vram_reservation() {
    let _lock = lock_or_recover(&TEST_LOCK);
    let _ = vexart_context_destroy(1);

    let mut target = 0u64;
    let rc = unsafe { vexart_composite_target_create(1, 100, 100, &mut target) };
    assert_eq!(rc, OK);

    let mut out_image = 0u64;
    // Request x=50, y=50, w=2000, h=2000 -> clamped cw=50, ch=50 -> bytes = 10,000
    let rc = unsafe {
        vexart_composite_copy_region_to_image(1, target, 50, 50, 2000, 2000, &mut out_image)
    };
    assert_eq!(rc, OK);
    assert_ne!(out_image, 0);

    // The image is exactly 10,000 bytes (not the 16 MB requested).
    let stats = with_context(|ctx| ctx.resource_stats()).expect("stats");
    assert_eq!((stats.image_count, stats.image_bytes), (1, 10_000));

    let _ = vexart_context_destroy(1);
}

#[test]
fn test_image_asset_lifecycle_in_paint_context() {
    let _lock = lock_or_recover(&TEST_LOCK);
    let _ = vexart_context_destroy(1);

    let rgba = [255u8; 16];
    let meta = [2u32, 2u32];
    let mut handle = 0u64;
    let rc = unsafe {
        vexart_image_asset_register(
            1,
            "asset.png".as_ptr(),
            9,
            rgba.as_ptr(),
            16,
            meta.as_ptr() as *const u8,
            &mut handle,
        )
    };
    assert_eq!(rc, OK);
    assert_ne!(handle, 0);

    // Verify touch
    assert_eq!(vexart_image_asset_touch(1, handle), OK);
    assert_eq!(vexart_image_asset_touch(1, 999999), ERR_INVALID_ARG);

    // Retain, then two releases: the first leaves the image alive, the second frees it.
    assert_eq!(vexart_image_asset_retain(handle), OK);
    assert_eq!(vexart_image_asset_release(handle), OK);
    assert_eq!(with_context(|ctx| ctx.resource_stats()).expect("stats").image_count, 1);
    assert_eq!(vexart_image_asset_release(handle), OK);
    assert_eq!(with_context(|ctx| ctx.resource_stats()).expect("stats").image_count, 0);

    // Third release returns ERR_INVALID_ARG
    assert_eq!(vexart_image_asset_release(handle), ERR_INVALID_ARG);
    assert_eq!(vexart_image_asset_retain(handle), ERR_INVALID_ARG);

    let _ = vexart_context_destroy(1);
}

#[test]
fn test_resource_stats_reports_images_and_targets() {
    let _lock = lock_or_recover(&TEST_LOCK);
    let _ = vexart_context_destroy(1);

    let rgba = [255u8; 16];
    let meta = [2u32, 2u32];
    let mut img_handle = 0u64;
    let rc = unsafe {
        vexart_image_asset_register(
            1,
            "asset.png".as_ptr(),
            9,
            rgba.as_ptr(),
            16,
            meta.as_ptr() as *const u8,
            &mut img_handle,
        )
    };
    assert_eq!(rc, OK);

    let mut target = 0u64;
    let rc = unsafe { vexart_composite_target_create(1, 10, 10, &mut target) };
    assert_eq!(rc, OK);

    let mut buf = [0u8; 1024];
    let mut used = 0u32;
    let rc = unsafe {
        vexart_resource_get_stats(1, buf.as_mut_ptr(), buf.len() as u32, &mut used)
    };
    assert_eq!(rc, OK);
    let json_str = std::str::from_utf8(&buf[..used as usize]).unwrap();
    assert!(json_str.contains("\"ImageSprite\":{\"count\":1,\"bytes\":16}"));
    assert!(json_str.contains("\"LayerTarget\":{\"count\":1,\"bytes\":400}"));
    assert!(json_str.contains("\"currentUsage\":416"));

    let _ = vexart_composite_target_destroy(1, target);
    let _ = vexart_image_asset_release(img_handle);
    let _ = vexart_context_destroy(1);
}

#[test]
fn test_shm_ring_ffi_emit_and_drain_lifecycle() {
    let _lock = lock_or_recover(&TEST_LOCK);
    let _ = vexart_context_destroy(1);

    assert_eq!(vexart_kitty_shm_is_drained(), 1);

    let mut target = 0u64;
    let rc = unsafe { vexart_composite_target_create(1, 8, 8, &mut target) };
    assert_eq!(rc, OK);

    let mut stats = NativePresentationStats::default();
    let rc = unsafe { vexart_kitty_emit_frame_shm_ring(1, target, 77771, &mut stats) };
    assert_eq!(rc, OK);
    assert_eq!(stats.transport, NativePresentationStats::TRANSPORT_SHM);
    assert_eq!(stats.kitty_bytes_emitted, 8 * 8 * 4);
    assert_ne!(stats.total_us, 0);
    assert_eq!(vexart_kitty_shm_is_drained(), 0);

    // Placeholder ring emit
    let params: [u32; 5] = [77772, 1, 5, 5, 1];
    let mut placeholder_stats = NativePresentationStats::default();
    let rc = unsafe {
        vexart_kitty_emit_placeholder_shm_ring(
            1,
            target,
            params.as_ptr(),
            20,
            &mut placeholder_stats,
        )
    };
    assert_eq!(rc, OK);
    assert_eq!(placeholder_stats.transport, NativePresentationStats::TRANSPORT_SHM);
    assert_eq!(vexart_kitty_shm_is_drained(), 0);

    // Cleanup drains everything
    assert_eq!(vexart_kitty_shm_cleanup_all(), OK);
    assert_eq!(vexart_kitty_shm_is_drained(), 1);

    let _ = vexart_context_destroy(1);
}

#[test]
fn test_font_render_batch_invalid_args() {
    let _lock = lock_or_recover(&TEST_LOCK);
    let mut stats: u32 = 999;
    let rc = unsafe { vexart_font_render_batch(1, 0, std::ptr::null(), 0, &mut stats) };
    assert_eq!(rc, ERR_INVALID_ARG);
    assert_eq!(stats, 0);

    let bad_magic = [0u8; 16];
    let rc = unsafe { vexart_font_render_batch(1, 0, bad_magic.as_ptr(), 16, &mut stats) };
    assert_eq!(rc, ERR_INVALID_ARG);
}

#[test]
fn test_font_render_batch_empty_items() {
    let _lock = lock_or_recover(&TEST_LOCK);
    let mut header = [0u8; 16];
    header[0..4].copy_from_slice(&0x56585458u32.to_le_bytes());
    header[4..8].copy_from_slice(&1u32.to_le_bytes());
    header[8..12].copy_from_slice(&0u32.to_le_bytes());
    header[12..16].copy_from_slice(&16u32.to_le_bytes());

    let mut stats: u32 = 999;
    let rc = unsafe { vexart_font_render_batch(1, 0, header.as_ptr(), 16, &mut stats) };
    assert_eq!(rc, OK);
    assert_eq!(stats, 0);
}

#[test]
fn test_font_render_batch_multiple_items() {
    let _lock = lock_or_recover(&TEST_LOCK);
    let _ = vexart_context_destroy(1);

    let mut target = 0u64;
    let rc = unsafe { vexart_composite_target_create(1, 200, 100, &mut target) };
    assert_eq!(rc, OK);

    let mut buf = Vec::new();
    // Reserve header
    buf.extend_from_slice(&0x56585458u32.to_le_bytes()); // magic
    buf.extend_from_slice(&1u32.to_le_bytes()); // version
    buf.extend_from_slice(&2u32.to_le_bytes()); // item_count = 2
    buf.extend_from_slice(&0u32.to_le_bytes()); // total_bytes placeholder

    let mut encode_item = |x: f32, y: f32, font_size: f32, family: &str, text: &str| {
        buf.extend_from_slice(&x.to_le_bytes());
        buf.extend_from_slice(&y.to_le_bytes());
        buf.extend_from_slice(&font_size.to_le_bytes());
        buf.extend_from_slice(&20.0f32.to_le_bytes()); // line_height
        buf.extend_from_slice(&500.0f32.to_le_bytes()); // max_width
        buf.extend_from_slice(&0xFFFFFFFFu32.to_le_bytes()); // color_rgba
        buf.extend_from_slice(&400u16.to_le_bytes()); // weight
        buf.extend_from_slice(&0u16.to_le_bytes()); // flags
        buf.extend_from_slice(&(family.len() as u16).to_le_bytes());
        buf.extend_from_slice(&(text.len() as u16).to_le_bytes());
        buf.extend_from_slice(family.as_bytes());
        buf.extend_from_slice(text.as_bytes());
    };

    encode_item(10.0, 10.0, 16.0, "sans-serif", "Hello");
    encode_item(10.0, 35.0, 16.0, "sans-serif", "World");

    let total_bytes = buf.len() as u32;
    buf[12..16].copy_from_slice(&total_bytes.to_le_bytes());

    let mut stats: u32 = 0;
    let rc = unsafe {
        vexart_font_render_batch(1, target, buf.as_ptr(), total_bytes, &mut stats)
    };
    assert_eq!(rc, OK);
    assert_eq!(stats, 10); // "Hello" (5) + "World" (5) = 10 glyphs

    let _ = vexart_context_destroy(1);
}
