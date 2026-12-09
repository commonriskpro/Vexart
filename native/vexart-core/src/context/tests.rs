//! `Context` ownership tests: a context is created, used and dropped through the safe API
//! only, several times in one process, without leaking GPU state or SHM segments.

#[allow(unused_imports)]
use crate::paint::{Color, LoadMode};
use super::*;
use crate::wire::{GRAPH_MAGIC, GRAPH_VERSION};
use crate::error::Error;
use crate::kitty::writer::test_sink::TestSink;
use crate::paint::instances::BridgeShapeRectInstance;
use crate::types::NativePresentationStats;
use nix::fcntl::OFlag;
use nix::sys::mman::shm_open;
use nix::sys::stat::Mode;
use std::ffi::CString;
use std::sync::{Mutex, MutexGuard};

// Tests that probe named segments in the system SHM namespace run one at a time.
static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A GPU context, or `None` on machines without an adapter (the same skip the paint tests use).
fn gpu_context() -> Option<Context> {
    match Context::new(ContextConfig::default()) {
        Ok(context) => Some(context),
        Err(Error::GpuInit(_)) => None,
        Err(error) => panic!("unexpected context error: {error}"),
    }
}

/// A packed graph with one command: a rect covering the whole target.
fn solid_graph(red: f32, green: f32, blue: f32) -> Vec<u8> {
    let instance = BridgeShapeRectInstance {
        x: -1.0,
        y: 1.0,
        w: 2.0,
        h: -2.0,
        fill_r: red,
        fill_g: green,
        fill_b: blue,
        fill_a: 1.0,
        has_fill: 1.0,
        ..Default::default()
    };
    let payload = bytemuck::bytes_of(&instance);
    let total = 8 + payload.len();
    let mut buf = vec![0u8; 16 + total];
    buf[0..4].copy_from_slice(&GRAPH_MAGIC.to_le_bytes());
    buf[4..8].copy_from_slice(&GRAPH_VERSION.to_le_bytes());
    buf[8..12].copy_from_slice(&1u32.to_le_bytes());
    buf[12..16].copy_from_slice(&(total as u32).to_le_bytes());
    buf[16..18].copy_from_slice(&1u16.to_le_bytes()); // shape_rect
    buf[20..24].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    buf[24..24 + payload.len()].copy_from_slice(payload);
    buf
}

/// Paint a target one solid colour and read the pixels back, all through the safe API.
fn paint_and_read(context: &mut Context, red: f32, green: f32, blue: f32) -> Vec<u8> {
    let target = context.create_target(8, 8).expect("create target");
    let dispatch = context.dispatch(target, &solid_graph(red, green, blue)).expect("dispatch");
    assert!(!dispatch.truncated);
    let mut pixels = vec![0u8; 8 * 8 * 4];
    context.readback_rgba(target, &mut pixels).expect("readback");
    context.destroy_target(target).expect("destroy target");
    pixels
}

#[test]
fn test_create_target_dispatch_readback_roundtrip() {
    let Some(mut context) = gpu_context() else { return };
    let pixels = paint_and_read(&mut context, 1.0, 0.0, 0.0);
    assert!(pixels.chunks_exact(4).all(|px| px == [255, 0, 0, 255]));
}

#[test]
fn test_sequential_contexts_in_one_process_are_independent() {
    for round in 0..2 {
        let Some(mut context) = gpu_context() else { return };
        let (red, blue) = if round == 0 { (1.0, 0.0) } else { (0.0, 1.0) };
        let pixels = paint_and_read(&mut context, red, 0.0, blue);
        let expected = [(red * 255.0) as u8, 0, (blue * 255.0) as u8, 255];
        assert!(pixels.chunks_exact(4).all(|px| px == expected), "round {round}");
        // Dropping tears the GPU down; the next round builds a fresh device.
        drop(context);
    }
}

#[test]
fn test_two_live_contexts_do_not_share_state() {
    let Some(mut first) = gpu_context() else { return };
    let Some(mut second) = gpu_context() else { return };
    first.set_transport_mode(crate::TransportMode::Shm);
    assert_eq!(first.transport_mode(), crate::TransportMode::Shm);
    assert_eq!(second.transport_mode(), crate::TransportMode::Direct);

    // A handle from one context is not a handle in the other.
    let target = first.create_target(4, 4).unwrap();
    let mut pixels = vec![0u8; 4 * 4 * 4];
    assert_eq!(second.readback_rgba(target, &mut pixels).unwrap_err(), Error::InvalidHandle);
    assert!(first.readback_rgba(target, &mut pixels).is_ok());
}

