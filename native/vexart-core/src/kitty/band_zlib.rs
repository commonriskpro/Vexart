// native/vexart-core/src/kitty/band_zlib.rs
// Banded, parallel, cached zlib stream for the `direct` transport.
//
// The frame is cut into row-aligned bands. Each band is compressed on its own
// as raw deflate ending in a sync flush (byte aligned, no back-references
// across bands). A single valid zlib stream is the concatenation
//
//   78 01 | band 0 | band 1 | ... | band n-1 | 03 00 | adler32 (big endian)
//
// where `03 00` is a final empty fixed-Huffman block and the adler32 is the
// per-band checksums folded with `adler_combine`. Any zlib decoder (the
// terminal's included) reads it as one ordinary stream whose output is exactly
// the input bytes.
//
// Because a band's compressed bytes depend only on the band's bytes, they are
// cached by `(xxh3(band), band length)`. The same band hashes feed the frame
// digest used for dedup (`frame_cache::payload_hash_banded`), so a frame is
// scanned once for both purposes.
//
// Ownership:
// * `BandCompressor` owns a persistent worker pool and the band cache. It is
//   created lazily by the owning `BandZlib` (one per `Transport`) and destroyed by
//   `BandZlib::shutdown()` or when the owner drops. Destruction closes every
//   worker's job channel and joins the workers.
// * The cache keeps two generations (`current`, `previous`), each capped at
//   generation byte budget: total memory is bounded by twice that budget. The budget follows
//   the frame: twice the last frame's compressed size, between `CACHE_MIN_GENERATION_BYTES` and
//   `CACHE_GENERATION_BYTES`, so a UI whose frames compress to a few hundred KB holds about
//   4 MB of bands, not the 16 MB ceiling.

#[cfg(test)]
use std::cell::Cell;
use std::collections::HashMap;
use std::io;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

use flate2::{Compress, Compression, FlushCompress};
use xxhash_rust::xxh3::xxh3_64;

/// Target size of one band in bytes. Bands are whole rows, so the real size is
/// `rows_per_band * rowbytes` (at least one row). Large enough to amortize the
/// compressor reset and the sync-flush overhead, small enough that a localized
/// change invalidates a small part of the frame and that a 1080p frame yields
/// enough bands to spread over the workers.
const BAND_TARGET_BYTES: usize = 128 * 1024;

/// Largest byte budget of one cache generation (compressed bytes).
const CACHE_GENERATION_BYTES: usize = 8 * 1024 * 1024;

/// Smallest byte budget of one cache generation. A UI frame compresses to a few hundred KB,
/// but animations revisit band contents over many frames (a pulsing colour, a cycling
/// spinner), so a frame-sized budget would miss them. Measured on the 1080p animated
/// dashboard (direct transport, present p50 / footprint after 600 frames): 1 MiB 2.23 ms /
/// 45 MB, 2 MiB 1.74 ms / 46 MB, 4 MiB 1.76 ms / 51 MB, 8 MiB (the previous fixed budget)
/// 1.77 ms / 57 MB.
const CACHE_MIN_GENERATION_BYTES: usize = 2 * 1024 * 1024;

/// Upper bound on spawned workers; the calling thread also compresses.
const MAX_WORKERS: usize = 3;

/// Smallest buffer worth handing to the worker threads for hashing or copying: below
/// this the wake-up latency of a parked thread costs more than the serial pass.
const PARALLEL_MIN_BYTES: usize = 1024 * 1024;

/// Pool threads that help the caller with a copy into a freshly created SHM segment. The
/// copy is bound by first-touch page faults (one per 16 KiB page, about 500 per 1080p
/// frame), and the kernel serializes those on the segment's one VM object: a second thread
/// still shortens the copy, the third and fourth only spin on the lock. Measured on the
/// 1080p dashboard (8-core Apple silicon, 1500 frames, SHM present): with the caller and
/// three helpers the copy took 0.52 ms and the process 2.5 ms of CPU per frame (1.8 ms of
/// it system time); with one helper 0.60 ms and 1.7 ms (1.1 ms system); serially 0.82 ms
/// and 1.4 ms. One helper keeps nearly all the latency gain for little of the CPU.
const COPY_HELPERS: usize = 1;

/// Granularity of a parallel copy.
const COPY_CHUNK_BYTES: usize = 512 * 1024;

