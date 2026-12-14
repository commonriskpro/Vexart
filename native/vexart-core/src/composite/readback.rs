// native/vexart-core/src/composite/readback.rs
// Real GPU→CPU buffer transfer using compute unpremultiply shader + wgpu map_async.
// Phase 2b Slice 1, task 1.4. Per design decision "Readback uses blocking map_async + pollster".

use crate::composite::damage::PixelRect;
use crate::paint::recorder::FrameRecorder;
use crate::paint::PaintContext;

/// Straight-alpha normalization reference helper for unit test verification.
#[cfg(test)]
#[inline]
fn unpremultiply(pixels: &mut [u8]) {
    for pixel in pixels.chunks_exact_mut(4) {
        let alpha = u32::from(pixel[3]);
        if alpha == 255 {
            continue;
        }
        for channel in &mut pixel[..3] {
            *channel = if alpha == 0 { 0 } else {
                ((u32::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8
            };
        }
    }
}

/// How the packed straight-alpha bytes of a full-target readback reach the CPU.
///
/// Decided once, when the device is created (`WgpuContext::new`), and carried by
/// `WgpuContext::readback_path`; every target that allocates readback buffers does
/// so for that path and never switches.
///
/// * `Staged`: the compute pass writes a `STORAGE | COPY_SRC` buffer, a
///   `copy_buffer_to_buffer` moves it into a ping-pong `MAP_READ | COPY_DST`
///   staging buffer, and that staging buffer is mapped. Works on every adapter.
/// * `Mappable`: needs `Features::MAPPABLE_PRIMARY_BUFFERS`. The compute pass
///   writes a `STORAGE | MAP_READ` buffer that is mapped directly; no staging
///   buffers exist and the copy is skipped. The shader is identical.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReadbackPath {
    Staged,
    Mappable,
}

impl ReadbackPath {
    /// The path to use on an adapter exposing `adapter_features`.
    pub(crate) fn for_features(adapter_features: wgpu::Features) -> Self {
        if adapter_features.contains(wgpu::Features::MAPPABLE_PRIMARY_BUFFERS) {
            Self::Mappable
        } else {
            Self::Staged
        }
    }

    /// Device features this path needs at device creation.
    pub(crate) fn required_features(self) -> wgpu::Features {
        match self {
            Self::Staged => wgpu::Features::empty(),
            Self::Mappable => wgpu::Features::MAPPABLE_PRIMARY_BUFFERS,
        }
    }

    /// Usage of the buffer the compute pass writes into.
    pub(crate) fn storage_usage(self) -> wgpu::BufferUsages {
        match self {
            Self::Staged => wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            Self::Mappable => wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::MAP_READ,
        }
    }

    /// The buffer that gets mapped: the staging buffer when staged, the storage
    /// buffer itself when mappable (`staging` is unused then and may be absent).
    pub(crate) fn mapped_buffer<'a>(
        self,
        storage: &'a wgpu::Buffer,
        staging: Option<&'a wgpu::Buffer>,
    ) -> Option<&'a wgpu::Buffer> {
        match self {
            Self::Staged => staging,
            Self::Mappable => Some(storage),
        }
    }
}

