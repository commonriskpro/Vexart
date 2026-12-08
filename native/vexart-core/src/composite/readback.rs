// native/vexart-core/src/composite/readback.rs
// Real GPU→CPU buffer transfer using compute unpremultiply shader + wgpu map_async.
// Phase 2b Slice 1, task 1.4. Per design decision "Readback uses blocking map_async + pollster".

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

    readback_full_mapped(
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

/// Full-target GPU→CPU readback with a callback over packed straight-alpha RGBA bytes.
///
/// Because the compute shader writes straight-alpha pixels into a contiguous storage buffer
/// copied directly to the staging buffer, the mapped buffer is already 100% contiguous and
/// straight-alpha with no row padding. The callback receives a direct view into the mapped
/// buffer.
///
/// The callback result is returned as `Some`. `None` indicates that the GPU
/// compute, copy or mapping failed.
#[allow(dead_code)]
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
    readback_full_mapped(
        device,
        queue,
        pipeline,
        bind_group,
        storage_buffer,
        mapped_buffer,
        path,
        width,
        height,
        callback,
    )
}

/// Submit compute unpremultiply+pack pass and, on the `Staged` path, copy the storage
/// buffer into the staging buffer. `mapped_buffer` is the buffer `path` maps (see
/// `ReadbackPath::mapped_buffer`). Calls map_async on it and returns a channel
/// receiver for the completion result.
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
    if width == 0 || height == 0 {
        return None;
    }
    let needed = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
    let needed_u64 = needed as u64;

    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("vexart-readback-encoder"),
    });

    {
        let mut cpass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("vexart-unpremultiply-compute-pass"),
            timestamp_writes: None,
        });
        cpass.set_pipeline(pipeline);
        cpass.set_bind_group(0, bind_group, &[]);
        let workgroups_x = width.div_ceil(16);
        let workgroups_y = height.div_ceil(16);
        cpass.dispatch_workgroups(workgroups_x, workgroups_y, 1);
    }

    match path {
        ReadbackPath::Staged => encoder.copy_buffer_to_buffer(
            storage_buffer,
            0,
            mapped_buffer,
            0,
            needed_u64,
        ),
        // The pass already wrote the buffer that gets mapped.
        ReadbackPath::Mappable => debug_assert!(
            std::ptr::eq(storage_buffer, mapped_buffer),
            "mappable readback maps the storage buffer itself"
        ),
    }

    queue.submit(std::iter::once(encoder.finish()));

    let slice = mapped_buffer.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| {
        let _ = tx.send(result);
    });

    Some(rx)
}

/// Granularity of the blocking wait in wgpu-hal's Metal backend: `Device::wait` loops
/// `{ if completed { return }; thread::sleep(1 ms) }` (wgpu-hal 29.0.1, metal/device.rs).
/// A blocking `poll(Wait)` therefore notices completion only on a tick boundary, which
/// costs up to one tick (about 1.3 ms measured on Apple Silicon, since a 1 ms sleep
/// oversleeps) of pure latency per call.
const HAL_WAIT_TICK: std::time::Duration = std::time::Duration::from_millis(1);

/// How long `wait_for_map` spins on non-blocking polls before handing over to the
/// blocking wait. Spinning only pays where the hal's tick quantization loses a
/// meaningful fraction of the wait: the loss is at most one tick regardless of wait
/// length, so past a few ticks it is small relative to the wait while the spin keeps
/// a core at 100%. Measured 1080p readbacks complete in 2 ticks (about 85%) or 3 ticks
/// (about 13%) of the quantized wait, i.e. within roughly 3 * 1.27 ms; 4 ticks covers
/// that range with one tick of margin. Anything slower is GPU-bound work where the
/// sleeping wait is the right tool. Worst case is this bound plus today's behaviour.
const SPIN_BEFORE_WAIT: std::time::Duration = HAL_WAIT_TICK.saturating_mul(4);

/// Block until the `map_async` result for `rx` is available. Returns true only when
/// the buffer is in the Mapped state.
///
/// Phase 1 spins on `poll(Poll)` + `try_recv` for at most `SPIN_BEFORE_WAIT`, avoiding
/// the hal sleep quantization. Phase 2 is the original blocking `poll(Wait)` + `recv`.
fn wait_for_map(
    device: &wgpu::Device,
    rx: &std::sync::mpsc::Receiver<Result<(), wgpu::BufferAsyncError>>,
) -> bool {
    let start = std::time::Instant::now();
    loop {
        let _ = device.poll(wgpu::PollType::Poll);
        match rx.try_recv() {
            Ok(Ok(())) => return true,
            Ok(Err(_)) => return false,
            // Not ready yet (or sender dropped: let the blocking path report it).
            Err(_) => {}
        }
        if start.elapsed() >= SPIN_BEFORE_WAIT {
            break;
        }
        std::hint::spin_loop();
        std::thread::yield_now();
    }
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
/// Spins on non-blocking polls for a bounded window (see `wait_for_map`) and falls
/// back to device.poll(Wait) if the GPU is slower than that. Runs the callback over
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
    let mapped = slice.get_mapped_range();
    if mapped.len() < needed {
        return None;
    }
    Some(callback(&mapped[..needed]))
}