/// `78 01`: deflate, 32 KiB window, fastest-level hint, valid FCHECK.
const ZLIB_HEADER: [u8; 2] = [0x78, 0x01];
/// Final empty fixed-Huffman block: BFINAL=1, BTYPE=01, end-of-block.
const FINAL_EMPTY_BLOCK: [u8; 2] = [0x03, 0x00];

// ─── Band geometry and hashes ──────────────────────────────────────────────

/// How a pixel buffer is cut into bands. A pure function of the buffer length
/// and the row size, so equal inputs always produce equal bands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BandLayout {
    len: usize,
    band_bytes: usize,
}

impl BandLayout {
    pub(crate) fn new(len: usize, width: u32) -> Self {
        let rowbytes = (width as usize).saturating_mul(4).max(1);
        let rows = (BAND_TARGET_BYTES / rowbytes).max(1);
        Self {
            len,
            band_bytes: rows.saturating_mul(rowbytes),
        }
    }

    pub(crate) fn count(&self) -> usize {
        self.len.div_ceil(self.band_bytes)
    }

    fn range(&self, index: usize) -> std::ops::Range<usize> {
        let start = index * self.band_bytes;
        start..(start + self.band_bytes).min(self.len)
    }
}

/// xxh3 of every band of one frame, computed once per output attempt.
pub(crate) struct BandHashes {
    layout: BandLayout,
    hashes: Vec<u64>,
}

impl BandHashes {
    pub(crate) fn scan(rgba: &[u8], width: u32) -> Self {
        #[cfg(test)]
        crate::kitty::transport::RGBA_HASH_SCANS.with(|scans| scans.set(scans.get().saturating_add(1)));
        let layout = BandLayout::new(rgba.len(), width);
        let hashes = (0..layout.count())
            .map(|index| xxh3_64(&rgba[layout.range(index)]))
            .collect();
        Self { layout, hashes }
    }

    /// One digest of the whole pixel buffer: layout plus every band hash.
    pub(crate) fn pixels_digest(&self) -> u64 {
        let mut record = Vec::with_capacity(16 + self.hashes.len() * 8);
        record.extend_from_slice(&(self.layout.len as u64).to_le_bytes());
        record.extend_from_slice(&(self.layout.band_bytes as u64).to_le_bytes());
        for hash in &self.hashes {
            record.extend_from_slice(&hash.to_le_bytes());
        }
        xxh3_64(&record)
    }
}

// ─── adler32 ───────────────────────────────────────────────────────────────

/// adler32 of `a ++ b` from `adler32(a)`, `adler32(b)` and `len(b)` (zlib's
/// `adler32_combine`).
fn adler_combine(adler1: u32, adler2: u32, len2: usize) -> u32 {
    const BASE: u32 = 65521;
    let rem = (len2 % BASE as usize) as u32;
    let mut sum1 = adler1 & 0xffff;
    let mut sum2 = (rem * sum1) % BASE;
    sum1 += (adler2 & 0xffff) + BASE - 1;
    sum2 += ((adler1 >> 16) & 0xffff) + ((adler2 >> 16) & 0xffff) + BASE - rem;
    if sum1 >= BASE {
        sum1 -= BASE;
    }
    if sum1 >= BASE {
        sum1 -= BASE;
    }
    if sum2 >= BASE << 1 {
        sum2 -= BASE << 1;
    }
    if sum2 >= BASE {
        sum2 -= BASE;
    }
    sum1 | (sum2 << 16)
}

// ─── One band ──────────────────────────────────────────────────────────────

/// A compressed band: raw deflate ending in a sync flush, plus the adler32 of
/// the band's uncompressed bytes.
struct Band {
    deflate: Vec<u8>,
    adler: u32,
}

impl Band {
    fn cost(&self) -> usize {
        self.deflate.len() + std::mem::size_of::<Self>()
    }
}

fn new_deflater() -> Compress {
    Compress::new(Compression::fast(), false)
}

/// A worker's (or the caller's) deflate state, created by the first band it
/// compresses: threads that only ever run `for_each` jobs never allocate one.
#[derive(Default)]
struct LazyDeflater {
    deflate: Option<Compress>,
    /// Output buffer every band compresses into before its exact-size copy is made, so a
    /// band costs one allocation of its real compressed size.
    scratch: Vec<u8>,
}

/// The empty stored block (`00 00 ff ff`) that ends every sync flush.
const SYNC_MARKER: [u8; 4] = [0x00, 0x00, 0xff, 0xff];