/// Full-target GPU→CPU readback.
///
/// Dispatches the compute unpremultiply+pack shader, copies the tightly packed
/// storage buffer to `mapped_buffer` via copy_buffer_to_buffer (`Staged`) or writes
/// into it directly (`Mappable`, where `mapped_buffer` is the storage buffer), maps
/// it, and copies straight-alpha RGBA bytes directly into `dst`.
///
/// Returns the number of bytes written to `dst`, or 0 on failure.
///
/// # Safety
/// `dst` must be valid for `dst_cap` bytes.
#[cfg(test)]
pub(crate) fn readback_full(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    pipeline: &wgpu::ComputePipeline,
    bind_group: &wgpu::BindGroup,
    storage_buffer: &wgpu::Buffer,
    mapped_buffer: &wgpu::Buffer,
    path: ReadbackPath,
    width: u32,
    height: u32,
    dst: *mut u8,
    dst_cap: u32,
) -> u32 {
    let needed = match (width as usize).checked_mul(height as usize).and_then(|px| px.checked_mul(4)) {
        Some(size) => size,
        None => return 0,
    };
    let needed_u32 = match u32::try_from(needed) {
        Ok(size) => size,
        Err(_) => return 0,
    };
    if dst_cap < needed_u32 || dst.is_null() {
        return 0;
    }

    readback_full_with(
        device,
        queue,
        pipeline,
        bind_group,
        storage_buffer,
        mapped_buffer,
        path,
        width,
        height,
        |mapped| {
            let dst_slice: &mut [u8] =
                // SAFETY: caller guarantees dst is valid for dst_cap bytes.
                unsafe { std::slice::from_raw_parts_mut(dst, dst_cap as usize) };
            dst_slice[..needed].copy_from_slice(mapped);
            needed_u32
        },
    )
    .unwrap_or(0)
}

/// Submit the unpremultiply+pack pass of a whole target on `queue` directly (outside the frame)
/// and start mapping `mapped_buffer`; the receiver completes once the GPU is done
/// (`consume_staging_slot`). For tests, which hold a device and queue but no paint context.
#[cfg(test)]
pub(crate) fn submit_readback_gpu_pass(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    pipeline: &wgpu::ComputePipeline,
    bind_group: &wgpu::BindGroup,
    storage_buffer: &wgpu::Buffer,
    mapped_buffer: &wgpu::Buffer,
    path: ReadbackPath,
    width: u32,
    height: u32,
) -> Option<std::sync::mpsc::Receiver<Result<(), wgpu::BufferAsyncError>>> {
    let mut recorder = FrameRecorder::default();
    record_readback_pass(&mut recorder, device, pipeline, bind_group, storage_buffer, mapped_buffer, path, width, height)?;
    queue.submit(recorder.finish());
    Some(start_map(mapped_buffer))
}

/// Full-target readback with a callback over the packed bytes, on `queue` directly (see
/// `submit_readback_gpu_pass`).
#[cfg(test)]
pub(crate) fn readback_full_with<R, F>(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    pipeline: &wgpu::ComputePipeline,
    bind_group: &wgpu::BindGroup,
    storage_buffer: &wgpu::Buffer,
    mapped_buffer: &wgpu::Buffer,
    path: ReadbackPath,
    width: u32,
    height: u32,
    callback: F,
) -> Option<R>
where
    F: FnOnce(&[u8]) -> R,
{
    let needed = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
    let rx = submit_readback_gpu_pass(device, queue, pipeline, bind_group, storage_buffer, mapped_buffer, path, width, height)?;
    consume_staging_slot(device, mapped_buffer, rx, needed, callback)
}

/// Record the unpremultiply+pack compute pass of a whole target and, on the `Staged` path, the
/// copy of the storage buffer into the staging buffer, into `recorder`. `mapped_buffer` is the
/// buffer `path` maps (see `ReadbackPath::mapped_buffer`); once the frame is submitted,
/// `start_map` asks for it. `None` (nothing recorded) for an empty target.
pub(crate) fn record_readback_pass(
    recorder: &mut FrameRecorder,
    device: &wgpu::Device,
    pipeline: &wgpu::ComputePipeline,
    bind_group: &wgpu::BindGroup,
    storage_buffer: &wgpu::Buffer,
    mapped_buffer: &wgpu::Buffer,
    path: ReadbackPath,
    width: u32,
    height: u32,
) -> Option<()> {
    if width == 0 || height == 0 {
        return None;
    }
    let needed_u64 = (width as u64).checked_mul(height as u64)?.checked_mul(4)?;

    {
        let mut cpass = recorder.compute_pass(
            device,
            &wgpu::ComputePassDescriptor { label: Some("vexart-unpremultiply-compute-pass"), timestamp_writes: None },
        );
        cpass.set_pipeline(pipeline);
        cpass.set_bind_group(0, bind_group, &[]);
        cpass.dispatch_workgroups(width.div_ceil(16), height.div_ceil(16), 1);
    }

    match path {
        ReadbackPath::Staged => recorder.encoder(device).copy_buffer_to_buffer(storage_buffer, 0, mapped_buffer, 0, needed_u64),
        // The pass already wrote the buffer that gets mapped.
        ReadbackPath::Mappable => debug_assert!(
            std::ptr::eq(storage_buffer, mapped_buffer),
            "mappable readback maps the storage buffer itself"
        ),
    }
    Some(())
}

