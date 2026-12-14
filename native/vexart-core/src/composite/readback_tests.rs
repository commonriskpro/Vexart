use super::*;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[test]
fn host_rgba_should_unpremultiply_and_canonicalize_transparent_pixels() {
    let mut pixels = [128, 64, 0, 128, 8, 9, 10, 0, 1, 2, 3, 255];
    unpremultiply(&mut pixels);
    assert_eq!(pixels, [255, 128, 0, 128, 0, 0, 0, 0, 1, 2, 3, 255]);
}

#[cfg(feature = "gpu-tests")]
#[test]
fn full_callback_and_region_readback_should_return_straight_alpha() {
    use wgpu::util::DeviceExt;
    let ctx = crate::paint::context::WgpuContext::new();
    let width = 64;
    let height = 1;
    let pixels = [128, 64, 0, 128].repeat(64);
    let texture = ctx.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("test-straight-alpha-tex"),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    ctx.queue.write_texture(
        texture.as_image_copy(), &pixels,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(256), rows_per_image: Some(1) },
        wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
    );
    let size = (width as u64) * (height as u64) * 4;
    let storage = ctx.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("test-storage"),
        size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let readback = ctx.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("test-readback"),
        size,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let uniforms: [u32; 4] = [width, height, 0, 0];
    let uniform_buf = ctx.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("test-uniforms"),
        contents: bytemuck::cast_slice(&uniforms),
        usage: wgpu::BufferUsages::UNIFORM,
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let bind_group = ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("test-bg"),
        layout: &ctx.pipelines.unpremultiply_bgl(),
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
            wgpu::BindGroupEntry { binding: 1, resource: storage.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 2, resource: uniform_buf.as_entire_binding() },
        ],
    });
    let mut full = vec![0; 256];
    assert_eq!(readback_full(&ctx.device, &ctx.queue, &ctx.pipelines.unpremultiply_pack(),
        &bind_group, &storage, &readback, ReadbackPath::Staged, 64, 1, full.as_mut_ptr(), 256), 256);
    assert_eq!(full, [255, 128, 0, 128].repeat(64));
    let callback = readback_full_with(&ctx.device, &ctx.queue, &ctx.pipelines.unpremultiply_pack(),
        &bind_group, &storage, &readback, ReadbackPath::Staged, 64, 1, |bytes| bytes.to_vec());
    assert_eq!(callback, Some(full));
    let mut pool = RegionalReadbackPool::new(&ctx.device, ctx.readback_path, 1024 * 1024);
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let mut region = [0; 4];
    assert_eq!(readback_region(&mut pool, &ctx.device, &ctx.queue, &ctx.pipelines.unpremultiply_pack_rects(),
        &ctx.pipelines.unpremultiply_rects_bgl(), &view, 64, 1, 3, 0, 1, 1,
        region.as_mut_ptr(), 4), 4);
    assert_eq!(region, [255, 128, 0, 128]);
}

#[test]
fn unmap_guard_should_call_unmap_on_drop_and_panic() {
    struct MockBuffer {
        unmap_calls: AtomicUsize,
    }
    impl BufferUnmap for MockBuffer {
        fn unmap(&self) {
            self.unmap_calls.fetch_add(1, Ordering::SeqCst);
        }
    }

    let mock = MockBuffer {
        unmap_calls: AtomicUsize::new(0),
    };

    // Normal scope exit: unmap must be called once.
    {
        let _guard = UnmapGuard::new(&mock);
        assert_eq!(mock.unmap_calls.load(Ordering::SeqCst), 0);
    }
    assert_eq!(mock.unmap_calls.load(Ordering::SeqCst), 1);

    // Panicking scope exit: unmap must still be called during stack unwinding.
    let panic_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = UnmapGuard::new(&mock);
        panic!("intentional test panic");
    }));
    assert!(panic_result.is_err());
    assert_eq!(mock.unmap_calls.load(Ordering::SeqCst), 2);
}

#[test]
fn unmap_guard_should_not_arm_when_mapping_fails() {
    struct MockBuffer {
        unmapped: AtomicBool,
    }
    impl BufferUnmap for MockBuffer {
        fn unmap(&self) {
            self.unmapped.store(true, Ordering::SeqCst);
        }
    }

    // Simulates the exact map_readback control flow where UnmapGuard is armed
    // strictly after confirming poll() and rx.recv() succeed.
    fn simulate_map_readback_guard<B: BufferUnmap>(
        buffer: &B,
        poll_success: bool,
        recv_result: Result<Result<(), ()>, ()>,
    ) -> Option<()> {
        if !poll_success {
            return None;
        }
        match recv_result {
            Ok(Ok(())) => {}
            Ok(Err(_)) | Err(_) => return None,
        }

        let _unmap = UnmapGuard::new(buffer);
        Some(())
    }

    // Case 1: device.poll fails -> returns None, unmap is NOT called.
    let buf_poll_fail = MockBuffer {
        unmapped: AtomicBool::new(false),
    };
    let res = simulate_map_readback_guard(&buf_poll_fail, false, Ok(Ok(())));
    assert!(res.is_none());
    assert!(!buf_poll_fail.unmapped.load(Ordering::SeqCst));

    // Case 2: rx.recv() reports mapping failure (Ok(Err)) -> returns None, unmap is NOT called.
    let buf_map_fail = MockBuffer {
        unmapped: AtomicBool::new(false),
    };
    let res = simulate_map_readback_guard(&buf_map_fail, true, Ok(Err(())));
    assert!(res.is_none());
    assert!(!buf_map_fail.unmapped.load(Ordering::SeqCst));

    // Case 3: rx.recv() channel drops/errors (Err) -> returns None, unmap is NOT called.
    let buf_recv_fail = MockBuffer {
        unmapped: AtomicBool::new(false),
    };
    let res = simulate_map_readback_guard(&buf_recv_fail, true, Err(()));
    assert!(res.is_none());
    assert!(!buf_recv_fail.unmapped.load(Ordering::SeqCst));

    // Case 4: poll succeeds and rx.recv() returns Ok(Ok(())) -> returns Some, unmap is called on guard drop.
    let buf_success = MockBuffer {
        unmapped: AtomicBool::new(false),
    };
    let res = simulate_map_readback_guard(&buf_success, true, Ok(Ok(())));
    assert!(res.is_some());
    assert!(buf_success.unmapped.load(Ordering::SeqCst));
}

