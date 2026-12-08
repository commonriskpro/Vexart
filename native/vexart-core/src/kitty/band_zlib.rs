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
//   `CACHE_GENERATION_BYTES`: total memory is bounded by twice that budget.

#[cfg(test)]
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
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

/// Byte budget of one cache generation (compressed bytes).
const CACHE_GENERATION_BYTES: usize = 8 * 1024 * 1024;

/// Upper bound on spawned workers; the calling thread also compresses.
const MAX_WORKERS: usize = 3;

/// Smallest buffer worth handing to the worker threads for hashing or copying: below
/// this the wake-up latency of a parked thread costs more than the serial pass.
const PARALLEL_MIN_BYTES: usize = 1024 * 1024;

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
struct LazyDeflater(Option<Compress>);

impl LazyDeflater {
    fn get(&mut self) -> &mut Compress {
        self.0.get_or_insert_with(new_deflater)
    }
}

fn compress_band(deflater: &mut Compress, band: &[u8]) -> io::Result<Band> {
    deflater.reset();
    let mut out = Vec::with_capacity(band.len() / 4 + 256);
    loop {
        if out.capacity() == out.len() {
            out.reserve(band.len() / 4 + 256);
        }
        let consumed = deflater.total_in() as usize;
        deflater
            .compress_vec(&band[consumed..], &mut out, FlushCompress::Sync)
            .map_err(io::Error::other)?;
        // A sync flush is complete once all input is consumed and the output
        // buffer was not the limiting factor.
        if deflater.total_in() as usize >= band.len() && out.len() < out.capacity() {
            break;
        }
    }
    out.shrink_to_fit();
    let mut adler = adler2::Adler32::new();
    adler.write_slice(band);
    Ok(Band {
        deflate: out,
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
            let result = catch_unwind(AssertUnwindSafe(|| compress_band(deflater.get(), band)))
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
}

impl BandCache {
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
        if self.current_bytes + cost > CACHE_GENERATION_BYTES && !self.current.is_empty() {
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
        self.pool.dispatch(&job, count - 1);
        job.work(&mut self.deflater);
        job.wait();
        if job.panicked.load(Ordering::Relaxed) {
            std::panic::resume_unwind(Box::new("a parallel work item panicked"));
        }
    }

    /// Compress `rgba` (whose band hashes are `hashes`) into one zlib stream.
    pub(crate) fn compress(&mut self, rgba: &[u8], hashes: &BandHashes) -> io::Result<Vec<u8>> {
        let layout = hashes.layout;
        if layout.len != rgba.len() {
            return Err(io::Error::other("band hashes do not describe this frame"));
        }
        let count = layout.count();
        let keys: Vec<BandKey> = (0..count)
            .map(|index| (hashes.hashes[index], layout.range(index).len()))
            .collect();

        // Resolve cached bands; collect one job per distinct missing content.
        let mut resolved: HashMap<BandKey, Arc<Band>> = HashMap::with_capacity(count);
        let mut missing: Vec<usize> = Vec::new();
        let mut queued: HashSet<BandKey> = HashSet::new();
        for (index, key) in keys.iter().enumerate() {
            if resolved.contains_key(key) {
                continue;
            }
            match self.cache.get(*key) {
                Some(band) => {
                    resolved.insert(*key, band);
                }
                None => {
                    // One job per distinct content; repeats reuse its result.
                    if queued.insert(*key) {
                        missing.push(index);
                    }
                }
            }
        }

        #[cfg(test)]
        {
            self.last_compressed_bands = missing.len();
        }
        if !missing.is_empty() {
            let computed = self.compress_missing(rgba, layout, &missing)?;
            for (index, band) in missing.iter().zip(computed) {
                let band = Arc::new(band);
                self.cache.insert(keys[*index], Arc::clone(&band));
                resolved.insert(keys[*index], band);
            }
        }

        let total: usize = keys.iter().map(|key| resolved[key].deflate.len()).sum();
        let mut out = Vec::with_capacity(total + 12);
        out.extend_from_slice(&ZLIB_HEADER);
        let mut adler = 1u32;
        for (index, key) in keys.iter().enumerate() {
            let band = &resolved[key];
            out.extend_from_slice(&band.deflate);
            adler = if index == 0 {
                band.adler
            } else {
                adler_combine(adler, band.adler, key.1)
            };
        }
        out.extend_from_slice(&FINAL_EMPTY_BLOCK);
        out.extend_from_slice(&adler.to_be_bytes());
        Ok(out)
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

    /// Compress, creating the compressor on first use.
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
        self.compressor().for_each(chunks, &|index| {
            let start = index * COPY_CHUNK_BYTES;
            let end = (start + COPY_CHUNK_BYTES).min(src.len());
            // SAFETY: chunks are disjoint ranges of `dst`, which `for_each` keeps
            // exclusively borrowed (through `dst`) until every chunk has been copied.
            unsafe {
                std::ptr::copy_nonoverlapping(src.as_ptr().add(start), (base as *mut u8).add(start), end - start);
            }
        });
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