/// Ask for `buffer` to be mapped for reading; the result arrives on the returned channel once the
/// submission that fills the buffer has been waited for (`consume_staging_slot`).
pub(crate) fn start_map(buffer: &wgpu::Buffer) -> std::sync::mpsc::Receiver<Result<(), wgpu::BufferAsyncError>> {
    let (tx, rx) = std::sync::mpsc::channel();
    buffer.slice(..).map_async(wgpu::MapMode::Read, move |result| {
        let _ = tx.send(result);
    });
    rx
}

/// Block until the `map_async` result for `rx` is available. Returns true only when
/// the buffer is in the Mapped state.
///
/// A single blocking `poll(Wait)` (wgpu-hal 31's Metal wait sleeps on a condvar that the
/// command buffer's completion handler notifies, so the thread uses no CPU while the GPU
/// runs), then `recv`, which is already filled because the map callback ran inside the poll.
fn wait_for_map(
    device: &wgpu::Device,
    rx: &std::sync::mpsc::Receiver<Result<(), wgpu::BufferAsyncError>>,
) -> bool {
    if device
        .poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        })
        .is_err()
    {
        return false;
    }
    matches!(rx.recv(), Ok(Ok(())))
}

/// Consume a staging buffer slot whose map_async was previously initiated.
///
/// Waits with a blocking `device.poll(Wait)` (see `wait_for_map`), then runs the callback over
/// the mapped bytes and safely unmaps the buffer upon return via UnmapGuard.
pub(crate) fn consume_staging_slot<R, F>(
    device: &wgpu::Device,
    staging_buffer: &wgpu::Buffer,
    rx: std::sync::mpsc::Receiver<Result<(), wgpu::BufferAsyncError>>,
    needed: usize,
    callback: F,
) -> Option<R>
where
    F: FnOnce(&[u8]) -> R,
{
    if !wait_for_map(device, &rx) {
        return None;
    }

    // Arm the guard strictly after confirming the buffer entered the Mapped state.
    // Declared before mapped so Rust's LIFO drop order releases the BufferView
    // before UnmapGuard calls buffer.unmap().
    let _unmap = UnmapGuard::new(staging_buffer);
    let slice = staging_buffer.slice(..);
    let Ok(mapped) = slice.get_mapped_range() else {
        return None;
    };
    if mapped.len() < needed {
        return None;
    }
    Some(callback(&mapped[..needed]))
}

/// Full-target GPU→CPU readback through the frame: everything recorded so far (the target's own
/// layers included) and the unpremultiply+pack pass are submitted together, once, and the
/// packed straight-alpha bytes (`width * height * 4`, no row padding) are handed to `callback`
/// while the buffer is mapped. `None` when the target is unknown or too large, or the GPU pass or
/// the mapping failed.
pub(crate) fn readback_target_with<R, F>(pctx: &mut PaintContext, target: u64, width: u32, height: u32, callback: F) -> Option<R>
where
    F: FnOnce(&[u8]) -> R,
{
    let path = pctx.wgpu.readback_path;
    let PaintContext { targets, recorder, wgpu, .. } = &mut *pctx;
    let rec = targets.get_mut(target)?;
    let needed = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
    let slot = rec.advance_staging_slot();
    let (storage, mapped, bind_group) = rec.ensure_readback_buffers(&wgpu.device, wgpu.pipelines.unpremultiply_bgl(), path)?;
    record_readback_pass(
        recorder,
        &wgpu.device,
        wgpu.pipelines.unpremultiply_pack(),
        bind_group,
        storage,
        mapped,
        path,
        width,
        height,
    )?;
    let mapped = mapped.clone();
    pctx.submit_recorded();

    let rx = start_map(&mapped);
    let rec = pctx.targets.get_mut(target)?;
    rec.staging_mapped[slot] = true;
    let result = consume_staging_slot(&pctx.wgpu.device, &mapped, rx, needed, callback);
    if let Some(rec) = pctx.targets.get_mut(target) {
        rec.staging_mapped[slot] = false;
    }
    result
}