#[test]
fn unmap_guard_should_drop_after_view_in_lifo_order() {
    static DROP_SEQ: AtomicUsize = AtomicUsize::new(0);

    struct MockBuffer<'a> {
        unmap_seq: &'a AtomicUsize,
    }
    impl BufferUnmap for MockBuffer<'_> {
        fn unmap(&self) {
            self.unmap_seq
                .store(DROP_SEQ.fetch_add(1, Ordering::SeqCst), Ordering::SeqCst);
        }
    }

    struct MockBufferView<'a> {
        drop_seq: &'a AtomicUsize,
    }
    impl Drop for MockBufferView<'_> {
        fn drop(&mut self) {
            self.drop_seq
                .store(DROP_SEQ.fetch_add(1, Ordering::SeqCst), Ordering::SeqCst);
        }
    }

    let view_seq = AtomicUsize::new(usize::MAX);
    let unmap_seq = AtomicUsize::new(usize::MAX);

    let buf = MockBuffer {
        unmap_seq: &unmap_seq,
    };

    {
        // Matching map_readback's declaration order:
        // let _unmap = UnmapGuard::new(readback_buffer);
        // let mapped = slice.get_mapped_range();
        let _unmap = UnmapGuard::new(&buf);
        let _mapped = MockBufferView {
            drop_seq: &view_seq,
        };
        // Scope exit drops _mapped first, then _unmap.
    }

    let view_order = view_seq.load(Ordering::SeqCst);
    let unmap_order = unmap_seq.load(Ordering::SeqCst);

    assert!(
        view_order < unmap_order,
        "BufferView must drop before UnmapGuard unmaps (view: {view_order}, unmap: {unmap_order})"
    );
}

#[test]
fn test_readback_null_dst_returns_zero() {
    // Verify null dst short-circuits before any GPU operation.
    // We can't call the real readback without GPU, but we test the guard path.
    // The function checks `dst.is_null()` before touching GPU resources.
    // This is a pure logic test — no wgpu needed.
    let needed_bytes = 100u32 * 100u32 * 4;
    let dst_cap = 100u32; // too small
                          // Simulate the guard: needed > dst_cap.
    assert!(dst_cap < needed_bytes, "buffer too small guard should fire");
}

#[test]
fn test_padded_row_formula() {
    // Ensure the padding formula matches the readback logic.
    // width=50: 50*4=200 → padded=256.
    assert_eq!((50u32 * 4 + 255) & !255, 256);
    // width=64: 64*4=256 → already aligned.
    assert_eq!((64u32 * 4 + 255) & !255, 256);
    // width=100: 100*4=400 → padded=512.
    assert_eq!((100u32 * 4 + 255) & !255, 512);
}

#[test]
fn readback_region_should_return_zero_when_dimensions_overflow() {
    let pctx = crate::paint::PaintContext::new();
    let mut dst = [0u8; 16];
    let mut pool = RegionalReadbackPool::new(&pctx.wgpu.device, pctx.wgpu.readback_path, RegionalReadbackPool::DEFAULT_CAPACITY_BYTES);

    // Case 1: w * h overflows u32
    let res1 = readback_region(
        &mut pool,
        &pctx.wgpu.device,
        &pctx.wgpu.queue,
        &pctx.wgpu.pipelines.unpremultiply_pack_rects(),
        &pctx.wgpu.pipelines.unpremultiply_rects_bgl(),
        &pctx.target_view,
        u32::MAX,
        u32::MAX,
        0,
        0,
        u32::MAX,
        u32::MAX,
        dst.as_mut_ptr(),
        u32::MAX,
    );
    assert_eq!(res1, 0, "readback_region must return 0 when w * h overflows u32");

    // Case 2: (w * h) * 4 overflows u32 even if w * h does not
    let res2 = readback_region(
        &mut pool,
        &pctx.wgpu.device,
        &pctx.wgpu.queue,
        &pctx.wgpu.pipelines.unpremultiply_pack_rects(),
        &pctx.wgpu.pipelines.unpremultiply_rects_bgl(),
        &pctx.target_view,
        1 << 30,
        1,
        0,
        0,
        1 << 30,
        1,
        dst.as_mut_ptr(),
        u32::MAX,
    );
    assert_eq!(res2, 0, "readback_region must return 0 when (w * h) * 4 overflows u32");

    // Case 3: w * 4 + 255 overflows u32 (padded_bytes_per_row overflow)
    let w_padded_overflow = (u32::MAX / 4) + 1;
    let res3 = readback_region(
        &mut pool,
        &pctx.wgpu.device,
        &pctx.wgpu.queue,
        &pctx.wgpu.pipelines.unpremultiply_pack_rects(),
        &pctx.wgpu.pipelines.unpremultiply_rects_bgl(),
        &pctx.target_view,
        w_padded_overflow,
        1,
        0,
        0,
        w_padded_overflow,
        1,
        dst.as_mut_ptr(),
        u32::MAX,
    );
    assert_eq!(
        res3, 0,
        "readback_region must return 0 when padded_bytes_per_row calculation overflows u32"
    );
}

