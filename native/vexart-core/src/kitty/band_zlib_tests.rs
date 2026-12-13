use super::*;
use flate2::read::ZlibDecoder;
use std::collections::HashSet;
use std::io::Read;

fn rng(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

fn noise(state: &mut u64, len: usize) -> Vec<u8> {
    (0..len).map(|_| (rng(state) >> 24) as u8).collect()
}

/// UI-like content: long runs of a few colours, so bands compress well.
fn flat(state: &mut u64, len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(len);
    while out.len() < len {
        let colour = [(rng(state) % 4) as u8 * 60, 30, 46, 255];
        let run = 1 + (rng(state) % 64) as usize;
        for _ in 0..run {
            out.extend_from_slice(&colour);
        }
    }
    out.truncate(len);
    out
}

fn inflate(stream: &[u8]) -> Vec<u8> {
    // flate2's ZlibDecoder verifies the trailing adler32 and the stream end.
    let mut out = Vec::new();
    ZlibDecoder::new(stream).read_to_end(&mut out).expect("banded stream must be valid zlib");
    out
}

fn encode(compressor: &mut BandCompressor, rgba: &[u8], width: u32) -> Vec<u8> {
    let hashes = BandHashes::scan(rgba, width);
    compressor.compress(rgba, &hashes).expect("compress")
}

#[test]
fn adler_combine_matches_adler_of_the_concatenation() {
    let mut state = 0x1234_5678_9ABC_DEF1u64;
    for _ in 0..200 {
        let (alen, blen) = ((rng(&mut state) % 3000) as usize + 1, (rng(&mut state) % 70_000) as usize + 1);
        let a = noise(&mut state, alen);
        let b = noise(&mut state, blen);
        let sum = |bytes: &[u8]| {
            let mut adler = adler2::Adler32::new();
            adler.write_slice(bytes);
            adler.checksum()
        };
        let whole = [a.clone(), b.clone()].concat();
        assert_eq!(adler_combine(sum(&a), sum(&b), b.len()), sum(&whole));
    }
    // Long, 0xFF-heavy bands stress the modulo reductions.
    let ones = vec![0xFFu8; 300_000];
    let sum = |bytes: &[u8]| {
        let mut adler = adler2::Adler32::new();
        adler.write_slice(bytes);
        adler.checksum()
    };
    assert_eq!(adler_combine(sum(&ones), sum(&ones), ones.len()), sum(&[ones.clone(), ones.clone()].concat()));
}

#[test]
fn layout_is_row_aligned_and_covers_the_buffer() {
    for (width, rows) in [(1u32, 1usize), (10, 3), (100, 1000), (1920, 1080), (5000, 7), (0, 5)] {
        let len = (width as usize) * 4 * rows;
        let layout = BandLayout::new(len, width);
        let mut covered = 0;
        for index in 0..layout.count() {
            let range = layout.range(index);
            assert_eq!(range.start, covered);
            if width > 0 {
                assert_eq!(range.start % (width as usize * 4), 0, "bands start on a row");
            }
            covered = range.end;
        }
        assert_eq!(covered, len);
    }
    assert_eq!(BandLayout::new(0, 64).count(), 0);
}

#[test]
fn banded_stream_decodes_to_the_input_for_awkward_shapes() {
    let mut state = 0xC0FFEE_u64;
    for workers in [0usize, 3] {
        let mut compressor = BandCompressor::with_workers(workers);
        // (width, height): 1x1, a single row, heights that leave a short last band
        // (width 100 => 327 rows per band), a band exactly filled, wide rows.
        let shapes = [
            (1u32, 1u32),
            (1, 0),
            (640, 1),
            (3, 2),
            (100, 327),
            (100, 328),
            (100, 654),
            (100, 1000),
            (257, 129),
            (1920, 1),
            (1920, 33),
            (40_000, 2),
        ];
        for (width, height) in shapes {
            let len = width as usize * height as usize * 4;
            for rgba in [
                vec![0u8; len],
                vec![255u8; len],
                noise(&mut state, len),
                flat(&mut state, len),
            ] {
                assert_eq!(inflate(&encode(&mut compressor, &rgba, width)), rgba, "{width}x{height}");
            }
        }
        // Empty input is a valid empty zlib stream.
        assert!(inflate(&encode(&mut compressor, &[], 64)).is_empty());
    }
}

#[test]
fn tiny_inputs_whose_length_is_not_a_pixel_multiple_still_roundtrip() {
    let mut compressor = BandCompressor::with_workers(1);
    for len in [1usize, 2, 3, 5, 7, 4093] {
        let rgba: Vec<u8> = (0..len).map(|i| (i * 31) as u8).collect();
        assert_eq!(inflate(&encode(&mut compressor, &rgba, 2)), rgba);
    }
}

#[test]
fn cache_hits_and_misses_interleave_without_changing_the_decoded_bytes() {
    let mut state = 0xFEED_FACE_u64;
    for workers in [0usize, 3] {
        let mut compressor = BandCompressor::with_workers(workers);
        let (width, height) = (320u32, 700u32); // 1280-byte rows, 102 rows per band, 7 bands
        let rowbytes = width as usize * 4;
        let layout = BandLayout::new(rowbytes * height as usize, width);
        let bands = layout.count();
        assert!(bands >= 6);
        let mut frame = flat(&mut state, rowbytes * height as usize);
        let first = encode(&mut compressor, &frame, width);
        assert_eq!(inflate(&first), frame);
        assert_eq!(compressor.last_compressed_bands, bands - duplicate_bands(&frame, layout));

        // Identical frame: nothing is compressed, the stream is byte-identical.
        let again = encode(&mut compressor, &frame, width);
        assert_eq!(compressor.last_compressed_bands, 0);
        assert_eq!(again, first);

        // Touch some bands, leave others: only the touched ones are recompressed.
        for step in 0..30 {
            let touched = (rng(&mut state) % bands as u64) as usize;
            let range = layout.range(touched);
            let at = range.start + (rng(&mut state) as usize % range.len());
            frame[at] = frame[at].wrapping_add(1 + step as u8);
            let encoded = encode(&mut compressor, &frame, width);
            assert_eq!(inflate(&encoded), frame, "step {step}");
            assert!(compressor.last_compressed_bands <= 1, "step {step}: {}", compressor.last_compressed_bands);
            // Revisiting a band's previous content is a hit again (previous generation).
            if step % 5 == 4 {
                let repainted = flat(&mut state, frame.len());
                assert_eq!(inflate(&encode(&mut compressor, &repainted, width)), repainted);
                frame = repainted;
            }
        }
    }
}

fn duplicate_bands(frame: &[u8], layout: BandLayout) -> usize {
    let mut seen = HashSet::new();
    (0..layout.count()).filter(|&index| !seen.insert(frame[layout.range(index)].to_vec())).count()
}

#[test]
fn repeated_band_contents_are_compressed_once_per_frame() {
    let mut compressor = BandCompressor::with_workers(2);
    let width = 64u32; // 256-byte rows, 512 rows per band
    let band = vec![7u8; 512 * 256];
    let rgba = [band.clone(), band.clone(), band.clone(), band].concat();
    assert_eq!(inflate(&encode(&mut compressor, &rgba, width)), rgba);
    assert_eq!(compressor.last_compressed_bands, 1);
}

#[test]
fn cache_memory_stays_within_two_generations() {
    let mut state = 0xABCD_EF01u64;
    let mut compressor = BandCompressor::with_workers(2);
    let width = 1024u32;
    // Noise does not compress: every frame adds ~its full size to the cache.
    let len = width as usize * 4 * 768; // 3 MiB
    let mut peak = 0;
    for _ in 0..40 {
        let rgba = noise(&mut state, len);
        assert_eq!(inflate(&encode(&mut compressor, &rgba, width)), rgba);
        peak = peak.max(compressor.cache.total_bytes());
    }
    // The generation budget follows the frame (twice its compressed size, 6 MiB here).
    let generation = compressor.cache.generation_bytes;
    assert!(generation > 2 * CACHE_MIN_GENERATION_BYTES && generation <= CACHE_GENERATION_BYTES);
    let band_cost = BAND_TARGET_BYTES + BAND_TARGET_BYTES / 8;
    assert!(
        peak <= 2 * (generation + band_cost),
        "cache grew to {peak} bytes (generation budget {generation})"
    );
    assert!(peak > generation, "the bound was actually reached");
}

#[test]
fn cache_of_ui_sized_frames_stays_small_and_still_hits_across_frames() {
    // Frames that compress to a few hundred KB must not grow the cache toward its ceiling,
    // however many different frames pass through.
    let mut state = 0x5EED_0001u64;
    let mut compressor = BandCompressor::with_workers(2);
    let width = 1920u32;
    let len = width as usize * 4 * 1080;
    let base = flat(&mut state, len);
    let mut peak = 0;
    for frame in 0..60u32 {
        // A band-sized stripe (straddling two bands) changes every frame; the rest repeats.
        let mut rgba = base.clone();
        let at = (frame as usize * 31 % 60) * BAND_TARGET_BYTES;
        let stripe = noise(&mut state, BAND_TARGET_BYTES.min(len - at));
        rgba[at..at + stripe.len()].copy_from_slice(&stripe);
        assert_eq!(inflate(&encode(&mut compressor, &rgba, width)), rgba);
        if frame > 0 {
            assert!(
                compressor.last_compressed_bands <= 6,
                "frame {frame}: {} bands recompressed",
                compressor.last_compressed_bands
            );
        }
        peak = peak.max(compressor.cache.total_bytes());
    }
    let band_cost = BAND_TARGET_BYTES + BAND_TARGET_BYTES / 8;
    assert!(
        peak <= 2 * (CACHE_MIN_GENERATION_BYTES + band_cost) + 2 * CACHE_MIN_GENERATION_BYTES,
        "cache of UI-sized frames grew to {peak} bytes"
    );
    assert!(peak < CACHE_GENERATION_BYTES, "far below the {CACHE_GENERATION_BYTES} byte ceiling");
}

#[test]
fn a_broken_hash_set_is_rejected_instead_of_producing_a_wrong_stream() {
    let mut compressor = BandCompressor::with_workers(0);
    let hashes = BandHashes::scan(&[0u8; 64], 4);
    assert!(compressor.compress(&[0u8; 128], &hashes).is_err());
}

#[test]
fn workers_are_joined_when_the_compressor_is_dropped() {
    let mut compressor = BandCompressor::with_workers(3);
    assert_eq!(compressor.pool.handles.len(), 3);
    let mut state = 5u64;
    let rgba = noise(&mut state, 1024 * 4 * 300);
    assert_eq!(inflate(&encode(&mut compressor, &rgba, 1024)), rgba);
    drop(compressor); // returns only after every worker thread exited
}

#[test]
fn shutdown_releases_the_owned_compressor_and_it_is_recreated_on_demand() {
    FORCED_WORKERS.with(|forced| forced.set(Some(2)));
    let mut state = 9u64;
    let rgba = flat(&mut state, 128 * 4 * 300);
    let hashes = BandHashes::scan(&rgba, 128);
    let mut zlib = BandZlib::new();
    assert!(!zlib.is_active(), "nothing is spawned before the first frame");
    assert_eq!(inflate(&zlib.compress(&rgba, &hashes).unwrap()), rgba);
    assert!(zlib.is_active());
    zlib.shutdown();
    assert!(!zlib.is_active());
    zlib.shutdown(); // idempotent
    assert_eq!(inflate(&zlib.compress(&rgba, &hashes).unwrap()), rgba);
    zlib.shutdown();
    FORCED_WORKERS.with(|forced| forced.set(None));
}

#[test]
fn two_owners_do_not_share_a_compressor() {
    let mut state = 11u64;
    let rgba = flat(&mut state, 64 * 4 * 200);
    let hashes = BandHashes::scan(&rgba, 64);
    let mut first = BandZlib::new();
    let mut second = BandZlib::new();
    assert_eq!(inflate(&first.compress(&rgba, &hashes).unwrap()), rgba);
    assert!(first.is_active());
    assert!(!second.is_active());
    assert_eq!(inflate(&second.compress(&rgba, &hashes).unwrap()), rgba);
    drop(first);
    assert!(second.is_active(), "dropping one owner leaves the other intact");
}

#[test]
fn pixels_digest_tracks_every_pixel_and_the_layout() {
    let mut state = 77u64;
    let rgba = flat(&mut state, 100 * 4 * 900);
    let base = BandHashes::scan(&rgba, 100).pixels_digest();
    assert_eq!(base, BandHashes::scan(&rgba, 100).pixels_digest());
    let mut changed = rgba.clone();
    let last = changed.len() - 1;
    changed[last] ^= 1;
    assert_ne!(base, BandHashes::scan(&changed, 100).pixels_digest());
    changed = rgba.clone();
    changed[0] ^= 1;
    assert_ne!(base, BandHashes::scan(&changed, 100).pixels_digest());
    // Same bytes read with a different row size are a different image.
    assert_ne!(base, BandHashes::scan(&rgba, 50).pixels_digest());
}

#[test]
fn parallel_scan_and_copy_match_the_serial_results_for_every_worker_count() {
    let mut state = 0xC0FF_EE11u64;
    // Larger than PARALLEL_MIN_BYTES, with a band count that does not divide evenly.
    let rgba = flat(&mut state, 1000 * 4 * 700 + 12);
    let serial = BandHashes::scan(&rgba, 1000);
    for workers in [0usize, 1, 3] {
        FORCED_WORKERS.with(|forced| forced.set(Some(workers)));
        let mut zlib = BandZlib::new();
        let parallel = zlib.scan(&rgba, 1000);
        assert_eq!(parallel.layout, serial.layout, "{workers} workers");
        assert_eq!(parallel.hashes, serial.hashes, "{workers} workers");
        assert_eq!(parallel.pixels_digest(), serial.pixels_digest());

        let mut dst = vec![0u8; rgba.len()];
        zlib.copy(&mut dst, &rgba);
        assert_eq!(dst, rgba, "{workers} workers");
        zlib.shutdown();
    }
    FORCED_WORKERS.with(|forced| forced.set(None));
}

#[test]
fn copy_hashed_equals_scan_plus_copy_across_band_boundaries_and_odd_sizes() {
    let mut state = 0xFEED_5EEDu64;
    // (width, length): several bands not dividing evenly, a length that is no pixel multiple,
    // exactly one band, one byte more than a band, and buffers below the parallel threshold.
    let band = BAND_TARGET_BYTES;
    let cases = [
        (1000u32, 1000 * 4 * 700 + 12),
        (1920, 1920 * 4 * 300),
        (333, 333 * 4 * 211 + 1),
        (64, band),
        (64, band + 1),
        (7, 3),
        (1, 0),
    ];
    for workers in [0usize, 1, 3] {
        FORCED_WORKERS.with(|forced| forced.set(Some(workers)));
        for &(width, len) in &cases {
            let rgba = flat(&mut state, len);
            let expected = BandHashes::scan(&rgba, width);
            let mut zlib = BandZlib::new();
            let mut dst = vec![0u8; len];
            let fused = zlib.copy_hashed(&mut dst, &rgba, width);
            assert_eq!(dst, rgba, "{workers} workers, {width}x{len}");
            assert_eq!(fused.layout, expected.layout, "{workers} workers, {width}x{len}");
            assert_eq!(fused.hashes, expected.hashes, "{workers} workers, {width}x{len}");
            assert_eq!(fused.pixels_digest(), expected.pixels_digest());
            zlib.shutdown();
        }
    }
    FORCED_WORKERS.with(|forced| forced.set(None));
}

#[test]
fn small_buffers_are_scanned_and_copied_without_spawning_workers() {
    FORCED_WORKERS.with(|forced| forced.set(Some(3)));
    let mut state = 3u64;
    let rgba = flat(&mut state, 64 * 4 * 64);
    let mut zlib = BandZlib::new();
    assert_eq!(zlib.scan(&rgba, 64).hashes, BandHashes::scan(&rgba, 64).hashes);
    let mut dst = vec![0u8; rgba.len()];
    zlib.copy(&mut dst, &rgba);
    assert_eq!(dst, rgba);
    assert!(!zlib.is_active(), "below the threshold the pool is never created");
    FORCED_WORKERS.with(|forced| forced.set(None));
}

#[test]
fn for_each_runs_every_item_once_and_surfaces_a_panicking_item() {
    let mut compressor = BandCompressor::with_workers(3);
    let hits: Vec<AtomicUsize> = (0..257).map(|_| AtomicUsize::new(0)).collect();
    compressor.for_each(hits.len(), &|index| {
        hits[index].fetch_add(1, Ordering::Relaxed);
    });
    assert!(hits.iter().all(|hit| hit.load(Ordering::Relaxed) == 1));

    let outcome = catch_unwind(AssertUnwindSafe(|| {
        compressor.for_each(8, &|index| {
            if index == 5 {
                panic!("item 5 fails");
            }
        });
    }));
    assert!(outcome.is_err(), "a panicking item must not be swallowed");
    // The pool survives and still completes later work.
    let done = AtomicUsize::new(0);
    compressor.for_each(16, &|_| {
        done.fetch_add(1, Ordering::Relaxed);
    });
    assert_eq!(done.load(Ordering::Relaxed), 16);
}

#[test]
fn for_each_with_wakes_no_more_helpers_than_asked_and_still_runs_every_item_once() {
    let mut compressor = BandCompressor::with_workers(3);
    for max_helpers in [0usize, 1, 2] {
        let hits: Vec<AtomicUsize> = (0..32).map(|_| AtomicUsize::new(0)).collect();
        let threads = Mutex::new(HashSet::new());
        compressor.for_each_with(hits.len(), max_helpers, &|index| {
            hits[index].fetch_add(1, Ordering::Relaxed);
            threads.lock().unwrap().insert(std::thread::current().id());
            // Long enough for every woken helper to claim an item.
            std::thread::sleep(std::time::Duration::from_micros(200));
        });
        assert!(hits.iter().all(|hit| hit.load(Ordering::Relaxed) == 1), "{max_helpers} helpers");
        let used = threads.lock().unwrap().len();
        assert!(used <= max_helpers + 1, "{used} threads ran items with {max_helpers} helpers allowed");
    }
}

#[test]
fn a_band_mixing_flat_and_incompressible_data_keeps_its_sync_flush() {
    // Regression: a band whose compressed size outgrew the first output buffer, after the
    // compressor had consumed all its input, used to come back without the sync marker, which
    // corrupts the stream from that band on. Every band must decode on its own and end in it.
    let mut state = 0x5EED_0001u64;
    let width = 1920u32;
    let len = width as usize * 4 * 1080;
    let base = flat(&mut state, len);
    let layout = BandLayout::new(len, width);
    let mut deflater = LazyDeflater::default();
    for frame in 0..60u32 {
        let mut rgba = base.clone();
        let at = (frame as usize * 31 % 60) * BAND_TARGET_BYTES;
        let stripe = noise(&mut state, BAND_TARGET_BYTES.min(len - at));
        rgba[at..at + stripe.len()].copy_from_slice(&stripe);
        for index in 0..layout.count() {
            let band = &rgba[layout.range(index)];
            let compressed = compress_band(&mut deflater, band).expect("band compresses");
            assert!(compressed.deflate.ends_with(&SYNC_MARKER), "frame {frame} band {index}");
            let mut decoded = Vec::new();
            flate2::read::DeflateDecoder::new(&compressed.deflate[..])
                .read_to_end(&mut decoded)
                .expect("band is valid raw deflate");
            assert!(decoded == band, "frame {frame} band {index}: decoded {} of {} bytes", decoded.len(), band.len());
        }
    }
}