pub(crate) trait BufferUnmap {
    fn unmap(&self);
}

impl BufferUnmap for wgpu::Buffer {
    fn unmap(&self) {
        wgpu::Buffer::unmap(self);
    }
}

/// RAII guard that calls `buffer.unmap()` when dropped.
///
/// Invariant: Must only be armed *after* the buffer has successfully entered the
/// `Mapped` state (via confirmed `poll` and `recv`). Declaring `_unmap` before
/// acquiring a `BufferView` ensures that Rust's LIFO drop order releases the
/// view before calling `unmap()`.
pub(crate) struct UnmapGuard<'a, B: BufferUnmap = wgpu::Buffer> {
    buffer: &'a B,
}

impl<'a, B: BufferUnmap> UnmapGuard<'a, B> {
    pub(crate) fn new(buffer: &'a B) -> Self {
        Self { buffer }
    }
}

impl<B: BufferUnmap> Drop for UnmapGuard<'_, B> {
    fn drop(&mut self) {
        self.buffer.unmap();
    }
}

/// The GPU buffers of regional readback passes (partial emission), owned by the paint context.
///
/// A region readback is synchronous (submit, wait, consume, unmap), so one set of buffers is
/// enough: the storage buffer the compute pass writes and, on the `Staged` path only, the
/// `MAP_READ` staging buffer it is copied into. (The rectangle table and the parameters the pass
/// reads live in the frame's upload buffer, with everything else the frame uploads.) On the `Mappable`
/// path (the same `ReadbackPath` the full-frame readback uses) the storage buffer is itself
/// mapped, so there is no staging buffer and no GPU copy.
///
/// Lifetime: the buffers are created on the first region readback and grow, geometrically,
/// only when a region needs more than they hold; they never grow past the target being read
/// (a region is at most the whole target). `Context::trim` drops the pool, and so does the
/// paint context; the next region readback builds it again.
pub(crate) struct RegionalReadbackPool {
    path: ReadbackPath,
    pub(crate) storage_buffer: wgpu::Buffer,
    /// `Some` on the `Staged` path, `None` on the `Mappable` path.
    pub(crate) staging_buffer: Option<wgpu::Buffer>,
    pub(crate) capacity_bytes: u64,
}

impl RegionalReadbackPool {
    /// Smallest capacity a pool is created with: 1 MB (512x512x4 RGBA bytes).
    pub(crate) const DEFAULT_CAPACITY_BYTES: u64 = 512 * 512 * 4;

    /// Create a pool for `path` with at least `initial_capacity_bytes` of capacity.
    pub(crate) fn new(device: &wgpu::Device, path: ReadbackPath, initial_capacity_bytes: u64) -> Self {
        let capacity = initial_capacity_bytes.max(1024 * 1024);
        let (storage_buffer, staging_buffer) = Self::create_data_buffers(device, path, capacity);
        Self { path, storage_buffer, staging_buffer, capacity_bytes: capacity }
    }