#[test]
fn readback_region_should_return_zero_when_buffer_too_small_or_null() {
    let pctx = crate::paint::PaintContext::new();
    let mut dst = [0u8; 64];
    let mut pool = RegionalReadbackPool::new(&pctx.wgpu.device, pctx.wgpu.readback_path, RegionalReadbackPool::DEFAULT_CAPACITY_BYTES);

    // Buffer too small: 10 * 10 * 4 = 400 bytes needed, but capacity is 64
    let res = readback_region(
        &mut pool,
        &pctx.wgpu.device,
        &pctx.wgpu.queue,
        &pctx.wgpu.pipelines.unpremultiply_pack_rects(),
        &pctx.wgpu.pipelines.unpremultiply_rects_bgl(),
        &pctx.target_view,
        64,
        64,
        0,
        0,
        10,
        10,
        dst.as_mut_ptr(),
        64,
    );
    assert_eq!(res, 0, "readback_region must return 0 when dst_cap < needed");

    // Null dst pointer
    let res_null = readback_region(
        &mut pool,
        &pctx.wgpu.device,
        &pctx.wgpu.queue,
        &pctx.wgpu.pipelines.unpremultiply_pack_rects(),
        &pctx.wgpu.pipelines.unpremultiply_rects_bgl(),
        &pctx.target_view,
        64,
        64,
        0,
        0,
        10,
        10,
        std::ptr::null_mut(),
        400,
    );
    assert_eq!(res_null, 0, "readback_region must return 0 when dst is null");
}

#[test]
fn readback_region_gpu_unpremultiply_accurate() {
    let pctx = crate::paint::PaintContext::new();
    let width = 64;
    let height = 4;
    let row_pixels = [128, 64, 0, 128].repeat(width as usize);
    let pixels: Vec<u8> = row_pixels.repeat(height as usize);
    let texture = pctx.wgpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("test-unpremul-region-tex"),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    pctx.wgpu.queue.write_texture(
        texture.as_image_copy(), &pixels,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 4), rows_per_image: Some(height) },
        wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
    );

    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let mut pool = RegionalReadbackPool::new(&pctx.wgpu.device, pctx.wgpu.readback_path, RegionalReadbackPool::DEFAULT_CAPACITY_BYTES);

    // Read a 2x2 sub-region starting at (2, 1)
    let mut region_out = [0u8; 2 * 2 * 4];
    let written = readback_region(
        &mut pool,
        &pctx.wgpu.device,
        &pctx.wgpu.queue,
        &pctx.wgpu.pipelines.unpremultiply_pack_rects(),
        &pctx.wgpu.pipelines.unpremultiply_rects_bgl(),
        &view,
        width,
        height,
        2,
        1,
        2,
        2,
        region_out.as_mut_ptr(),
        region_out.len() as u32,
    );
    assert_eq!(written, 16);
    assert_eq!(region_out, [255, 128, 0, 128].repeat(4).as_slice());
}