/// Full-target GPU→CPU readback helper using submit_readback_gpu_pass and consume_staging_slot.
fn readback_full_mapped<R, F>(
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
    let rx = submit_readback_gpu_pass(
        device,
        queue,
        pipeline,
        bind_group,
        storage_buffer,
        mapped_buffer,
        path,
        width,
        height,
    )?;
    consume_staging_slot(device, mapped_buffer, rx, needed, callback)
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

/// Reusable GPU buffer pool for regional readback passes (test-only: no production
/// path performs regional readback).
///
/// Eliminates per-frame buffer allocation thrashing (uniform, storage, and staging)
/// and enables double-buffering ping-pong across regional damage dispatches.
#[cfg(test)]
pub(crate) struct RegionalReadbackPool {
    pub(crate) uniform_buffer: wgpu::Buffer,
    pub(crate) storage_buffer: wgpu::Buffer,
    pub(crate) staging_buffers: [wgpu::Buffer; 2],
    pub(crate) staging_rx: [Option<std::sync::mpsc::Receiver<Result<(), wgpu::BufferAsyncError>>>; 2],
    pub(crate) staging_index: usize,
    pub(crate) capacity_bytes: u64,
}

#[cfg(test)]
impl RegionalReadbackPool {
    /// Default initial capacity: 1MB (512x512x4 RGBA bytes).
    pub(crate) const DEFAULT_CAPACITY_BYTES: u64 = 512 * 512 * 4;

    /// Create a new regional readback pool with the specified initial capacity.
    pub(crate) fn new(device: &wgpu::Device, initial_capacity_bytes: u64) -> Self {
        let capacity = initial_capacity_bytes.max(1024 * 1024);
        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vexart-regional-pool-uniform-buffer"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let storage_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vexart-regional-pool-storage-buffer"),
            size: capacity,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });

        let staging_buffers = [
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("vexart-regional-pool-staging-buffer-0"),
                size: capacity,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("vexart-regional-pool-staging-buffer-1"),
                size: capacity,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
        ];

        Self {
            uniform_buffer,
            storage_buffer,
            staging_buffers,
            staging_rx: [None, None],
            staging_index: 0,
            capacity_bytes: capacity,
        }
    }

    /// Ensure buffers have at least needed_bytes capacity, geometrically growing if necessary.
    pub(crate) fn ensure_capacity(&mut self, device: &wgpu::Device, needed_bytes: u64) {
        if needed_bytes <= self.capacity_bytes {
            return;
        }

        let mut new_capacity = self.capacity_bytes.max(1024 * 1024);
        while new_capacity < needed_bytes {
            new_capacity = match new_capacity.checked_mul(2) {
                Some(cap) => cap,
                None => {
                    new_capacity = needed_bytes;
                    break;
                }
            };
        }

        self.storage_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vexart-regional-pool-storage-buffer"),
            size: new_capacity,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });

        self.staging_buffers = [
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("vexart-regional-pool-staging-buffer-0"),
                size: new_capacity,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("vexart-regional-pool-staging-buffer-1"),
                size: new_capacity,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
        ];

        self.staging_rx = [None, None];
        self.staging_index = 0;
        self.capacity_bytes = new_capacity;
    }

    /// Advance the ping-pong staging slot (alternating 0 and 1) and reset the slot's receiver.
    pub(crate) fn advance_staging_slot(&mut self) -> usize {
        let slot = self.staging_index;
        self.staging_index = (self.staging_index + 1) % 2;
        self.staging_rx[slot] = None;
        slot
    }
}

/// Region GPU→CPU readback using pooled buffers and compute unpremultiply+pack shader,
/// executing a callback directly over the mapped staging memory with zero intermediate copies.
#[cfg(test)]
pub(crate) fn readback_region_with<R, F>(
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
    callback: F,
) -> Option<R>
where
    F: FnOnce(&[u8]) -> R,
{
    // Clamp region to target bounds.
    let x = rx.min(target_width);
    let y = ry.min(target_height);
    let w = rw.min(target_width.saturating_sub(x));
    let h = rh.min(target_height.saturating_sub(y));

    if w == 0 || h == 0 {
        return None;
    }

    if w.checked_mul(4).and_then(|b| b.checked_add(255)).is_none() {
        return None;
    }
    let needed = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
    let needed_u64 = needed as u64;

    pool.ensure_capacity(device, needed_u64);

    let uniforms: [u32; 4] = [w, h, x, y];
    queue.write_buffer(&pool.uniform_buffer, 0, bytemuck::cast_slice(&uniforms));

    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("vexart-region-unpremultiply-bind-group"),
        layout: bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: pool.storage_buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: pool.uniform_buffer.as_entire_binding(),
            },
        ],
    });

    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("vexart-region-readback-encoder"),
    });

    {
        let mut cpass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("vexart-region-unpremultiply-compute-pass"),
            timestamp_writes: None,
        });
        cpass.set_pipeline(pipeline);
        cpass.set_bind_group(0, &bind_group, &[]);
        let workgroups_x = w.div_ceil(16);
        let workgroups_y = h.div_ceil(16);
        cpass.dispatch_workgroups(workgroups_x, workgroups_y, 1);
    }

    let slot = pool.advance_staging_slot();
    encoder.copy_buffer_to_buffer(&pool.storage_buffer, 0, &pool.staging_buffers[slot], 0, needed_u64);
    queue.submit(std::iter::once(encoder.finish()));

    let slice = pool.staging_buffers[slot].slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| {
        let _ = tx.send(result);
    });
    pool.staging_rx[slot] = Some(rx);

    let rx = pool.staging_rx[slot].take()?;
    consume_staging_slot(device, &pool.staging_buffers[slot], rx, needed, callback)
}

/// Region GPU→CPU readback using compute unpremultiply+pack shader.
///
/// Dispatches the `unpremultiply_pack` compute shader with `(origin_x, origin_y)` offsets,
/// writes tightly packed straight-alpha RGBA pixels (without row padding) to a storage buffer,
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

    readback_region_with(
        pool,
        device,
        queue,
        pipeline,
        bgl,
        view,
        target_width,
        target_height,
        rx,
        ry,
        rw,
        rh,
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