    fn create_data_buffers(device: &wgpu::Device, path: ReadbackPath, size: u64) -> (wgpu::Buffer, Option<wgpu::Buffer>) {
        let storage = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vexart-regional-pool-storage-buffer"),
            size,
            usage: path.storage_usage(),
            mapped_at_creation: false,
        });
        let staging = (path == ReadbackPath::Staged).then(|| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("vexart-regional-pool-staging-buffer"),
                size,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });
        (storage, staging)
    }

    /// The readback path the pool's buffers were made for.
    pub(crate) fn path(&self) -> ReadbackPath {
        self.path
    }

    /// GPU bytes the pool holds.
    pub(crate) fn gpu_bytes(&self) -> u64 {
        self.storage_buffer.size() + self.staging_buffer.as_ref().map_or(0, wgpu::Buffer::size)
    }

    /// The buffer a readback maps.
    fn mapped_buffer(&self) -> &wgpu::Buffer {
        self.path.mapped_buffer(&self.storage_buffer, self.staging_buffer.as_ref()).unwrap_or(&self.storage_buffer)
    }

    /// Ensure the buffers hold at least `needed_bytes`, growing geometrically but never past
    /// `limit_bytes` (the size of the target being read, which bounds every region of it).
    pub(crate) fn ensure_capacity(&mut self, device: &wgpu::Device, needed_bytes: u64, limit_bytes: u64) {
        if needed_bytes <= self.capacity_bytes {
            return;
        }
        let mut new_capacity = self.capacity_bytes.max(1024 * 1024);
        while new_capacity < needed_bytes {
            new_capacity = new_capacity.saturating_mul(2);
        }
        new_capacity = new_capacity.min(limit_bytes.max(needed_bytes));
        let (storage, staging) = Self::create_data_buffers(device, self.path, new_capacity);
        self.storage_buffer = storage;
        self.staging_buffer = staging;
        self.capacity_bytes = new_capacity;
    }
}

/// One rectangle of a packed readback, as the compute shader reads it (`Rect` in
/// `unpremultiply_pack_rects.wgsl`).
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct RectEntry {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    /// First output pixel of the rectangle: the pixels of the rectangles before it.
    start: u32,
    /// First tile of the rectangle: the tiles of the rectangles before it.
    tile_start: u32,
    tiles_per_row: u32,
    pad: u32,
}

/// Side of the square tile one workgroup of `unpremultiply_pack_rects.wgsl` reads.
const PACK_TILE: u32 = 16;
/// Most workgroups one dispatch dimension may have (the WebGPU default limit).
const MAX_GROUPS_PER_DIMENSION: u32 = 65_535;

/// The rectangle table and sizes of one packed readback.
struct RectsPlan {
    table: Vec<RectEntry>,
    /// Workgroups (one tile each) the dispatch covers.
    tiles: u32,
    /// Bytes of packed output.
    needed: usize,
}

impl RectsPlan {
    /// `None` when a rectangle is empty or outside the target, or the sizes overflow.
    fn new(rects: &[PixelRect], target_width: u32, target_height: u32) -> Option<Self> {
        if rects.is_empty() {
            return None;
        }
        let mut table = Vec::with_capacity(rects.len());
        let (mut total, mut tiles): (u32, u32) = (0, 0);
        for rect in rects {
            let inside = !rect.is_empty() && rect.right() <= target_width && rect.bottom() <= target_height;
            if !inside {
                return None;
            }
            let tiles_per_row = rect.w.div_ceil(PACK_TILE);
            table.push(RectEntry { x: rect.x, y: rect.y, w: rect.w, h: rect.h, start: total, tile_start: tiles, tiles_per_row, pad: 0 });
            total = total.checked_add(rect.w.checked_mul(rect.h)?)?;
            tiles = tiles.checked_add(tiles_per_row.checked_mul(rect.h.div_ceil(PACK_TILE))?)?;
        }
        Some(Self { table, tiles, needed: (total as usize).checked_mul(4)? })
    }

    /// The parameters block the shader reads (`Params`).
    fn params(&self) -> [u32; 4] {
        [self.table.len() as u32, self.tiles, 0, 0]
    }
}

