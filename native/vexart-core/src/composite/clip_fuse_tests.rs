// Equivalence of the fused clip composite vs the legacy copy/crop/copy/transform
// chain on the real GPU, plus the emulation self-test.
//
// Non-vacuity: removing the `q8` quantisation steps from `clip_fuse.wgsl`
// (return `v`) or from `fs_emul` makes `fused_matches_chain_exhaustive` and the
// self-test fail with +-1 LSB mismatches (verified when this was written).
#[allow(unused_imports)]
use crate::paint::{Color, LoadMode};
use super::*;
use crate::composite::ClippedRegion;
use crate::paint::instances::BridgeImageTransformInstance;

fn rng(state: &mut u64) -> u32 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    (*state >> 16) as u32
}

fn write_tex(pctx: &PaintContext, target: u64, data: &[u8], w: u32, h: u32) {
    let rec = pctx.targets.get(target).unwrap();
    pctx.wgpu.queue.write_texture(
        wgpu::TexelCopyTextureInfo { texture: &rec.texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        data,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(h) },
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
    );
}

fn read_tex(pctx: &mut PaintContext, target: u64, w: u32, h: u32) -> Vec<u8> {
    // The copy below is submitted on its own: what the frame recorded goes first.
    pctx.submit_recorded();
    let rec = pctx.targets.get(target).unwrap();
    let bpr = (w * 4 + 255) & !255;
    let buf = pctx.wgpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: None, size: (bpr * h) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false,
    });
    let mut enc = pctx.wgpu.device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo { texture: &rec.texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        wgpu::TexelCopyBufferInfo { buffer: &buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(bpr), rows_per_image: Some(h) } },
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
    );
    pctx.wgpu.queue.submit(std::iter::once(enc.finish()));
    let slice = buf.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| { let _ = tx.send(r); });
    let _ = pctx.wgpu.device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv().unwrap().unwrap();
    let data = slice.get_mapped_range().unwrap();
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h { let s = (y * bpr) as usize; out.extend_from_slice(&data[s..s + (w * 4) as usize]); }
    drop(data);
    buf.unmap();
    out
}

fn run_case(pctx: &mut PaintContext, src_data: &[u8], dst_data: &[u8], w: u32, h: u32, sx: u32, sy: u32, cw: u32, ch: u32, dx: u32, dy: u32) -> (Vec<u8>, Vec<u8>) {
    let s = target_create(pctx, w, h).unwrap();
    write_tex(pctx, s, src_data, w, h);
    // reference chain: copy whole -> crop via image layer onto transparent -> copy -> transform composite
    let i1 = copy_region_to_image(pctx, s, 0, 0, w, h).unwrap();
    let t2 = target_create(pctx, cw, ch).unwrap();
    target_begin_layer(pctx, t2, LoadMode::Clear(Color::TRANSPARENT)).unwrap();
    composite_render_image_layer(pctx, t2, i1, -(sx as f32), -(sy as f32), w as f32, h as f32, 0, Color::TRANSPARENT).unwrap();
    target_end_layer(pctx, t2).unwrap();
    let i2 = copy_region_to_image(pctx, t2, 0, 0, cw, ch).unwrap();
    let d1 = target_create(pctx, w, h).unwrap();
    let d2 = target_create(pctx, w, h).unwrap();
    write_tex(pctx, d1, dst_data, w, h);
    write_tex(pctx, d2, dst_data, w, h);
    let l = (dx as f32 / w as f32) * 2.0 - 1.0; let r = ((dx + cw) as f32 / w as f32) * 2.0 - 1.0;
    let t = 1.0 - (dy as f32 / h as f32) * 2.0; let b = 1.0 - ((dy + ch) as f32 / h as f32) * 2.0;
    let inst = BridgeImageTransformInstance { p0x: l, p0y: t, p1x: r, p1y: t, p2x: l, p2y: b, p3x: r, p3y: b, opacity: 1.0, fit_x: 0.0, fit_y: 0.0, radius: 0.0 };
    target_begin_layer(pctx, d1, LoadMode::Load).unwrap();
    composite_render_image_transform_layer(pctx, d1, i2, &inst, Color::TRANSPARENT).unwrap();
    target_end_layer(pctx, d1).unwrap();
    target_begin_layer(pctx, d2, LoadMode::Load).unwrap();
    composite_render_clipped_region(pctx, d2, s, ClippedRegion { dest_x: dx, dest_y: dy, w: cw, h: ch, src_x: sx, src_y: sy }).unwrap();
    target_end_layer(pctx, d2).unwrap();
    pctx.images.remove(&i1);
    pctx.images.remove(&i2);
    let a = read_tex(pctx, d1, w, h);
    let b = read_tex(pctx, d2, w, h);
    // `s` was consumed by the fused composite and returned to the pool by end_layer.
    assert!(pctx.targets.get(s).is_none());
    for t in [d1, d2, t2] { target_destroy(pctx, t).unwrap(); }
    (a, b)
}