#[test]
fn test_reset_returns_the_context_to_a_usable_empty_state() {
    let Some(mut context) = gpu_context() else { return };
    let image = context.upload_image(&[255u8; 16], 2, 2).expect("upload");
    let target = context.create_target(4, 4).unwrap();
    context.set_budget_mb(512);
    assert!(context.has_gpu());

    context.reset();

    assert!(!context.has_gpu());
    let stats = context.resource_stats().expect("stats re-initialise the GPU");
    assert_eq!((stats.image_count, stats.target_count), (0, 0));
    assert_eq!(stats.budget_bytes, DEFAULT_BUDGET_BYTES);
    // Handles from before the reset are dead, and a new image never aliases the old id.
    assert_eq!(context.destroy_target(target).unwrap_err(), Error::InvalidHandle);
    let again = context.upload_image(&[255u8; 16], 2, 2).expect("upload after reset");
    assert_ne!(again, image);
}

#[test]
fn test_error_mapping_matches_the_c_codes() {
    let context = Context::without_gpu();
    assert!(!context.has_gpu(), "construction must not touch the GPU");

    // Argument validation happens before any GPU is needed.
    assert_eq!(context.transport_mode(), crate::TransportMode::Direct);

    let Some(mut context) = gpu_context() else { return };
    assert!(matches!(context.set_scissor(TargetId::DEFAULT, 0, 0, 4, 4).unwrap_err(), Error::InvalidArg(_)));
    assert_eq!(context.set_scissor(TargetId(999_999), 0, 0, 4, 4).unwrap_err(), Error::InvalidHandle);
    let target = context.create_target(4, 4).unwrap();
    assert!(matches!(context.dispatch(target, &[0xde; 32]).unwrap_err(), Error::InvalidArg(_)));
}

/// The segment name the terminal was told about in an `t=s` escape.
fn announced_segment(writes: &[Vec<u8>]) -> CString {
    use base64::engine::general_purpose::STANDARD as B64;
    use base64::Engine as _;
    let stream = String::from_utf8(writes.concat()).expect("escape stream is ASCII");
    let apc = stream
        .split("\x1b_G")
        .find(|apc| apc.contains("t=s"))
        .expect("a shared-memory transmit was written");
    let payload = apc.split_once(';').expect("payload follows the controls").1;
    let payload = payload.split("\x1b\\").next().unwrap();
    CString::new(B64.decode(payload).expect("base64 segment name")).unwrap()
}

fn segment_exists(name: &CString) -> bool {
    shm_open(name.as_c_str(), OFlag::O_RDONLY, Mode::empty()).is_ok()
}

fn present_in_ring(context: &mut Context, sink: &TestSink) -> CString {
    let target = context.create_target(8, 8).unwrap();
    let stats = context.emit_frame_shm_ring(target, 71_001).expect("ring emit");
    assert_eq!(stats.transport, NativePresentationStats::TRANSPORT_SHM);
    assert!(!context.shm_ring_is_drained());
    announced_segment(&sink.take_writes())
}

#[test]
fn test_reset_unlinks_shm_segments_exactly_once() {
    let _guard = serial();
    let Some(mut context) = gpu_context() else { return };
    let sink = TestSink::default();
    context.set_writer(Box::new(sink.clone()));
    let name = present_in_ring(&mut context, &sink);
    assert!(segment_exists(&name));

    context.reset();

    assert!(!segment_exists(&name), "reset must unlink the ring segment");
    assert!(context.shm_ring_is_drained());
    // A second reset and the final drop find nothing left to release.
    context.reset();
    drop(context);
    assert!(!segment_exists(&name));
}

#[test]
fn test_drop_unlinks_shm_segments() {
    let _guard = serial();
    let Some(mut context) = gpu_context() else { return };
    let sink = TestSink::default();
    context.set_writer(Box::new(sink.clone()));
    let name = present_in_ring(&mut context, &sink);
    assert!(segment_exists(&name));

    drop(context);

    assert!(!segment_exists(&name), "dropping the context must unlink the ring segment");
}

#[test]
fn test_contexts_own_separate_shm_rings() {
    let _guard = serial();
    let Some(mut first) = gpu_context() else { return };
    let Some(mut second) = gpu_context() else { return };
    let first_sink = TestSink::default();
    let second_sink = TestSink::default();
    first.set_writer(Box::new(first_sink.clone()));
    second.set_writer(Box::new(second_sink.clone()));
    let first_name = present_in_ring(&mut first, &first_sink);
    let second_name = present_in_ring(&mut second, &second_sink);
    assert_ne!(first_name, second_name);

    drop(first);

    assert!(!segment_exists(&first_name));
    assert!(segment_exists(&second_name), "dropping one context must not touch the other's segments");
    assert!(!second.shm_ring_is_drained());
    drop(second);
    assert!(!segment_exists(&second_name));
}

// ─── State the public API cannot observe ──────────────────────────────────────────
// Each test drives the safe API and then inspects the paint context's tables directly.