/// Record the compute pass that unpremultiplies and packs `plan`'s rectangles of `view` into the
/// pool's storage buffer (and, on the `Staged` path, the copy into its staging buffer).
/// `table` and `params` are the ranges of a buffer holding `plan.table` and `plan.params()`.
fn record_rects_pass(
    recorder: &mut FrameRecorder,
    device: &wgpu::Device,
    pool: &RegionalReadbackPool,
    pipeline: &wgpu::ComputePipeline,
    bgl: &wgpu::BindGroupLayout,
    view: &wgpu::TextureView,
    table: wgpu::BufferBinding<'_>,
    params: wgpu::BufferBinding<'_>,
    plan: &RectsPlan,
) {
    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("vexart-rects-unpremultiply-bind-group"),
        layout: bgl,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view) },
            wgpu::BindGroupEntry { binding: 1, resource: pool.storage_buffer.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Buffer(table) },
            wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Buffer(params) },
        ],
    });
    {
        let mut cpass = recorder.compute_pass(
            device,
            &wgpu::ComputePassDescriptor { label: Some("vexart-region-unpremultiply-compute-pass"), timestamp_writes: None },
        );
        cpass.set_pipeline(pipeline);
        cpass.set_bind_group(0, &bind_group, &[]);
        let across = plan.tiles.min(MAX_GROUPS_PER_DIMENSION);
        cpass.dispatch_workgroups(across, plan.tiles.div_ceil(across), 1);
    }
    if let Some(staging) = pool.staging_buffer.as_ref() {
        recorder.encoder(device).copy_buffer_to_buffer(&pool.storage_buffer, 0, staging, 0, plan.needed as u64);
    }
}

/// Region GPU→CPU readback of several rectangles of `target` through the frame: one compute
/// dispatch unpremultiplies them all and packs their pixels, rectangle after rectangle and row
/// after row without padding, into the pool's buffer, which is mapped once. Everything recorded
/// so far (the target's own layers included) is submitted with it, once. `callback` runs over the
/// mapped bytes, zero intermediate copies: the pixels of `rects[i]` start at four bytes times the
/// areas of `rects[..i]`. Every rectangle must lie inside the target and be non-empty.
///
/// A readback has a fixed cost (submit, GPU wait, map) however many rectangles it carries, so
/// reading all of a frame's rectangles in one pass is what keeps a scattered frame cheap. The
/// table and parameters the pass reads are staged in the frame's upload, one range.
pub(crate) fn readback_rects_target_with<R, F>(pctx: &mut PaintContext, target: u64, rects: &[PixelRect], callback: F) -> Option<R>
where
    F: FnOnce(&[u8]) -> R,
{
    let rec = pctx.targets.get(target)?;
    let (target_width, target_height) = (rec.width, rec.height);
    let plan = RectsPlan::new(rects, target_width, target_height)?;

    let table_bytes: &[u8] = bytemuck::cast_slice(&plan.table);
    let params_at = table_bytes.len().next_multiple_of(pctx.binding_alignment());
    let at = pctx.alloc_binding_space(params_at + std::mem::size_of::<[u32; 4]>());
    pctx.stage_upload(at, table_bytes);
    pctx.stage_upload(at + params_at, bytemuck::bytes_of(&plan.params()));

    let device = pctx.wgpu.device.clone();
    pctx.ensure_regional_pool().ensure_capacity(&device, plan.needed as u64, u64::from(target_width) * u64::from(target_height) * 4);
    let PaintContext { targets, recorder, wgpu, regional_pool, vertex_buffer, .. } = &mut *pctx;
    let pool = regional_pool.as_ref()?;
    let view = &targets.get(target)?.view;
    let binding = |offset: usize, size: usize| wgpu::BufferBinding {
        buffer: vertex_buffer,
        offset: offset as u64,
        size: wgpu::BufferSize::new(size as u64),
    };
    record_rects_pass(
        recorder,
        &wgpu.device,
        pool,
        wgpu.pipelines.unpremultiply_pack_rects(),
        wgpu.pipelines.unpremultiply_rects_bgl(),
        view,
        binding(at, table_bytes.len()),
        binding(at + params_at, std::mem::size_of::<[u32; 4]>()),
        &plan,
    );
    let mapped = pool.mapped_buffer().clone();
    pctx.submit_recorded();

    let rx = start_map(&mapped);
    consume_staging_slot(&pctx.wgpu.device, &mapped, rx, plan.needed, callback)
}