#[test]
fn fused_matches_chain_exhaustive() {
    let mut pctx = PaintContext::new();
    let (w, h) = (256u32, 256u32);
    // Source: x = colour value, y = alpha value. Channel mapping rotates so that
    // every channel sees every (colour, alpha) pair across the three runs.
    let mut total = 0u64; let mut bad = 0u64; let mut seed = 0x9E3779B97F4A7C15u64;
    for variant in 0..3u32 {
        let mut src = vec![0u8; (w * h * 4) as usize];
        for y in 0..h { for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            let c = x as u8;
            let chans = [c, c.wrapping_mul(7).wrapping_add(variant as u8 * 61), 255 - c];
            src[i] = chans[(variant as usize) % 3]; src[i + 1] = chans[(variant as usize + 1) % 3]; src[i + 2] = chans[(variant as usize + 2) % 3];
            src[i + 3] = y as u8;
        } }
        for _rep in 0..8 {
            let mut dst = vec![0u8; (w * h * 4) as usize];
            for p in dst.iter_mut() { *p = rng(&mut seed) as u8; }
            // keep dst valid-ish premultiplied? target holds premult; random is fine for blend arithmetic
            let (a, b) = run_case(&mut pctx, &src, &dst, w, h, 0, 0, w, h, 0, 0);
            for i in 0..a.len() { total += 1; if a[i] != b[i] { bad += 1; if bad < 12 { eprintln!("MISMATCH variant={} px={} ch={} ref={} fused={} src={:?} dst={:?}", variant, i/4, i%4, a[i], b[i], &src[i/4*4..i/4*4+4], &dst[i/4*4..i/4*4+4]); } } }
        }
    }
    eprintln!("EXHAUSTIVE total={} mismatches={}", total, bad);
    assert_eq!(bad, 0);
}

#[test]
fn fused_matches_chain_with_offsets() {
    let mut pctx = PaintContext::new();
    let mut seed = 0xD1B54A32D192ED03u64;
    let mut bad = 0u64; let mut total = 0u64;
    for _ in 0..40 {
        let w = 40 + rng(&mut seed) % 300; let h = 30 + rng(&mut seed) % 200;
        let cw = 1 + rng(&mut seed) % w; let ch = 1 + rng(&mut seed) % h;
        let sx = rng(&mut seed) % (w - cw + 1); let sy = rng(&mut seed) % (h - ch + 1);
        let dw = w + 50; let dh = h + 50;
        let dx = rng(&mut seed) % (dw - cw + 1); let dy = rng(&mut seed) % (dh - ch + 1);
        let mut src = vec![0u8; (w * h * 4) as usize];
        for y in 0..h { for x in 0..w { let i = ((y * w + x) * 4) as usize;
            let a = (rng(&mut seed) % 256) as u8; src[i+3] = a;
            for c in 0..3 { let v = (rng(&mut seed) % 256) as u8; src[i+c] = ((v as u32 * a as u32 + 127) / 255) as u8; } } }
        let mut dst = vec![0u8; (dw * dh * 4) as usize];
        for p in dst.iter_mut() { *p = rng(&mut seed) as u8; }
        // run_case uses same size for dest as src; emulate by using dest same dims: skip dw/dh
        let dst2: Vec<u8> = (0..(w*h*4) as usize).map(|i| dst[i]).collect();
        let dx = dx.min(w - cw); let dy = dy.min(h - ch);
        let (a, b) = run_case(&mut pctx, &src, &dst2, w, h, sx, sy, cw, ch, dx, dy);
        for i in 0..a.len() { total += 1; if a[i] != b[i] { bad += 1; } }
    }
    eprintln!("OFFSETS total={} mismatches={}", total, bad);
    assert_eq!(bad, 0);
}

#[test]
fn clip_emulation_selftest_passes_and_is_cheap() {
    let mut pctx = PaintContext::new();
    let t = std::time::Instant::now();
    let ok = crate::composite::clip_chain_emulation_exact(&mut pctx);
    eprintln!("SELFTEST exact={} ms={:.2}", ok, t.elapsed().as_secs_f64() * 1e3);
    assert!(ok);
}

#[test]
fn consumed_source_is_not_reused_before_submit() {
    // Two sources of the same size are consumed in one layer: both must stay
    // intact (not recycled by the pool) until the layer is submitted.
    let mut pctx = PaintContext::new();
    let (w, h) = (32u32, 32u32);
    let s1 = target_create(&mut pctx, w, h).unwrap();
    let a: Vec<u8> = (0..w * h).flat_map(|_| [255u8, 0, 0, 255]).collect();
    write_tex(&pctx, s1, &a, w, h);
    let s2 = target_create(&mut pctx, w, h).unwrap();
    let b: Vec<u8> = (0..w * h).flat_map(|_| [0u8, 0, 255, 255]).collect();
    write_tex(&pctx, s2, &b, w, h);
    let d = target_create(&mut pctx, 64, 32).unwrap();
    target_begin_layer(&mut pctx, d, LoadMode::Clear(Color::TRANSPARENT)).unwrap();
    composite_render_clipped_region(&mut pctx, d, s1, ClippedRegion { dest_x: 0, dest_y: 0, w, h, src_x: 0, src_y: 0 }).unwrap();
    // The consumed handle is gone, and a fresh target of the same size must not alias it.
    let s3 = target_create(&mut pctx, w, h).unwrap();
    let c: Vec<u8> = (0..w * h).flat_map(|_| [0u8, 255, 0, 255]).collect();
    write_tex(&pctx, s3, &c, w, h);
    composite_render_clipped_region(&mut pctx, d, s2, ClippedRegion { dest_x: w, dest_y: 0, w, h, src_x: 0, src_y: 0 }).unwrap();
    target_end_layer(&mut pctx, d).unwrap();
    let out = read_tex(&mut pctx, d, 64, 32);
    assert_eq!(&out[0..4], &[255, 0, 0, 255]);
    assert_eq!(&out[(w as usize) * 4..(w as usize) * 4 + 4], &[0, 0, 255, 255]);
    // Errors leave ownership with the caller.
    assert!(composite_render_clipped_region(&mut pctx, d, s3, ClippedRegion { dest_x: 0, dest_y: 0, w, h, src_x: 0, src_y: 0 }).is_err());
    assert!(pctx.targets.get(s3).is_some());
}