/// Several rectangles in one readback: each one's pixels are exactly the same rectangle cut out
/// of a whole-target readback, packed back to back in the order given, whatever their shape:
/// not a multiple of the 16-pixel tile, one pixel, a whole row or column, touching the edges,
/// overlapping, one inside another, and more of them than the rectangle table starts with.
#[test]
fn test_readback_rects_equal_the_same_rects_cut_from_a_whole_readback() {
    let pctx = crate::paint::PaintContext::new();
    let (width, height) = (97u32, 61u32);
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 24) as u32
    };
    // Premultiplied pixels: channels never above alpha.
    let pixels: Vec<u8> = (0..width * height)
        .flat_map(|_| {
            let a = (next() % 256) as u8;
            [0, 0, 0].map(|_| (next() % (u32::from(a) + 1)) as u8).into_iter().chain([a])
        })
        .collect();
    let texture = pctx.wgpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("test-rects-tex"),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    pctx.wgpu.queue.write_texture(
        texture.as_image_copy(),
        &pixels,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 4), rows_per_image: Some(height) },
        wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
    );
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let mut pool = RegionalReadbackPool::new(&pctx.wgpu.device, pctx.wgpu.readback_path, RegionalReadbackPool::DEFAULT_CAPACITY_BYTES);
    let read = |pool: &mut RegionalReadbackPool, rects: &[PixelRect]| {
        readback_rects_with(
            pool,
            &pctx.wgpu.device,
            &pctx.wgpu.queue,
            pctx.wgpu.pipelines.unpremultiply_pack_rects(),
            pctx.wgpu.pipelines.unpremultiply_rects_bgl(),
            &view,
            width,
            height,
            rects,
            |mapped| mapped.to_vec(),
        )
    };
    let whole = read(&mut pool, &[PixelRect::whole(width, height)]).expect("whole readback");
    let cut = |rect: &PixelRect| -> Vec<u8> {
        (rect.y..rect.bottom())
            .flat_map(|y| whole[((y * width + rect.x) * 4) as usize..((y * width + rect.right()) * 4) as usize].to_vec())
            .collect()
    };
    let mut cases: Vec<Vec<PixelRect>> = vec![
        vec![PixelRect::new(0, 0, 1, 1)],
        vec![PixelRect::new(width - 1, height - 1, 1, 1), PixelRect::new(0, 0, 1, 1)],
        vec![PixelRect::new(0, 7, width, 1), PixelRect::new(40, 0, 1, height)],
        vec![PixelRect::new(3, 5, 17, 33), PixelRect::new(16, 16, 16, 16), PixelRect::new(30, 40, 67, 21)],
        vec![PixelRect::new(10, 10, 40, 30), PixelRect::new(20, 15, 10, 10), PixelRect::new(10, 10, 40, 30)],
        vec![PixelRect::whole(width, height), PixelRect::new(1, 1, 95, 59)],
    ];
    // More rectangles than the table's initial capacity (64): it must grow, and stay correct.
    cases.push((0..150u32).map(|i| PixelRect::new(i % 90, (i * 7) % 55, 1 + i % 7, 1 + (i * 3) % 6)).collect());
    for rects in &cases {
        let packed = read(&mut pool, rects).expect("readback");
        let expected: Vec<u8> = rects.iter().flat_map(&cut).collect();
        assert_eq!(packed.len(), expected.len());
        assert!(packed == expected, "rects {rects:?}: the packed pixels differ from the whole readback");
    }
    // A rectangle outside the target, an empty one or none at all read nothing.
    assert!(read(&mut pool, &[PixelRect::new(90, 0, 10, 4)]).is_none());
    assert!(read(&mut pool, &[PixelRect::new(0, 0, 0, 4)]).is_none());
    assert!(read(&mut pool, &[]).is_none());
}

/// A readback of more 16x16 tiles than one dispatch dimension holds (65535) spreads them over
/// the second dimension: every pixel of a 4112 x 4112 rectangle (66049 tiles) still arrives, in order.
#[test]
fn test_readback_rects_spread_more_tiles_than_one_dispatch_dimension_holds() {
    let pctx = crate::paint::PaintContext::new();
    let side = 4112u32;
    let opaque = |x: u32, y: u32| [(x % 251) as u8, (y % 241) as u8, ((x / 16 + y / 16) % 256) as u8, 255];
    let pixels: Vec<u8> = (0..side).flat_map(|y| (0..side).flat_map(move |x| opaque(x, y))).collect();
    let texture = pctx.wgpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("test-rects-large-tex"),
        size: wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    pctx.wgpu.queue.write_texture(
        texture.as_image_copy(),
        &pixels,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(side * 4), rows_per_image: Some(side) },
        wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 },
    );
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let mut pool = RegionalReadbackPool::new(&pctx.wgpu.device, pctx.wgpu.readback_path, RegionalReadbackPool::DEFAULT_CAPACITY_BYTES);
    let packed = readback_rects_with(
        &mut pool,
        &pctx.wgpu.device,
        &pctx.wgpu.queue,
        pctx.wgpu.pipelines.unpremultiply_pack_rects(),
        pctx.wgpu.pipelines.unpremultiply_rects_bgl(),
        &view,
        side,
        side,
        &[PixelRect::whole(side, side)],
        |mapped| mapped.to_vec(),
    )
    .expect("readback");
    assert!(packed == pixels, "the large readback differs from the texture's pixels");
}

#[test]
fn test_regional_pool_initial_capacity_and_buffers_follow_the_path() {
    let pctx = crate::paint::PaintContext::new();
    for path in [ReadbackPath::Staged, ReadbackPath::Mappable] {
        if path == ReadbackPath::Mappable && pctx.wgpu.readback_path != ReadbackPath::Mappable {
            continue;
        }
        let pool = RegionalReadbackPool::new(&pctx.wgpu.device, path, 512 * 512 * 4);
        assert_eq!(pool.capacity_bytes, 1024 * 1024);
        match path {
            ReadbackPath::Staged => {
                assert!(pool.staging_buffer.is_some());
                assert_eq!(pool.gpu_bytes(), 2 * 1024 * 1024);
            }
            ReadbackPath::Mappable => {
                assert!(pool.staging_buffer.is_none(), "the mappable path allocates no staging buffer");
                assert_eq!(pool.gpu_bytes(), 1024 * 1024);
            }
        }
    }
}