fn compress_band(state: &mut LazyDeflater, band: &[u8]) -> io::Result<Band> {
    let deflater = state.deflate.get_or_insert_with(new_deflater);
    deflater.reset();
    // Room for any outcome: deflate never expands data by more than 5 bytes per 64 KiB stored
    // block, and the flush adds one empty block. Sized so, one call consumes the whole band and
    // flushes it. (With a smaller buffer the compressor can fill it, and a later call that
    // completes the pending output returns *before* writing the flush marker; stopping there
    // leaves the band without it and the stream undecodable from that band on.)
    let out = &mut state.scratch;
    out.clear();
    out.reserve(band.len() + band.len() / 16 + 128);
    deflater
        .compress_vec(band, out, FlushCompress::Sync)
        .map_err(io::Error::other)?;
    // Whatever the compressor did, a band that does not hold all its input and end in the
    // flush marker must never be cached or sent: report it so the frame falls back to raw.
    if deflater.total_in() as usize != band.len() || !out.ends_with(&SYNC_MARKER) {
        return Err(io::Error::other("band deflate did not complete its sync flush"));
    }
    let mut adler = adler2::Adler32::new();
    adler.write_slice(band);
    Ok(Band {
        deflate: out.clone(),
        adler: adler.checksum(),
    })
}

// ─── Worker pool ───────────────────────────────────────────────────────────

/// A job every pool thread (the caller included) pulls work items from until none are left.
trait Work: Send + Sync {
    fn work(&self, deflater: &mut LazyDeflater);
}

/// One frame's missing bands, shared between the caller and the workers.
struct Batch {
    base: *const u8,
    layout: BandLayout,
    /// Band indices to compress (distinct contents).
    indices: Vec<usize>,
    next: AtomicUsize,
    results: Vec<Mutex<Option<io::Result<Band>>>>,
    finished: Mutex<usize>,
    all_finished: Condvar,
}

// SAFETY: `base` points into the frame's pixel slice, which `BandCompressor::
// compress` keeps alive and unmodified until `finished == indices.len()`. Every
// dereference of `base` happens for an index claimed through `next` and is
// followed by a `finished` increment, so no worker reads it after that point;
// workers that merely still hold the `Arc<Batch>` only touch atomics.
unsafe impl Send for Batch {}
unsafe impl Sync for Batch {}

impl Work for Batch {
    /// Claim and compress bands until none are left.
    fn work(&self, deflater: &mut LazyDeflater) {
        loop {
            let slot = self.next.fetch_add(1, Ordering::Relaxed);
            if slot >= self.indices.len() {
                return;
            }
            let range = self.layout.range(self.indices[slot]);
            // SAFETY: see the `Send`/`Sync` impl; `slot` was claimed above.
            let band = unsafe { std::slice::from_raw_parts(self.base.add(range.start), range.len()) };
            // A panicking worker must still release the caller's wait; the
            // panic surfaces as a failed band, which the caller reports.
            let result = catch_unwind(AssertUnwindSafe(|| compress_band(deflater, band)))
                .unwrap_or_else(|_| Err(io::Error::other("band compression panicked")));
            *self.results[slot].lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
            let mut finished = self.finished.lock().unwrap_or_else(|e| e.into_inner());
            *finished += 1;
            if *finished == self.indices.len() {
                self.all_finished.notify_all();
            }
        }
    }

}

impl Batch {
    fn wait(&self) {
        let mut finished = self.finished.lock().unwrap_or_else(|e| e.into_inner());
        while *finished < self.indices.len() {
            finished = self
                .all_finished
                .wait(finished)
                .unwrap_or_else(|e| e.into_inner());
        }
    }
}

/// `f(0..count)` spread over the pool threads. The caller waits for every item
/// before `for_each` returns, which is what keeps the borrowed closure alive.
struct ForEach {
    /// Lifetime-erased borrow of the caller's closure, valid until `finished == count`.
    f: *const (dyn Fn(usize) + Sync),
    count: usize,
    next: AtomicUsize,
    finished: Mutex<usize>,
    all_finished: Condvar,
    panicked: AtomicBool,
}

// SAFETY: `f` is only dereferenced for an item claimed through `next`, and every such
// call is followed by a `finished` increment that `for_each` waits for before it
// returns and drops the closure; threads that merely still hold the `Arc<ForEach>`
// afterwards only touch atomics. The closure is `Sync`, so shared calls are sound.
unsafe impl Send for ForEach {}
unsafe impl Sync for ForEach {}