/// `readback_rects_target_with` on a texture view, outside the frame: for tests, which hold a
/// device and queue but no paint context. Same recording; the table and parameters get buffers of
/// their own and the work is submitted on `queue` directly.
#[cfg(test)]
pub(crate) fn readback_rects_with<R, F>(
    pool: &mut RegionalReadbackPool,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    pipeline: &wgpu::ComputePipeline,
    bgl: &wgpu::BindGroupLayout,
    view: &wgpu::TextureView,
    target_width: u32,
    target_height: u32,
    rects: &[PixelRect],
    callback: F,
) -> Option<R>
where
    F: FnOnce(&[u8]) -> R,
{
    let plan = RectsPlan::new(rects, target_width, target_height)?;
    pool.ensure_capacity(device, plan.needed as u64, u64::from(target_width) * u64::from(target_height) * 4);
    let table_bytes: &[u8] = bytemuck::cast_slice(&plan.table);
    let table = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("vexart-test-rects-table"),
        size: table_bytes.len() as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&table, 0, table_bytes);
    let params = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("vexart-test-rects-params"),
        size: 16,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&params, 0, bytemuck::bytes_of(&plan.params()));

    let mut recorder = FrameRecorder::default();
    record_rects_pass(
        &mut recorder,
        device,
        pool,
        pipeline,
        bgl,
        view,
        table.as_entire_buffer_binding(),
        params.as_entire_buffer_binding(),
        &plan,
    );
    queue.submit(recorder.finish());
    let mapped = pool.mapped_buffer();
    let rx = start_map(mapped);
    consume_staging_slot(device, mapped, rx, plan.needed, callback)
}

/// Region GPU→CPU readback of one rectangle (clamped to the target) into a caller buffer,
/// through `readback_rects_with`.
///
/// Writes tightly packed straight-alpha RGBA pixels (without row padding) to a storage buffer,
/// copies it to a staging buffer, and copies directly into `dst`.
///
/// Returns the number of bytes written to `dst`, or 0 on failure.
///
/// # Safety
/// `dst` must be valid for `dst_cap` bytes.
#[cfg(test)]
pub(crate) fn readback_region(
    pool: &mut RegionalReadbackPool,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    pipeline: &wgpu::ComputePipeline,
    bgl: &wgpu::BindGroupLayout,
    view: &wgpu::TextureView,
    target_width: u32,
    target_height: u32,
    rx: u32,
    ry: u32,
    rw: u32,
    rh: u32,
    dst: *mut u8,
    dst_cap: u32,
) -> u32 {
    // Clamp region to target bounds.
    let x = rx.min(target_width);
    let y = ry.min(target_height);
    let w = rw.min(target_width.saturating_sub(x));
    let h = rh.min(target_height.saturating_sub(y));

    if w == 0 || h == 0 {
        return 0;
    }

    if w.checked_mul(4).and_then(|b| b.checked_add(255)).is_none() {
        return 0;
    }
    let needed = match (w as usize).checked_mul(h as usize).and_then(|px| px.checked_mul(4)) {
        Some(size) => size,
        None => return 0,
    };
    let needed_u32 = match u32::try_from(needed) {
        Ok(size) => size,
        Err(_) => return 0,
    };
    if dst_cap < needed_u32 || dst.is_null() {
        return 0;
    }

    let rect = PixelRect::new(x, y, w, h);
    readback_rects_with(
        pool,
        device,
        queue,
        pipeline,
        bgl,
        view,
        target_width,
        target_height,
        &[rect],
        |mapped| {
            let dst_slice: &mut [u8] =
                // SAFETY: caller guarantees dst is valid for dst_cap bytes.
                unsafe { std::slice::from_raw_parts_mut(dst, dst_cap as usize) };
            dst_slice[..needed].copy_from_slice(&mapped[..needed]);
            needed_u32
        },
    )
    .unwrap_or(0)
}

#[cfg(test)]
#[path = "readback_tests.rs"]
mod tests;