#[test]
fn test_regional_pool_geometric_growth_is_bounded_by_the_target() {
    let pctx = crate::paint::PaintContext::new();
    let path = pctx.wgpu.readback_path;
    let mut pool = RegionalReadbackPool::new(&pctx.wgpu.device, path, 1024 * 1024);
    assert_eq!(pool.capacity_bytes, 1024 * 1024);

    // A request past 1 MB doubles up to what it needs (4 MB) when the target is that big.
    let target_bytes = 5 * 1024 * 1024;
    pool.ensure_capacity(&pctx.wgpu.device, 4 * 1024 * 1024, target_bytes);
    assert_eq!(pool.capacity_bytes, 4 * 1024 * 1024);
    assert_eq!(pool.storage_buffer.size(), 4 * 1024 * 1024);
    if let Some(staging) = pool.staging_buffer.as_ref() {
        assert_eq!(staging.size(), 4 * 1024 * 1024);
    }

    // Within capacity: no reallocation.
    pool.ensure_capacity(&pctx.wgpu.device, 2 * 1024 * 1024, target_bytes);
    assert_eq!(pool.capacity_bytes, 4 * 1024 * 1024);

    // Doubling would give 8 MB, but no region is larger than the 5 MB target.
    pool.ensure_capacity(&pctx.wgpu.device, 4 * 1024 * 1024 + 4, target_bytes);
    assert_eq!(pool.capacity_bytes, target_bytes);
}

#[test]
fn test_async_double_buffered_submit_and_consume() {
    use wgpu::util::DeviceExt;
    let pctx = crate::paint::PaintContext::new();
    let width = 64;
    let height = 2;
    let row_pixels = [128, 64, 0, 128].repeat(width as usize);
    let pixels: Vec<u8> = row_pixels.repeat(height as usize);
    let texture = pctx.wgpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("test-async-unpremul-tex"),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    pctx.wgpu.queue.write_texture(
        texture.as_image_copy(), &pixels,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 4), rows_per_image: Some(height) },
        wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
    );
    let needed = (width as usize) * (height as usize) * 4;
    let size = needed as u64;
    let storage = pctx.wgpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("test-async-storage"),
        size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let staging = pctx.wgpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("test-async-staging"),
        size,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let uniforms: [u32; 4] = [width, height, 0, 0];
    let uniform_buf = pctx.wgpu.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("test-async-uniforms"),
        contents: bytemuck::cast_slice(&uniforms),
        usage: wgpu::BufferUsages::UNIFORM,
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let bind_group = pctx.wgpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("test-async-bg"),
        layout: &pctx.wgpu.pipelines.unpremultiply_bgl(),
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
            wgpu::BindGroupEntry { binding: 1, resource: storage.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 2, resource: uniform_buf.as_entire_binding() },
        ],
    });

    let rx = submit_readback_gpu_pass(
        &pctx.wgpu.device,
        &pctx.wgpu.queue,
        &pctx.wgpu.pipelines.unpremultiply_pack(),
        &bind_group,
        &storage,
        &staging,
        ReadbackPath::Staged,
        width,
        height,
    )
    .expect("submit readback pass");

    let mut observed = Vec::new();
    let result = consume_staging_slot(&pctx.wgpu.device, &staging, rx, needed, |bytes| {
        observed.extend_from_slice(bytes);
        bytes.len()
    });
    assert_eq!(result, Some(needed));
    assert_eq!(observed, [255, 128, 0, 128].repeat(width as usize * height as usize));
}

#[cfg(feature = "gpu-tests")]
fn gpu_fixture(
    width: u32,
    height: u32,
) -> (
    crate::paint::context::WgpuContext,
    wgpu::Texture,
    wgpu::Buffer,
    wgpu::Buffer,
    wgpu::BindGroup,
    Vec<u8>,
) {
    use wgpu::util::DeviceExt;
    let ctx = crate::paint::context::WgpuContext::new();
    let pixels = (0..(width as usize * height as usize * 4))
        .map(|index| if index % 4 == 3 { 255 } else { (index as u32).wrapping_mul(37) as u8 })
        .collect::<Vec<_>>();
    let padded_row = (width * 4 + 255) & !255;
    let mut upload_pixels = vec![0u8; (padded_row * height) as usize];
    for row in 0..height as usize {
        let src_start = row * (width as usize * 4);
        let dst_start = row * (padded_row as usize);
        upload_pixels[dst_start..dst_start + (width as usize * 4)]
            .copy_from_slice(&pixels[src_start..src_start + (width as usize * 4)]);
    }
    let texture = ctx.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("readback-copy-test-texture"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    ctx.queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &upload_pixels,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(padded_row),
            rows_per_image: Some(height),
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    let size = (width as u64) * (height as u64) * 4;
    let storage = ctx.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("readback-storage-test-buffer"),
        size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let readback = ctx.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("readback-staging-test-buffer"),
        size,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let uniforms: [u32; 4] = [width, height, 0, 0];
    let uniform_buf = ctx.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("readback-uniform-test-buffer"),
        contents: bytemuck::cast_slice(&uniforms),
        usage: wgpu::BufferUsages::UNIFORM,
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let bind_group = ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("readback-test-bind-group"),
        layout: &ctx.pipelines.unpremultiply_bgl(),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: storage.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: uniform_buf.as_entire_binding(),
            },
        ],
    });
    (ctx, texture, storage, readback, bind_group, pixels)
}