impl Work for ForEach {
    fn work(&self, _deflater: &mut LazyDeflater) {
        loop {
            let item = self.next.fetch_add(1, Ordering::Relaxed);
            if item >= self.count {
                return;
            }
            // SAFETY: see the `Send`/`Sync` impl; `item` was claimed above.
            let f = unsafe { &*self.f };
            if catch_unwind(AssertUnwindSafe(|| f(item))).is_err() {
                self.panicked.store(true, Ordering::Relaxed);
            }
            let mut finished = self.finished.lock().unwrap_or_else(|e| e.into_inner());
            *finished += 1;
            if *finished == self.count {
                self.all_finished.notify_all();
            }
        }
    }
}

impl ForEach {
    fn wait(&self) {
        let mut finished = self.finished.lock().unwrap_or_else(|e| e.into_inner());
        while *finished < self.count {
            finished = self
                .all_finished
                .wait(finished)
                .unwrap_or_else(|e| e.into_inner());
        }
    }
}

/// Persistent compression workers. Created with the compressor, joined on drop.
struct WorkerPool {
    senders: Vec<Sender<Arc<dyn Work>>>,
    handles: Vec<JoinHandle<()>>,
}

impl WorkerPool {
    fn new(workers: usize) -> Self {
        let mut senders = Vec::new();
        let mut handles = Vec::new();
        for index in 0..workers {
            let (sender, receiver) = channel::<Arc<dyn Work>>();
            let spawned = std::thread::Builder::new()
                .name(format!("vexart-zlib-{index}"))
                .spawn(move || {
                    let mut deflater = LazyDeflater::default();
                    while let Ok(job) = receiver.recv() {
                        job.work(&mut deflater);
                    }
                });
            // Fewer workers only means less parallelism: the caller compresses too.
            if let Ok(handle) = spawned {
                senders.push(sender);
                handles.push(handle);
            }
        }
        Self { senders, handles }
    }

    fn dispatch<J: Work + 'static>(&self, job: &Arc<J>, workers: usize) {
        for sender in self.senders.iter().take(workers) {
            // A closed channel means the worker died; the caller still finishes the job.
            let _ = sender.send(Arc::clone(job) as Arc<dyn Work>);
        }
    }
}

impl Drop for WorkerPool {
    fn drop(&mut self) {
        // Closing the channels ends each worker's receive loop.
        self.senders.clear();
        for handle in self.handles.drain(..) {
            let _ = handle.join();
        }
    }
}

// ─── Band cache ────────────────────────────────────────────────────────────

type BandKey = (u64, usize);

/// Two-generation cache of compressed bands keyed by content.
#[derive(Default)]
struct BandCache {
    current: HashMap<BandKey, Arc<Band>>,
    current_bytes: usize,
    previous: HashMap<BandKey, Arc<Band>>,
    /// Byte budget of one generation (0 until the first frame sizes it).
    generation_bytes: usize,
}

impl BandCache {
    /// Size the generations for frames that compress to `frame_bytes`. A generation then
    /// holds about two frames of bands, so what a frame shares with the previous one (and
    /// with the one before) stays cached while stale content ages out within a few frames.
    fn fit_to_frame(&mut self, frame_bytes: usize) {
        self.generation_bytes = frame_bytes
            .saturating_mul(2)
            .clamp(CACHE_MIN_GENERATION_BYTES, CACHE_GENERATION_BYTES);
    }

    fn get(&mut self, key: BandKey) -> Option<Arc<Band>> {
        if let Some(band) = self.current.get(&key) {
            return Some(Arc::clone(band));
        }
        let band = self.previous.get(&key).map(Arc::clone)?;
        self.insert(key, Arc::clone(&band));
        Some(band)
    }

    fn insert(&mut self, key: BandKey, band: Arc<Band>) {
        let cost = band.cost();
        if self.current_bytes + cost > self.generation_bytes.max(CACHE_MIN_GENERATION_BYTES) && !self.current.is_empty() {
            self.previous = std::mem::take(&mut self.current);
            self.current_bytes = 0;
        }
        if self.current.insert(key, band).is_none() {
            self.current_bytes += cost;
        }
    }

    #[cfg(test)]
    fn total_bytes(&self) -> usize {
        self.current.values().chain(self.previous.values()).map(|band| band.cost()).sum()
    }
}