#[test]
fn test_reset_restores_default_budget_and_clears_counters() {
    let Some(mut context) = gpu_context() else { return };
    context.set_budget_mb(32);
    context.register_image(&[255u8; 16], 2, 2).expect("register");
    context.resource_stats().expect("stats raise the high-water mark");
    assert_eq!(context.budget_bytes(), MIN_BUDGET_BYTES);
    assert!(context.high_water_mark() > 0);

    context.reset();

    assert!(context.paint_ref().is_none(), "reset must drop the GPU");
    assert_eq!(context.budget_bytes(), DEFAULT_BUDGET_BYTES);
    assert_eq!(context.high_water_mark(), 0);
}

#[test]
fn test_target_scissor_lifecycle() {
    let Some(mut context) = gpu_context() else { return };
    let target = context.create_target(100, 100).unwrap();
    let scissor = |context: &Context| context.paint_ref().unwrap().targets.get(target.raw()).unwrap().scissor;
    let layer_scissor = |context: &Context| {
        let record = context.paint_ref().unwrap().targets.get(target.raw()).unwrap();
        record.active_layer.as_ref().unwrap().scissor
    };

    assert_eq!(scissor(&context), None);

    context.set_scissor(target, 10, 20, 30, 40).unwrap();
    assert_eq!(scissor(&context), Some([10, 20, 30, 40]));

    // Beginning a layer: the active layer inherits the scissor.
    context.begin_layer(target, LoadMode::Clear(Color::TRANSPARENT)).unwrap();
    assert_eq!(layer_scissor(&context), Some([10, 20, 30, 40]));

    // Updating while a layer is active updates both.
    context.set_scissor(target, 5, 5, 50, 50).unwrap();
    assert_eq!(scissor(&context), Some([5, 5, 50, 50]));
    assert_eq!(layer_scissor(&context), Some([5, 5, 50, 50]));

    context.reset_scissor(target).unwrap();
    assert_eq!(scissor(&context), None);
    assert_eq!(layer_scissor(&context), None);

    context.end_layer(target).unwrap();
    context.destroy_target(target).unwrap();
}

/// Destroyed targets return their texture to the pool keyed by size; once the viewport
/// changes those sizes are dead, and `clear_texture_pool` must release them all.
#[test]
fn test_clear_texture_pool_releases_textures_of_superseded_viewport() {
    let Some(mut context) = gpu_context() else { return };
    let targets: Vec<_> = (0..3).map(|i| context.create_target(800 + i, 600).unwrap()).collect();
    for target in targets {
        context.destroy_target(target).unwrap();
    }
    {
        let pool = &context.paint_ref().unwrap().texture_pool;
        assert!(pool.available_count() >= 3);
        assert!(pool.total_bytes >= 3 * 800 * 600 * 4);
    }
    context.clear_texture_pool().unwrap();
    let pool = &context.paint_ref().unwrap().texture_pool;
    assert_eq!(pool.available_count(), 0);
    assert_eq!(pool.total_bytes, 0);
}

#[test]
fn test_copy_region_to_image_clamps_vram_reservation() {
    let Some(mut context) = gpu_context() else { return };
    let target = context.create_target(100, 100).unwrap();

    // x=50, y=50, w=2000, h=2000 clamps to 50x50 = 10,000 bytes, not 16 MB.
    let image = context.copy_region_to_image(target, 50, 50, 2000, 2000).unwrap();
    assert_ne!(image.raw(), 0);

    let record = &context.paint_ref().unwrap().images[&image.raw()];
    assert_eq!((record.width, record.height), (50, 50));
    assert_eq!(record.size_bytes(), 10_000);
}

#[test]
fn test_image_asset_reference_counting() {
    let Some(mut context) = gpu_context() else { return };
    let image = context.register_image(&[255u8; 16], 2, 2).unwrap();
    let references = |context: &Context| context.paint_ref().unwrap().images.get(&image.raw()).map(|record| record.references);

    context.touch_image(image).unwrap();
    assert!(matches!(context.touch_image(ImageId(999_999)).unwrap_err(), Error::InvalidArg(_)));

    context.retain_image(image).unwrap();
    assert_eq!(references(&context), Some(2));
    context.release_image(image).unwrap();
    assert_eq!(references(&context), Some(1), "one release leaves the image alive");
    context.release_image(image).unwrap();
    assert_eq!(references(&context), None, "the last release frees the image");

    assert!(matches!(context.release_image(image).unwrap_err(), Error::InvalidArg(_)));
    assert!(matches!(context.retain_image(image).unwrap_err(), Error::InvalidArg(_)));
}