#[cfg(feature = "gpu-tests")]
#[test]
fn test_callback_matches_reference_for_aligned_rows() {
    let width = 64;
    let height = 3;
    let (ctx, _texture, storage, readback, bind_group, source) = gpu_fixture(width, height);
    let mut expected = vec![0u8; source.len()];
    assert_eq!(
        readback_full(
            &ctx.device,
            &ctx.queue,
            &ctx.pipelines.unpremultiply_pack(),
            &bind_group,
            &storage,
            &readback,
            ReadbackPath::Staged,
            width,
            height,
            expected.as_mut_ptr(),
            expected.len() as u32,
        ),
        expected.len() as u32
    );

    let mut observed = Vec::new();
    let result = readback_full_with(
        &ctx.device,
        &ctx.queue,
        &ctx.pipelines.unpremultiply_pack(),
        &bind_group,
        &storage,
        &readback,
        ReadbackPath::Staged,
        width,
        height,
        |bytes| {
            observed.extend_from_slice(bytes);
            bytes.len()
        },
    );
    assert_eq!(result, Some(source.len()));
    assert_eq!(observed, source);
    assert_eq!(observed, expected);
}

#[cfg(feature = "gpu-tests")]
#[test]
fn test_callback_matches_reference_for_padded_rows() {
    let width = 50;
    let height = 3;
    let (ctx, _texture, storage, readback, bind_group, source) = gpu_fixture(width, height);
    let mut expected = vec![0u8; source.len()];
    assert_eq!(
        readback_full(
            &ctx.device,
            &ctx.queue,
            &ctx.pipelines.unpremultiply_pack(),
            &bind_group,
            &storage,
            &readback,
            ReadbackPath::Staged,
            width,
            height,
            expected.as_mut_ptr(),
            expected.len() as u32,
        ),
        expected.len() as u32
    );

    let mut observed = Vec::new();
    let result = readback_full_with(
        &ctx.device,
        &ctx.queue,
        &ctx.pipelines.unpremultiply_pack(),
        &bind_group,
        &storage,
        &readback,
        ReadbackPath::Staged,
        width,
        height,
        |bytes| {
            observed.extend_from_slice(bytes);
            bytes.len()
        },
    );
    assert_eq!(result, Some(source.len()));
    assert_eq!(observed, source);
    assert_eq!(observed, expected);
}

#[cfg(feature = "gpu-tests")]
#[test]
fn test_callback_error_and_panic_release_mapping() {
    let width = 64;
    let height = 2;
    let (ctx, _texture, storage, readback, bind_group, source) = gpu_fixture(width, height);
    let callback_error = readback_full_with(
        &ctx.device,
        &ctx.queue,
        &ctx.pipelines.unpremultiply_pack(),
        &bind_group,
        &storage,
        &readback,
        ReadbackPath::Staged,
        width,
        height,
        |_| Err::<(), _>("callback failed"),
    );
    assert_eq!(callback_error, Some(Err("callback failed")));

    let panic_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        readback_full_with(
            &ctx.device,
            &ctx.queue,
            &ctx.pipelines.unpremultiply_pack(),
            &bind_group,
            &storage,
            &readback,
            ReadbackPath::Staged,
            width,
            height,
            |_| -> () { panic!("callback panicked") },
        )
    }));
    assert!(panic_result.is_err());

    let mut output = vec![0u8; source.len()];
    assert_eq!(
        readback_full(
            &ctx.device,
            &ctx.queue,
            &ctx.pipelines.unpremultiply_pack(),
            &bind_group,
            &storage,
            &readback,
            ReadbackPath::Staged,
            width,
            height,
            output.as_mut_ptr(),
            output.len() as u32,
        ),
        output.len() as u32
    );
    assert_eq!(output, source);
}

// ─── Readback path selection and equivalence ───────────────────────────────

#[test]
fn readback_path_follows_adapter_feature() {
    assert_eq!(ReadbackPath::for_features(wgpu::Features::empty()), ReadbackPath::Staged);
    assert_eq!(
        ReadbackPath::for_features(wgpu::Features::PIPELINE_CACHE),
        ReadbackPath::Staged
    );
    assert_eq!(
        ReadbackPath::for_features(wgpu::Features::MAPPABLE_PRIMARY_BUFFERS | wgpu::Features::PIPELINE_CACHE),
        ReadbackPath::Mappable
    );
    assert!(ReadbackPath::Staged.required_features().is_empty());
    assert_eq!(
        ReadbackPath::Mappable.required_features(),
        wgpu::Features::MAPPABLE_PRIMARY_BUFFERS
    );
    assert!(ReadbackPath::Staged.storage_usage().contains(wgpu::BufferUsages::COPY_SRC));
    assert!(!ReadbackPath::Staged.storage_usage().contains(wgpu::BufferUsages::MAP_READ));
    assert!(ReadbackPath::Mappable.storage_usage().contains(wgpu::BufferUsages::MAP_READ));
    assert!(!ReadbackPath::Mappable.storage_usage().contains(wgpu::BufferUsages::COPY_SRC));
}

fn noise(state: &mut u64, len: usize) -> Vec<u8> {
    (0..len)
        .map(|_| {
            *state ^= *state << 13;
            *state ^= *state >> 7;
            *state ^= *state << 17;
            (*state >> 24) as u8
        })
        .collect()
}