/// One frame's zlib stream as the cached bands it is made of: header, every band, the
/// closing empty block and the combined adler32.
pub(crate) struct BandStream {
    bands: Vec<Arc<Band>>,
    tail: [u8; 6],
    len: usize,
}

impl BandStream {
    /// Bytes of the whole zlib stream.
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// The stream, in order, as slices.
    pub(crate) fn pieces(&self) -> impl Iterator<Item = &[u8]> {
        std::iter::once(&ZLIB_HEADER[..])
            .chain(self.bands.iter().map(|band| &band.deflate[..]))
            .chain(std::iter::once(&self.tail[..]))
    }
}

// ─── Compressor ────────────────────────────────────────────────────────────

pub(crate) struct BandCompressor {
    pool: WorkerPool,
    deflater: LazyDeflater,
    cache: BandCache,
    #[cfg(test)]
    pub(crate) last_compressed_bands: usize,
}

impl BandCompressor {
    pub(crate) fn new() -> Self {
        let workers = std::thread::available_parallelism()
            .map(|n| n.get().saturating_sub(1))
            .unwrap_or(0)
            .min(MAX_WORKERS);
        Self::with_workers(workers)
    }

    pub(crate) fn with_workers(workers: usize) -> Self {
        Self {
            pool: WorkerPool::new(workers),
            deflater: LazyDeflater::default(),
            cache: BandCache::default(),
            #[cfg(test)]
            last_compressed_bands: 0,
        }
    }

    /// Run `f(0..count)` on the pool threads and the caller, returning when every call
    /// has finished. Without workers (a single core, or no thread could be spawned) the
    /// caller runs them all.
    pub(crate) fn for_each(&mut self, count: usize, f: &(dyn Fn(usize) + Sync)) {
        self.for_each_with(count, usize::MAX, f);
    }

    /// `for_each` waking at most `max_helpers` pool threads: the caller and those helpers
    /// share the items.
    pub(crate) fn for_each_with(&mut self, count: usize, max_helpers: usize, f: &(dyn Fn(usize) + Sync)) {
        if count == 0 {
            return;
        }
        if count == 1 || self.pool.senders.is_empty() {
            (0..count).for_each(f);
            return;
        }
        // SAFETY: only the lifetime is erased. `wait` below returns once every claimed
        // item has finished, and no item is claimed after that, so `f` outlives each use.
        let erased: *const (dyn Fn(usize) + Sync) = unsafe {
            std::mem::transmute::<&(dyn Fn(usize) + Sync), &'static (dyn Fn(usize) + Sync)>(f)
        };
        let job = Arc::new(ForEach {
            f: erased,
            count,
            next: AtomicUsize::new(0),
            finished: Mutex::new(0),
            all_finished: Condvar::new(),
            panicked: AtomicBool::new(false),
        });
        // The caller takes a share of the work, so wake at most `count - 1` workers.
        self.pool.dispatch(&job, (count - 1).min(max_helpers));
        job.work(&mut self.deflater);
        job.wait();
        if job.panicked.load(Ordering::Relaxed) {
            std::panic::resume_unwind(Box::new("a parallel work item panicked"));
        }
    }

    /// Compress `rgba` (whose band hashes are `hashes`) into one zlib stream.
    #[cfg(test)]
    pub(crate) fn compress(&mut self, rgba: &[u8], hashes: &BandHashes) -> io::Result<Vec<u8>> {
        let stream = self.resolve(rgba, hashes)?;
        let mut out = Vec::with_capacity(stream.len());
        stream.pieces().for_each(|piece| out.extend_from_slice(piece));
        Ok(out)
    }