#[test]
fn test_presentation_frame_counter_advances() {
    let Some(mut context) = gpu_context() else { return };
    context.create_target(10, 10).unwrap();
    let initial = context.paint_ref().unwrap().frame;

    context.advance_frame_for_test();

    assert_eq!(context.paint_ref().unwrap().frame, initial + 1);
}

#[test]
fn test_submit_of_a_decoded_buffer_matches_dispatch() {
    let Some(mut context) = gpu_context() else { return };
    let graph = solid_graph(0.25, 0.5, 0.75);
    let mut commands = CommandBuffer::new();

    let by_bytes = context.create_target(8, 8).unwrap();
    let dispatched = context.dispatch(by_bytes, &graph).unwrap();

    // The same buffer is decoded and submitted twice, as a frame loop would reuse it.
    let by_buffer = context.create_target(8, 8).unwrap();
    for _ in 0..2 {
        assert!(!commands.decode(&graph).unwrap().truncated);
        let stats = context.submit(by_buffer, &commands).unwrap();
        assert_eq!((stats.draw_calls, stats.primitives), (dispatched.stats.draw_calls, dispatched.stats.primitives));
    }

    let (mut expected, mut actual) = (vec![0u8; 8 * 8 * 4], vec![0u8; 8 * 8 * 4]);
    context.readback_rgba(by_bytes, &mut expected).unwrap();
    context.readback_rgba(by_buffer, &mut actual).unwrap();
    assert_eq!(expected, actual);

    // An empty buffer draws nothing and is not an error.
    commands.clear();
    assert_eq!(context.submit(by_buffer, &commands).unwrap().draw_calls, 0);
}

#[test]
fn test_typed_command_buffers_render_pixel_identical_to_the_wire_bytes() {
    use crate::paint::ts_oracle::{mixes, Both};
    let Some(mut context) = gpu_context() else { return };
    let render = |context: &mut Context, submit: &dyn Fn(&mut Context, TargetId)| {
        let target = context.create_target(64, 64).unwrap();
        context.begin_layer(target, LoadMode::Clear(Color::from_rgba_u32(0x10203040))).unwrap();
        submit(context, target);
        context.end_layer(target).unwrap();
        let mut pixels = vec![0u8; 64 * 64 * 4];
        context.readback_rgba(target, &mut pixels).unwrap();
        context.destroy_target(target).unwrap();
        pixels
    };
    for (name, build) in mixes() {
        let mut both = Both::new(64, 64);
        build(&mut both);
        let bytes = both.oracle.finish();
        let by_bytes = render(&mut context, &|context, target| {
            context.dispatch(target, &bytes).unwrap();
        });
        let by_typed = render(&mut context, &|context, target| {
            context.submit(target, &both.typed).unwrap();
        });
        assert!(by_bytes.iter().any(|&b| b != 0), "mix {name} drew nothing");
        assert!(by_bytes == by_typed, "mix {name}: typed path differs from the wire bytes path");
    }
}

/// `trim` frees the readback buffers and caches; the next readback and frame rebuild them and
/// show exactly what they showed before.
#[test]
fn trim_releases_buffers_and_the_next_frame_is_identical() {
    let _guard = serial();
    let Some(mut context) = gpu_context() else { return };
    let target = context.create_target(256, 128).unwrap();
    context.dispatch(target, &solid_graph(0.2, 0.4, 0.6)).unwrap();
    let mut before = vec![0u8; 256 * 128 * 4];
    context.readback_rgba(target, &mut before).unwrap();

    let released = context.trim();
    assert!(released >= 256 * 128 * 4, "the target's readback buffer is released, got {released}");
    assert_eq!(context.trim(), 0, "a second trim finds nothing to free");

    let mut after = vec![0u8; 256 * 128 * 4];
    context.readback_rgba(target, &mut after).unwrap();
    assert_eq!(before, after);
    context.dispatch(target, &solid_graph(0.9, 0.1, 0.1)).unwrap();
    let mut changed = vec![0u8; 256 * 128 * 4];
    context.readback_rgba(target, &mut changed).unwrap();
    assert_ne!(before, changed);
}

/// A context with no GPU yet has nothing to free and trimming it must not create one.
#[test]
fn trim_without_gpu_does_not_create_one() {
    let mut context = Context::without_gpu();
    assert_eq!(context.trim(), 0);
    assert!(!context.has_gpu());
}

#[test]
fn gpu_info_reports_the_adapter_only_once_the_gpu_exists() {
    let mut lazy = Context::without_gpu();
    assert_eq!(lazy.gpu_info(), None, "a lazy context has no adapter yet");
    let Some(_) = gpu_context() else { return };
    if lazy.ensure_gpu().is_err() {
        return;
    }
    let info = lazy.gpu_info().expect("adapter after ensure_gpu");
    assert!(!info.name.is_empty() && !info.backend.is_empty() && !info.device_type.is_empty(), "{info:?}");
}