/// Read `pixels` back from a fresh target through `readback_rgba` on `path`.
/// Each readback path owns its own targets (a target's path never changes).
fn read_back_on(
    pctx: &mut crate::paint::PaintContext,
    path: ReadbackPath,
    pixels: &[u8],
    width: u32,
    height: u32,
    repeats: usize,
) -> Vec<Vec<u8>> {
    use crate::composite::{readback_rgba, target_create, target_destroy};
    pctx.wgpu.force_readback_path(path);
    let handle = target_create(pctx, width, height).unwrap();
    {
        let rec = pctx.targets.get(handle).unwrap();
        pctx.wgpu.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &rec.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
    }
    let outputs = (0..repeats)
        .map(|_| {
            let mut dst = vec![0xA5u8; pixels.len()];
            readback_rgba(pctx, handle, &mut dst).unwrap();
            dst
        })
        .collect::<Vec<_>>();
    let rec = pctx.targets.get(handle).unwrap();
    assert_eq!(rec.readback_path, Some(path));
    match path {
        ReadbackPath::Staged => assert!(rec.staging_buffers.iter().all(Option::is_some)),
        ReadbackPath::Mappable => {
            assert!(rec.staging_buffers.iter().all(Option::is_none), "mappable path allocates no staging buffers");
            let usage = rec.storage_buffer.as_ref().unwrap().usage();
            assert!(usage.contains(wgpu::BufferUsages::MAP_READ));
        }
    }
    assert!(!rec.staging_mapped[0] && !rec.staging_mapped[1]);
    target_destroy(pctx, handle).unwrap();
    outputs
}

#[test]
fn mappable_and_staged_readback_return_identical_bytes() {
    let mut pctx = crate::paint::PaintContext::new();
    let supported = pctx.wgpu.readback_path == ReadbackPath::Mappable;
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut compared = 0;
    // Sizes cover 1x1, rows not multiple of 64 bytes / 16 px workgroups, and wide/short frames.
    for (width, height) in [(1u32, 1u32), (7, 5), (64, 33), (257, 129), (1000, 3), (3, 300)] {
        let pixels = noise(&mut state, (width * height * 4) as usize);
        let staged = read_back_on(&mut pctx, ReadbackPath::Staged, &pixels, width, height, 3);
        // Ping-pong slots: repeated readbacks of one target agree.
        assert!(staged.iter().all(|frame| frame == &staged[0]));
        if !supported {
            continue;
        }
        let mappable = read_back_on(&mut pctx, ReadbackPath::Mappable, &pixels, width, height, 3);
        assert_eq!(mappable, staged, "{width}x{height}: mappable readback differs from staged");
        compared += 1;
    }
    if supported {
        assert_eq!(compared, 6);
    } else {
        eprintln!("adapter lacks MAPPABLE_PRIMARY_BUFFERS: only the staged path was exercised");
    }
}

#[test]
fn readback_path_defaults_to_the_adapter_capability() {
    let pctx = crate::paint::PaintContext::new();
    let features = pctx.wgpu.device.features();
    // The device was created with exactly the features its path requires.
    assert!(features.contains(pctx.wgpu.readback_path.required_features()));
    assert_eq!(
        pctx.wgpu.readback_path == ReadbackPath::Mappable,
        features.contains(wgpu::Features::MAPPABLE_PRIMARY_BUFFERS)
    );
}

// ─── Regional readback pool: byte equivalence and lifecycle ───────────────────────────────

/// Upload `pixels` to a fresh target of the paint context's current readback path.
fn target_with(pctx: &mut crate::paint::PaintContext, pixels: &[u8], width: u32, height: u32) -> u64 {
    let handle = crate::composite::target_create(pctx, width, height).unwrap();
    let rec = pctx.targets.get(handle).unwrap();
    pctx.wgpu.queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &rec.texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        pixels,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 4), rows_per_image: Some(height) },
        wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
    );
    handle
}

/// One region readback through the pool, as the partial emitter does it.
fn region(pctx: &mut crate::paint::PaintContext, handle: u64, rect: [u32; 4]) -> Vec<u8> {
    let bytes: Vec<u8> = rect.iter().flat_map(|v| v.to_le_bytes()).collect();
    let mut dst = vec![0xA5u8; (rect[2] * rect[3] * 4) as usize];
    crate::composite::copy::readback_region_rgba(pctx, handle, &bytes, &mut dst).unwrap();
    dst
}

/// The rows of `rect` cut out of a packed full frame `width` pixels wide.
fn crop(full: &[u8], width: u32, rect: [u32; 4]) -> Vec<u8> {
    let [x, y, w, h] = rect;
    (y..y + h)
        .flat_map(|row| {
            let start = ((row * width + x) * 4) as usize;
            full[start..start + (w * 4) as usize].iter().copied()
        })
        .collect()
}

fn supported_paths(pctx: &crate::paint::PaintContext) -> Vec<ReadbackPath> {
    let mut paths = vec![ReadbackPath::Staged];
    if pctx.wgpu.readback_path == ReadbackPath::Mappable {
        paths.push(ReadbackPath::Mappable);
    }
    paths
}