    /// Compress the bands of `rgba` that are not cached and return the frame's zlib stream as
    /// its pieces, without concatenating them: the caller streams the pieces on, so the
    /// compressed frame never exists as one buffer.
    pub(crate) fn resolve(&mut self, rgba: &[u8], hashes: &BandHashes) -> io::Result<BandStream> {
        let layout = hashes.layout;
        if layout.len != rgba.len() {
            return Err(io::Error::other("band hashes do not describe this frame"));
        }
        let count = layout.count();
        let keys: Vec<BandKey> = (0..count)
            .map(|index| (hashes.hashes[index], layout.range(index).len()))
            .collect();

        // Resolve cached bands; collect one job per distinct missing content. A band whose
        // content already appeared earlier in the frame reuses that band.
        let mut bands: Vec<Option<Arc<Band>>> = vec![None; count];
        let mut first_seen: HashMap<BandKey, usize> = HashMap::with_capacity(count);
        let mut repeats: Vec<(usize, usize)> = Vec::new();
        let mut missing: Vec<usize> = Vec::new();
        for (index, key) in keys.iter().enumerate() {
            if let Some(&first) = first_seen.get(key) {
                repeats.push((index, first));
                continue;
            }
            first_seen.insert(*key, index);
            match self.cache.get(*key) {
                Some(band) => bands[index] = Some(band),
                None => missing.push(index),
            }
        }

        #[cfg(test)]
        {
            self.last_compressed_bands = missing.len();
        }
        let computed = if missing.is_empty() {
            Vec::new()
        } else {
            self.compress_missing(rgba, layout, &missing)?
        };
        // The cache keeps about two frames' worth of bands: size it before inserting.
        let frame_bytes = bands.iter().flatten().map(|band| band.deflate.len()).sum::<usize>()
            + computed.iter().map(|band| band.deflate.len()).sum::<usize>();
        self.cache.fit_to_frame(frame_bytes);
        for (index, band) in missing.iter().zip(computed) {
            let band = Arc::new(band);
            self.cache.insert(keys[*index], Arc::clone(&band));
            bands[*index] = Some(band);
        }
        for (index, first) in repeats {
            bands[index] = bands[first].clone();
        }
        let bands: Vec<Arc<Band>> = bands
            .into_iter()
            .map(|band| band.ok_or_else(|| io::Error::other("band was never resolved")))
            .collect::<io::Result<_>>()?;

        let mut adler = 1u32;
        let mut len = ZLIB_HEADER.len() + FINAL_EMPTY_BLOCK.len() + 4;
        for (index, (band, key)) in bands.iter().zip(&keys).enumerate() {
            len += band.deflate.len();
            adler = if index == 0 {
                band.adler
            } else {
                adler_combine(adler, band.adler, key.1)
            };
        }
        let mut tail = [0u8; 6];
        tail[..2].copy_from_slice(&FINAL_EMPTY_BLOCK);
        tail[2..].copy_from_slice(&adler.to_be_bytes());
        Ok(BandStream { bands, tail, len })
    }

    fn compress_missing(
        &mut self,
        rgba: &[u8],
        layout: BandLayout,
        missing: &[usize],
    ) -> io::Result<Vec<Band>> {
        let batch = Arc::new(Batch {
            base: rgba.as_ptr(),
            layout,
            indices: missing.to_vec(),
            next: AtomicUsize::new(0),
            results: missing.iter().map(|_| Mutex::new(None)).collect(),
            finished: Mutex::new(0),
            all_finished: Condvar::new(),
        });
        // The caller takes a share of the work, so wake at most `jobs - 1` workers.
        self.pool.dispatch(&batch, missing.len().saturating_sub(1));
        batch.work(&mut self.deflater);
        // `rgba` must outlive every claimed band: wait for all of them.
        batch.wait();
        batch
            .results
            .iter()
            .map(|slot| {
                slot.lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .take()
                    .unwrap_or_else(|| Err(io::Error::other("band was never compressed")))
            })
            .collect()
    }
}

#[cfg(test)]
thread_local! {
    // Test-only: force a worker count for the next lazily created compressor.
    static FORCED_WORKERS: Cell<Option<usize>> = const { Cell::new(None) };
}

/// Owner of the (lazily created) banded compressor: its worker pool and band
/// cache live exactly as long as the `Transport` that holds this value.
///
/// Created empty; the first `compress` spawns the pool. `shutdown` joins the
/// workers and frees the cache, and is safe to call twice; dropping does the
/// same, so acquire and release stay symmetric on every exit path.
#[derive(Default)]
pub(crate) struct BandZlib {
    compressor: Option<BandCompressor>,
}

impl BandZlib {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Compress the frame's bands (creating the compressor on first use) and return its
    /// stream as pieces.
    pub(crate) fn resolve(&mut self, rgba: &[u8], hashes: &BandHashes) -> io::Result<BandStream> {
        self.compressor().resolve(rgba, hashes)
    }

    /// Compress into one buffer, creating the compressor on first use.
    #[cfg(test)]
    pub(crate) fn compress(&mut self, rgba: &[u8], hashes: &BandHashes) -> io::Result<Vec<u8>> {
        self.compressor().compress(rgba, hashes)
    }

    fn compressor(&mut self) -> &mut BandCompressor {
        self.compressor.get_or_insert_with(|| {
            #[cfg(test)]
            if let Some(workers) = FORCED_WORKERS.with(|forced| forced.get()) {
                return BandCompressor::with_workers(workers);
            }
            BandCompressor::new()
        })
    }

    /// `BandHashes::scan` with the bands hashed on the worker threads. The result is
    /// identical to the serial scan; frames too small to repay the hand-off are scanned
    /// serially.
    pub(crate) fn scan(&mut self, rgba: &[u8], width: u32) -> BandHashes {
        if rgba.len() < PARALLEL_MIN_BYTES {
            return BandHashes::scan(rgba, width);
        }
        #[cfg(test)]
        crate::kitty::transport::RGBA_HASH_SCANS.with(|scans| scans.set(scans.get().saturating_add(1)));
        let layout = BandLayout::new(rgba.len(), width);
        let hashes: Vec<AtomicU64> = (0..layout.count()).map(|_| AtomicU64::new(0)).collect();
        self.compressor().for_each(hashes.len(), &|index| {
            hashes[index].store(xxh3_64(&rgba[layout.range(index)]), Ordering::Relaxed);
        });
        BandHashes {
            layout,
            hashes: hashes.into_iter().map(AtomicU64::into_inner).collect(),
        }
    }

    /// `dst.copy_from_slice(src)` with the copy split over the worker threads: a copy into
    /// freshly mapped pages is bound by page faults and memory bandwidth, both of which
    /// scale across cores.
    pub(crate) fn copy(&mut self, dst: &mut [u8], src: &[u8]) {
        assert_eq!(dst.len(), src.len(), "parallel copy needs equal lengths");
        if src.len() < PARALLEL_MIN_BYTES {
            dst.copy_from_slice(src);
            return;
        }
        let base = dst.as_mut_ptr() as usize;
        let chunks = src.len().div_ceil(COPY_CHUNK_BYTES);
        self.compressor().for_each_with(chunks, COPY_HELPERS, &|index| {
            let start = index * COPY_CHUNK_BYTES;
            let end = (start + COPY_CHUNK_BYTES).min(src.len());
            // SAFETY: chunks are disjoint ranges of `dst`, which `for_each` keeps
            // exclusively borrowed (through `dst`) until every chunk has been copied.
            unsafe {
                std::ptr::copy_nonoverlapping(src.as_ptr().add(start), (base as *mut u8).add(start), end - start);
            }
        });
    }

    /// `copy` that also hashes every band of `src`, in the same pass: each band is hashed
    /// and then copied while it is still in cache. The hashes equal `scan(src, width)`.
    pub(crate) fn copy_hashed(&mut self, dst: &mut [u8], src: &[u8], width: u32) -> BandHashes {
        assert_eq!(dst.len(), src.len(), "parallel copy needs equal lengths");
        #[cfg(test)]
        crate::kitty::transport::RGBA_HASH_SCANS.with(|scans| scans.set(scans.get().saturating_add(1)));
        let layout = BandLayout::new(src.len(), width);
        let hashes: Vec<AtomicU64> = (0..layout.count()).map(|_| AtomicU64::new(0)).collect();
        let base = dst.as_mut_ptr() as usize;
        let band = |index: usize| {
            let range = layout.range(index);
            hashes[index].store(xxh3_64(&src[range.clone()]), Ordering::Relaxed);
            // SAFETY: bands are disjoint ranges of `dst`, which stays exclusively borrowed
            // until every band has been copied.
            unsafe {
                std::ptr::copy_nonoverlapping(src.as_ptr().add(range.start), (base as *mut u8).add(range.start), range.len());
            }
        };
        if src.len() < PARALLEL_MIN_BYTES {
            (0..layout.count()).for_each(band);
        } else {
            self.compressor().for_each_with(layout.count(), COPY_HELPERS, &band);
        }
        BandHashes {
            layout,
            hashes: hashes.into_iter().map(AtomicU64::into_inner).collect(),
        }
    }

    /// Join the workers and free the band cache.
    pub(crate) fn shutdown(&mut self) {
        drop(self.compressor.take());
    }

    #[cfg(test)]
    fn is_active(&self) -> bool {
        self.compressor.is_some()
    }
}

#[cfg(test)]
#[path = "band_zlib_tests.rs"]
mod tests;