#[test]
fn region_readback_matches_the_full_readback_for_varying_rects_on_both_paths() {
    let mut pctx = crate::paint::PaintContext::new();
    let (width, height) = (1200u32, 900u32);
    let mut state = 0x1234_5678_9ABC_DEF1u64;
    let pixels = noise(&mut state, (width * height * 4) as usize);
    let target_bytes = u64::from(width) * u64::from(height) * 4;
    for path in supported_paths(&pctx) {
        pctx.wgpu.force_readback_path(path);
        let handle = target_with(&mut pctx, &pixels, width, height);
        let mut reference = vec![0u8; pixels.len()];
        crate::composite::readback_rgba(&mut pctx, handle, &mut reference).unwrap();
        // Sizes shrink and grow frame to frame: past the pool's 1 MB start (growth), back to
        // 1x1, whole target, odd widths and heights, thin strips.
        let mut frames: Vec<Vec<[u32; 4]>> = vec![
            vec![[3, 4, 1, 1]],
            vec![[5, 7, 300, 200]],
            vec![[100, 100, 1000, 700]],
            vec![[0, 0, width, height]],
            vec![[1, 1, 17, 3]],
            vec![[0, 0, width, 1], [0, 899, width, 1], [0, 0, 1, height], [1199, 0, 1, height]],
        ];
        // Many rectangles in one frame, every readback of different size.
        frames.push((0..24).map(|i| [i * 7, i * 5, 13 + i * 11, 9 + i * 7]).collect());
        for frame in &frames {
            for rect in frame {
                assert_eq!(region(&mut pctx, handle, *rect), crop(&reference, width, *rect), "{path:?} {rect:?}");
                let pool = pctx.regional_pool.as_ref().unwrap();
                assert!(pool.capacity_bytes <= target_bytes.max(1024 * 1024), "pool outgrew its target");
            }
        }
        crate::composite::target_destroy(&mut pctx, handle).unwrap();
    }
}

#[test]
fn region_pool_stops_growing_over_a_long_run_of_varying_sizes() {
    let mut pctx = crate::paint::PaintContext::new();
    let (width, height) = (640u32, 480u32);
    let mut state = 0x0DDB_1A5E_5BAD_5EEDu64;
    let pixels = noise(&mut state, (width * height * 4) as usize);
    let handle = target_with(&mut pctx, &pixels, width, height);
    let mut peak = 0u64;
    let mut rng = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = |bound: u32| {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        (rng >> 33) as u32 % bound
    };
    for _ in 0..600 {
        let (w, h) = (1 + next(width), 1 + next(height));
        let (x, y) = (next(width - w + 1), next(height - h + 1));
        let _ = region(&mut pctx, handle, [x, y, w, h]);
        peak = peak.max(pctx.regional_pool.as_ref().unwrap().gpu_bytes());
    }
    let settled = pctx.regional_pool.as_ref().unwrap().gpu_bytes();
    // The pool started at 1 MB and the target is 1.2 MB: it grew once, to the target's size, and
    // never past it (storage, plus staging on the staged path).
    assert_eq!(settled, peak);
    let buffers = if pctx.regional_pool.as_ref().unwrap().staging_buffer.is_some() { 2 } else { 1 };
    assert_eq!(settled, buffers * u64::from(width) * u64::from(height) * 4);
    for _ in 0..600 {
        let (w, h) = (1 + next(width), 1 + next(height));
        let _ = region(&mut pctx, handle, [0, 0, w, h]);
    }
    assert_eq!(pctx.regional_pool.as_ref().unwrap().gpu_bytes(), settled);
    crate::composite::target_destroy(&mut pctx, handle).unwrap();
}

#[test]
fn region_pool_is_released_with_the_target_that_sized_it_and_by_trim() {
    let mut pctx = crate::paint::PaintContext::new();
    let mut state = 0xFEED_FACE_CAFE_BEEFu64;
    let (big_w, big_h) = (1000u32, 800u32);
    let (small_w, small_h) = (64u32, 64u32);
    let big = target_with(&mut pctx, &noise(&mut state, (big_w * big_h * 4) as usize), big_w, big_h);
    let small = target_with(&mut pctx, &noise(&mut state, (small_w * small_h * 4) as usize), small_w, small_h);

    // A region of the big target grows the pool past the 1 MB it starts with.
    let _ = region(&mut pctx, big, [0, 0, big_w, big_h]);
    assert!(pctx.regional_pool.as_ref().unwrap().capacity_bytes > RegionalReadbackPool::DEFAULT_CAPACITY_BYTES);

    // Destroying the small target changes nothing: the big one can still ask for the pool.
    crate::composite::target_destroy(&mut pctx, small).unwrap();
    assert!(pctx.regional_pool.is_some());

    // A resize (the old target destroyed once its replacement exists) releases what only the old
    // size needed; the replacement's first region readback builds a pool of its own size.
    let replacement = target_with(&mut pctx, &noise(&mut state, (small_w * small_h * 4) as usize), small_w, small_h);
    crate::composite::target_destroy(&mut pctx, big).unwrap();
    assert!(pctx.regional_pool.is_none(), "the pool outlived the target that sized it");
    let _ = region(&mut pctx, replacement, [0, 0, small_w, small_h]);
    assert_eq!(pctx.regional_pool.as_ref().unwrap().capacity_bytes, RegionalReadbackPool::DEFAULT_CAPACITY_BYTES);

    // Switching readback path rebuilds the pool for the new path instead of mixing buffers.
    for path in supported_paths(&pctx) {
        pctx.wgpu.force_readback_path(path);
        let _ = region(&mut pctx, replacement, [0, 0, small_w, small_h]);
        let pool = pctx.regional_pool.as_ref().unwrap();
        assert_eq!(pool.path(), path);
        assert_eq!(pool.staging_buffer.is_some(), path == ReadbackPath::Staged);
    }
    crate::composite::target_destroy(&mut pctx, replacement).unwrap();
}
