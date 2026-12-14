// native/vexart-core/src/composite/filter_batch.rs
// Many backdrop filters in a handful of render passes.
//
// A filter (`[blur] -> [colour filter]`) used to cost a pass per stage per image. A batch lays
// the images of a whole set side by side in atlas textures and runs each stage once over all of
// them: one draw call per stage, one instance per image, every instance reading its own region
// of the source and writing its own region of the destination. The passes of a batch are
//
//   snapshot  (only when the source is a target, or several, and some job is not blurred) the
//             regions of the target(s) that a colour filter alone reads, premultiplied to
//             straight alpha, into the atlas `S`;
//   blur 1    the source image, or the target(s) as they are (they hold premultiplied colour,
//             which the pass reads with bilinear fetches: no copy), into the intermediate atlas
//             `I`: the horizontal Gaussian of a narrow blur, the box average down to the coarse
//             grid of a wide one (see `BlurPlan`);
//   blur 2, 3 (only when some blur runs on a coarse grid) the horizontal then the vertical
//             Gaussian on the grid, `I` into `H` and `H` into `V`, atlases of the coarse images
//             only;
//   blur last the vertical Gaussian of a narrow blur (`I`), the bilinear upsample of a wide one
//             (`V`), into the result atlas `R`;
//   colour    `R` (or `S`, for an image that is not blurred) into the result atlas `Y`.
//
// `S`, `R` and `Y` share one size and one placement of the images, which is what lets the colour
// pass derive where to read from where it writes (see `backdrop_filter.wgsl`). A stage that no
// image needs is not recorded: a set that only blurs is two passes however many images it has.
//
// Every region reads and writes only itself: the blur repeats a region's own edge texels beyond
// its edge (the shader clamps inside the region), so neighbours in an atlas never mix and an image
// filters exactly as it would alone.

use crate::composite::effects::{
    begin_effect_pass, create_effect_destination, create_image_bind_group, BlurPlan, ColorFilterParams,
};
use crate::error::{Error, Result};
use crate::paint::instances::{BackdropFilterInstance, BlurPassInstance, ImageCopyInstance};
use crate::paint::PaintContext;
use bytemuck::{bytes_of, Pod};
use std::ops::Range;

/// One image to filter: the region of the source it reads and the stages applied to it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FilterJob {
    /// `[x, y, width, height]` of the region in the source (texels, non-empty).
    pub(crate) source: [u32; 4],
    pub(crate) blur: Option<BlurPlan>,
    pub(crate) color: Option<ColorFilterParams>,
}

impl FilterJob {
    fn size(&self) -> (u32, u32) {
        (self.source[2], self.source[3])
    }

    fn is_blurred(&self) -> bool {
        self.blur.is_some()
    }

    /// Whether the blur runs on a coarse grid (four passes rather than two).
    fn is_reduced(&self) -> bool {
        self.blur.is_some_and(|plan| plan.is_reduced())
    }
}

/// Where the source of a batch is.
pub(crate) enum Source {
    /// A straight-alpha image, filtered whole: the batch is exactly one job covering the image.
    Image { bind_group: wgpu::BindGroup },
    /// A target, in the state it is in when the batch is recorded (its layer was ended): blurred
    /// regions are read from it directly, regions that only a colour filter reads are copied to
    /// straight alpha first (the snapshot pass).
    Target { bind_group: wgpu::BindGroup, size: (u32, u32) },
    /// One target per job, each filtered whole (`source` of job `i` is all of `sources[i]`, which
    /// is `(bind group, size)`): a pass draws every job from its own target, still in one pass.
    /// This is how finished offscreen surfaces are filtered together.
    Targets { sources: Vec<(wgpu::BindGroup, (u32, u32))> },
}

impl Source {
    /// The size of the target job `job` reads (`None` for an image).
    fn target_size(&self, job: usize) -> Option<(u32, u32)> {
        match self {
            Source::Image { .. } => None,
            Source::Target { size, .. } => Some(*size),
            Source::Targets { sources } => sources.get(job).map(|s| s.1),
        }
    }

    /// Whether the source holds premultiplied colour (a target) rather than straight alpha.
    fn is_premultiplied(&self) -> bool {
        !matches!(self, Source::Image { .. })
    }
}

/// A texture of finished images.
pub(crate) struct Atlas {
    pub(crate) texture: wgpu::Texture,
    pub(crate) view: wgpu::TextureView,
    pub(crate) bind_group: wgpu::BindGroup,
    pub(crate) size: (u32, u32),
}

/// What a batch produced.
pub(crate) struct Filtered {
    /// The textures that hold finished images (a batch has at most two).
    pub(crate) atlases: Vec<Atlas>,
    /// Per job: the atlas holding its image and the texel its top-left corner is at.
    pub(crate) placed: Vec<(usize, [u32; 2])>,
    /// Render passes recorded.
    pub(crate) passes: u32,
}

/// Placement of the jobs' images in the atlases of one batch.
#[derive(Debug, PartialEq, Eq)]
struct Layout {
    /// Size of `S`, `R` and `Y`.
    atlas: (u32, u32),
    /// Top-left corner of each job's image in them.
    at: Vec<[u32; 2]>,
    /// Size of `I`.
    mid: (u32, u32),
    /// Top-left corner of each blurred job's intermediate image in `I` (zero for the others).
    mid_at: Vec<[u32; 2]>,
    /// Size of the atlases of the blur on a coarse grid (`H` and `V`), which hold the coarse images
    /// of the jobs that have one.
    coarse: (u32, u32),
    /// Top-left corner of each such job's coarse image in them (zero for the others).
    coarse_at: Vec<[u32; 2]>,
}

impl Layout {
    fn new(jobs: &[FilterJob]) -> Self {
        let sizes: Vec<(u32, u32)> = jobs.iter().map(FilterJob::size).collect();
        let (at, atlas) = shelf_pack(&sizes);
        let blurred: Vec<usize> = (0..jobs.len()).filter(|&i| jobs[i].is_blurred()).collect();
        let mids: Vec<(u32, u32)> = blurred.iter().filter_map(|&i| jobs[i].blur.map(|p| p.intermediate_size(sizes[i].0, sizes[i].1))).collect();
        let (placed, mid) = shelf_pack(&mids);
        let mut mid_at = vec![[0, 0]; jobs.len()];
        for (&i, p) in blurred.iter().zip(placed) {
            mid_at[i] = p;
        }
        let reduced: Vec<usize> = blurred.iter().copied().filter(|&i| jobs[i].is_reduced()).collect();
        let coarse_sizes: Vec<(u32, u32)> = reduced.iter().filter_map(|&i| jobs[i].blur.map(|p| p.intermediate_size(sizes[i].0, sizes[i].1))).collect();
        let (placed, coarse) = shelf_pack(&coarse_sizes);
        let mut coarse_at = vec![[0, 0]; jobs.len()];
        for (&i, p) in reduced.iter().zip(placed) {
            coarse_at[i] = p;
        }
        Self { atlas, at, mid, mid_at, coarse, coarse_at }
    }

    fn fits(&self, max_dim: u32) -> bool {
        [self.atlas, self.mid, self.coarse].iter().all(|&(w, h)| w <= max_dim && h <= max_dim)
    }
}

/// Lay rectangles out left to right in rows, in order. The row width is the one, among the
/// widths at which a row could end (the running sums of the widths, never less than the widest
/// rectangle, and the width that would make the whole square), that leaves the smallest extent:
/// every pass over an atlas clears and stores all of it, so area nobody uses is bandwidth; among
/// those within 1/16 of the smallest, the squarest. Returns
/// each rectangle's top-left corner and the extent used: a single rectangle is placed at the origin
/// and the extent is its own size.
fn shelf_pack(sizes: &[(u32, u32)]) -> (Vec<[u32; 2]>, (u32, u32)) {
    let area: u64 = sizes.iter().map(|&(w, h)| u64::from(w) * u64::from(h)).sum();
    let widest = sizes.iter().map(|&(w, _)| w).max().unwrap_or(0);
    let square = ((area as f64).sqrt().ceil() as u32).max(widest);
    let mut running = 0u32;
    let candidates = sizes.iter().map(|&(w, _)| {
        running += w;
        running
    });
    let packed: Vec<_> = candidates.chain(std::iter::once(square)).filter(|&row| row >= widest).map(|row| pack_rows(sizes, row)).collect();
    let area_of = |&(_, (w, h)): &(Vec<[u32; 2]>, (u32, u32))| u64::from(w) * u64::from(h);
    let smallest = packed.iter().map(area_of).min().unwrap_or(0);
    // Within 1/16 of the smallest area, the squarest: a long strip would reach the texture limit
    // sooner than a block of the same area.
    packed.into_iter().filter(|p| area_of(p) * 16 <= smallest * 17).min_by_key(|(_, (w, h))| *w.max(h)).unwrap_or_default()
}

/// `shelf_pack` at one row width.
fn pack_rows(sizes: &[(u32, u32)], row: u32) -> (Vec<[u32; 2]>, (u32, u32)) {
    let (mut x, mut y, mut shelf, mut used) = (0u32, 0u32, 0u32, 0u32);
    let mut at = Vec::with_capacity(sizes.len());
    for &(w, h) in sizes {
        if x > 0 && x + w > row {
            y += shelf;
            x = 0;
            shelf = 0;
        }
        at.push([x, y]);
        x += w;
        shelf = shelf.max(h);
        used = used.max(x);
    }
    (at, (used, y + shelf))
}

/// Split `jobs` into runs whose atlases each fit a texture of `max_dim` per side, in order. A run
/// of one job always stands (its region and its intermediate are no larger than the source, which
/// the caller checked against the limit).
pub(crate) fn pages(jobs: &[FilterJob], max_dim: u32) -> Vec<Range<usize>> {
    fn split(jobs: &[FilterJob], range: Range<usize>, max_dim: u32, out: &mut Vec<Range<usize>>) {
        if range.len() <= 1 || Layout::new(&jobs[range.clone()]).fits(max_dim) {
            out.push(range);
            return;
        }
        let mid = range.start + range.len() / 2;
        split(jobs, range.start..mid, max_dim, out);
        split(jobs, mid..range.end, max_dim, out);
    }
    let mut out = Vec::new();
    if !jobs.is_empty() {
        split(jobs, 0..jobs.len(), max_dim, &mut out);
    }
    out
}

/// NDC rectangle `[x, y, w, h]` (y up, `y` the bottom edge) of the `size` region at `at` of a
/// `dims` attachment: the convention of the effect passes.
fn ndc(at: [u32; 2], size: (u32, u32), dims: (u32, u32)) -> [f32; 4] {
    let (dw, dh) = (dims.0 as f32, dims.1 as f32);
    [
        at[0] as f32 / dw * 2.0 - 1.0,
        1.0 - (at[1] + size.1) as f32 / dh * 2.0,
        size.0 as f32 / dw * 2.0,
        size.1 as f32 / dh * 2.0,
    ]
}

/// Append `value`'s bytes to `bytes`, returning where they start.
fn append<T: Pod>(bytes: &mut Vec<u8>, value: &T) -> usize {
    let at = bytes.len();
    bytes.extend_from_slice(bytes_of(value));
    at
}

fn atlas(pctx: &mut PaintContext, size: (u32, u32), label: &'static str) -> Atlas {
    let (texture, view) = create_effect_destination(pctx, label, size.0, size.1);
    let bind_group = create_image_bind_group(pctx, label, &view);
    Atlas { texture, view, bind_group, size }
}

fn recycle(pctx: &mut PaintContext, atlas: Atlas) {
    let frame = pctx.frame;
    drop(atlas.bind_group);
    pctx.texture_pool.release(atlas.texture, atlas.view, atlas.size.0, atlas.size.1, frame);
}

/// Return an atlas's texture to the pool (the finished images in it are no longer wanted).
pub(crate) fn release_atlas(pctx: &mut PaintContext, atlas: Atlas) {
    recycle(pctx, atlas);
}

/// Filter `jobs` (at least one; every job has a blur or a colour filter) with passes recorded into
/// the frame's encoder (nothing is submitted here). `jobs` must fit one set of atlases: see [`pages`].
///
/// Every texture the batch only needs while it runs goes back to the pool once its passes are
/// recorded (a pass that reuses the texture is recorded after them); the textures holding finished images are returned in `Filtered`.
pub(crate) fn run(pctx: &mut PaintContext, source: &Source, jobs: &[FilterJob]) -> Result<Filtered> {
    debug_assert!(!jobs.is_empty() && jobs.iter().all(|j| j.blur.is_some() || j.color.is_some()));
    let layout = Layout::new(jobs);
    let premultiplied = source.is_premultiplied();
    if let Source::Image { .. } = source {
        // The colour pass finds a job's source texel at the place it writes, and the image is
        // read where it is: so the one job is the whole image placed at the origin.
        debug_assert!(jobs.len() == 1 && layout.at[0] == [0, 0] && jobs[0].source[..2] == [0, 0]);
    }

    let blurred: Vec<usize> = (0..jobs.len()).filter(|&i| jobs[i].is_blurred()).collect();
    // Coloured jobs that read a blur result first, then those that read the snapshot (or image).
    let color_after_blur: Vec<usize> = (0..jobs.len()).filter(|&i| jobs[i].color.is_some() && jobs[i].is_blurred()).collect();
    let color_plain: Vec<usize> = (0..jobs.len()).filter(|&i| jobs[i].color.is_some() && !jobs[i].is_blurred()).collect();

    // ── Instances of every pass, in one allocation: growing the vertex buffer later would leave
    // earlier writes in the old buffer, which this encoder no longer reads.
    let mut bytes: Vec<u8> = Vec::new();
    // The snapshot holds what only a colour filter reads: blurred jobs read their target as it is.
    let snapshotted: Vec<usize> = if premultiplied { (0..jobs.len()).filter(|&i| !jobs[i].is_blurred()).collect() } else { Vec::new() };
    let snapshot_at = bytes.len();
    {
        for &i in &snapshotted {
            let job = &jobs[i];
            let [sx, sy, w, h] = job.source;
            let size = source.target_size(i).ok_or_else(|| Error::invalid("a snapshot job has no source target"))?;
            let at = layout.at[i];
            let up = ndc(at, job.size(), layout.atlas);
            append(
                &mut bytes,
                &ImageCopyInstance {
                    x: up[0],
                    y: up[1] + up[3],
                    w: up[2],
                    h: -up[3],
                    source_u0: sx as f32 / size.0 as f32,
                    source_v0: sy as f32 / size.1 as f32,
                    source_u1: (sx + w) as f32 / size.0 as f32,
                    source_v1: (sy + h) as f32 / size.1 as f32,
                },
            );
        }
    }
    // Narrow blurs (full resolution) and wide ones (on a coarse grid) of one batch.
    let reduced: Vec<usize> = blurred.iter().copied().filter(|&i| jobs[i].is_reduced()).collect();
    let direct: Vec<usize> = blurred.iter().copied().filter(|&i| !jobs[i].is_reduced()).collect();
    // First pass, every blurred job: reads the source, writes `I`.
    let first_at = bytes.len();
    for &i in &blurred {
        let Some(plan) = jobs[i].blur else { continue };
        let (w, h) = jobs[i].size();
        append(
            &mut bytes,
            &BlurPassInstance {
                rect: ndc(layout.mid_at[i], plan.intermediate_size(w, h), layout.mid),
                blur: plan.first_pass(premultiplied).params,
                source: jobs[i].source.map(|v| v as f32),
                origin: [layout.mid_at[i][0] as f32, layout.mid_at[i][1] as f32, 0.0, 0.0],
            },
        );
    }
    // Second and third pass, the coarse images only: the Gaussian on the grid, `I` -> `H` -> `V`.
    let grid_instance = |i: usize, plan: BlurPlan, pass: [f32; 4], from: [u32; 2]| {
        let (w, h) = jobs[i].size();
        let size = plan.intermediate_size(w, h);
        BlurPassInstance {
            rect: ndc(layout.coarse_at[i], size, layout.coarse),
            blur: pass,
            source: [from[0] as f32, from[1] as f32, size.0 as f32, size.1 as f32],
            origin: [layout.coarse_at[i][0] as f32, layout.coarse_at[i][1] as f32, 0.0, 0.0],
        }
    };
    let grid_horizontal_at = bytes.len();
    for &i in &reduced {
        let Some(plan) = jobs[i].blur else { continue };
        append(&mut bytes, &grid_instance(i, plan, plan.horizontal_pass().params, layout.mid_at[i]));
    }
    let grid_vertical_at = bytes.len();
    for &i in &reduced {
        let Some(plan) = jobs[i].blur else { continue };
        append(&mut bytes, &grid_instance(i, plan, plan.vertical_pass().params, layout.coarse_at[i]));
    }
    // Last pass, every blurred job, at the final size into `R`: the narrow ones first (they read
    // `I`), then the wide ones (they read `V`).
    let last_at = bytes.len();
    for &i in direct.iter().chain(&reduced) {
        let Some(plan) = jobs[i].blur else { continue };
        let (w, h) = jobs[i].size();
        let from = if plan.is_reduced() { layout.coarse_at[i] } else { layout.mid_at[i] };
        let size = plan.intermediate_size(w, h);
        append(
            &mut bytes,
            &BlurPassInstance {
                rect: ndc(layout.at[i], (w, h), layout.atlas),
                blur: plan.last_pass().params,
                source: [from[0] as f32, from[1] as f32, size.0 as f32, size.1 as f32],
                origin: [layout.at[i][0] as f32, layout.at[i][1] as f32, 0.0, 0.0],
            },
        );
    }
    let color_at = bytes.len();
    for &i in color_after_blur.iter().chain(&color_plain) {
        let Some(c) = jobs[i].color else { continue };
        let up = ndc(layout.at[i], jobs[i].size(), layout.atlas);
        append(
            &mut bytes,
            &BackdropFilterInstance {
                x: up[0],
                y: up[1],
                w: up[2],
                h: up[3],
                brightness: c.brightness,
                contrast: c.contrast,
                saturate: c.saturate,
                grayscale: c.grayscale,
                invert: c.invert,
                sepia: c.sepia,
                hue_rotate_deg: c.hue_rotate_deg,
                _pad: 0.0,
            },
        );
    }
    let base = pctx.alloc_vertex_space(bytes.len());
    pctx.stage_upload(base, &bytes);
    let slice = |from: usize, count: usize, stride: usize| (base + from) as u64..(base + from + count * stride) as u64;

    // ── Textures.
    let snapshot_atlas = (!snapshotted.is_empty()).then(|| atlas(pctx, layout.atlas, "vexart-filter-snapshot"));
    let mid_atlas = (!blurred.is_empty()).then(|| atlas(pctx, layout.mid, "vexart-filter-intermediate"));
    let grid_horizontal_atlas = (!reduced.is_empty()).then(|| atlas(pctx, layout.coarse, "vexart-filter-grid-horizontal"));
    let grid_vertical_atlas = (!reduced.is_empty()).then(|| atlas(pctx, layout.coarse, "vexart-filter-grid-vertical"));
    let blur_atlas = (!blurred.is_empty()).then(|| atlas(pctx, layout.atlas, "vexart-filter-blur"));
    let color_atlas = (!color_after_blur.is_empty() || !color_plain.is_empty()).then(|| atlas(pctx, layout.atlas, "vexart-filter-colour"));

    let mut passes = 0u32;
    // Recorded into the frame's encoder, after whatever drew the source; nothing is submitted here.
    let PaintContext { recorder, wgpu, vertex_buffer, .. } = &mut *pctx;
    // What the colour stage reads for a job that is not blurred: the snapshot, or the image itself.
    let plain_bind_group = match (&snapshot_atlas, source) {
        (Some(s), _) => Some(&s.bind_group),
        (None, Source::Image { bind_group }) => Some(bind_group),
        (None, _) => None,
    };

    if let Some(s) = &snapshot_atlas {
        let stride = std::mem::size_of::<ImageCopyInstance>();
        let mut pass = begin_effect_pass(recorder, &wgpu.device, "vexart-filter-snapshot-pass", &s.view);
        pass.set_pipeline(wgpu.pipelines.image_unpremultiply());
        pass.set_vertex_buffer(0, vertex_buffer.slice(slice(snapshot_at, snapshotted.len(), stride)));
        match source {
            Source::Target { bind_group, .. } => {
                pass.set_bind_group(0, bind_group, &[]);
                pass.draw(0..6, 0..snapshotted.len() as u32);
            }
            // Same pass, one draw per target.
            Source::Targets { sources } => {
                for (k, &i) in snapshotted.iter().enumerate() {
                    pass.set_bind_group(0, &sources[i].0, &[]);
                    pass.draw(0..6, k as u32..k as u32 + 1);
                }
            }
            Source::Image { .. } => {}
        }
        passes += 1;
    }
    if let (Some(mid), Some(out)) = (&mid_atlas, &blur_atlas) {
        let stride = std::mem::size_of::<BlurPassInstance>();
        {
            let mut pass = begin_effect_pass(recorder, &wgpu.device, "vexart-blur-first-pass", &mid.view);
            pass.set_pipeline(wgpu.pipelines.backdrop_blur_atlas());
            pass.set_vertex_buffer(0, vertex_buffer.slice(slice(first_at, blurred.len(), stride)));
            match source {
                Source::Image { bind_group } => {
                    pass.set_bind_group(0, bind_group, &[]);
                    pass.draw(0..6, 0..blurred.len() as u32);
                }
                Source::Target { bind_group, .. } => {
                    pass.set_bind_group(0, bind_group, &[]);
                    pass.draw(0..6, 0..blurred.len() as u32);
                }
                // Same pass, one draw per target.
                Source::Targets { sources } => {
                    for (k, &i) in blurred.iter().enumerate() {
                        pass.set_bind_group(0, &sources[i].0, &[]);
                        pass.draw(0..6, k as u32..k as u32 + 1);
                    }
                }
            }
        }
        passes += 1;
        // The Gaussian on the coarse grid: `I` -> `H` -> `V`.
        let mut last_input = &mid.bind_group;
        if let (Some(h), Some(v)) = (&grid_horizontal_atlas, &grid_vertical_atlas) {
            for (label, from, to, at) in [("vexart-blur-grid-horizontal-pass", &mid.bind_group, h, grid_horizontal_at), ("vexart-blur-grid-vertical-pass", &h.bind_group, v, grid_vertical_at)] {
                let mut pass = begin_effect_pass(recorder, &wgpu.device, label, &to.view);
                pass.set_pipeline(wgpu.pipelines.backdrop_blur_atlas());
                pass.set_vertex_buffer(0, vertex_buffer.slice(slice(at, reduced.len(), stride)));
                pass.set_bind_group(0, from, &[]);
                pass.draw(0..6, 0..reduced.len() as u32);
            }
            passes += 2;
            last_input = &v.bind_group;
        }
        {
            let mut pass = begin_effect_pass(recorder, &wgpu.device, "vexart-blur-last-pass", &out.view);
            pass.set_pipeline(wgpu.pipelines.backdrop_blur_atlas());
            if !direct.is_empty() {
                pass.set_vertex_buffer(0, vertex_buffer.slice(slice(last_at, direct.len(), stride)));
                pass.set_bind_group(0, &mid.bind_group, &[]);
                pass.draw(0..6, 0..direct.len() as u32);
            }
            if !reduced.is_empty() {
                pass.set_vertex_buffer(0, vertex_buffer.slice(slice(last_at + direct.len() * stride, reduced.len(), stride)));
                pass.set_bind_group(0, last_input, &[]);
                pass.draw(0..6, 0..reduced.len() as u32);
            }
        }
        passes += 1;
    }
    if let Some(out) = &color_atlas {
        let stride = std::mem::size_of::<BackdropFilterInstance>();
        let mut pass = begin_effect_pass(recorder, &wgpu.device, "vexart-filter-colour-pass", &out.view);
        pass.set_pipeline(wgpu.pipelines.backdrop_filter());
        if let (false, Some(blur)) = (color_after_blur.is_empty(), &blur_atlas) {
            pass.set_vertex_buffer(0, vertex_buffer.slice(slice(color_at, color_after_blur.len(), stride)));
            pass.set_bind_group(0, &blur.bind_group, &[]);
            pass.draw(0..6, 0..color_after_blur.len() as u32);
        }
        if !color_plain.is_empty() {
            pass.set_vertex_buffer(0, vertex_buffer.slice(slice(color_at + color_after_blur.len() * stride, color_plain.len(), stride)));
            let bind_group = plain_bind_group.ok_or_else(|| Error::invalid("a colour-only job has no source"))?;
            pass.set_bind_group(0, bind_group, &[]);
            pass.draw(0..6, 0..color_plain.len() as u32);
        }
        passes += 1;
    }

    // ── What stays is what some image ends in; the rest was only an input of a later pass.
    if let Some(s) = snapshot_atlas {
        recycle(pctx, s);
    }
    for a in [mid_atlas, grid_horizontal_atlas, grid_vertical_atlas].into_iter().flatten() {
        recycle(pctx, a);
    }
    let blur_is_result = jobs.iter().any(|j| j.is_blurred() && j.color.is_none());
    let mut atlases = Vec::with_capacity(2);
    let mut blur_index = None;
    if let Some(b) = blur_atlas {
        if blur_is_result {
            blur_index = Some(atlases.len());
            atlases.push(b);
        } else {
            recycle(pctx, b);
        }
    }
    let color_index = color_atlas.map(|c| {
        atlases.push(c);
        atlases.len() - 1
    });
    // An image ends in the colour atlas when it is coloured and in the blur atlas otherwise.
    let placed = jobs
        .iter()
        .enumerate()
        .map(|(i, job)| {
            let index = if job.color.is_some() { color_index } else { blur_index };
            index.map(|index| (index, layout.at[i])).ok_or_else(|| Error::invalid("a filtered image has no atlas"))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(Filtered { atlases, placed, passes })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(w: u32, h: u32, radius: f32) -> FilterJob {
        FilterJob { source: [0, 0, w, h], blur: Some(BlurPlan::new(radius)), color: None }
    }

    #[test]
    fn test_one_rectangle_is_placed_at_the_origin_and_the_atlas_is_its_size() {
        assert_eq!(shelf_pack(&[(37, 11)]), (vec![[0, 0]], (37, 11)));
        let layout = Layout::new(&[job(100, 50, 4.0)]);
        assert_eq!((layout.at.as_slice(), layout.atlas, layout.mid), (&[[0, 0]][..], (100, 50), (100, 50)));
    }

    #[test]
    fn test_rectangles_fill_rows_in_order_and_never_overlap() {
        let sizes: Vec<(u32, u32)> = (0..12).map(|i| (100 + 7 * i, 60 + 3 * (i % 4))).collect();
        let (at, (w, h)) = shelf_pack(&sizes);
        for (i, a) in at.iter().enumerate() {
            let (aw, ah) = sizes[i];
            assert!(a[0] + aw <= w && a[1] + ah <= h, "{i} lies inside the extent");
            for (j, b) in at.iter().enumerate().skip(i + 1) {
                let (bw, bh) = sizes[j];
                let apart = a[0] + aw <= b[0] || b[0] + bw <= a[0] || a[1] + ah <= b[1] || b[1] + bh <= a[1];
                assert!(apart, "{i} and {j} overlap");
            }
        }
        // Little area is wasted: no more than the packing at the width that makes it square.
        let used: u64 = sizes.iter().map(|&(w, h)| u64::from(w) * u64::from(h)).sum();
        let square = ((used as f64).sqrt().ceil() as u32).max(sizes.iter().map(|s| s.0).max().unwrap_or(0));
        let (_, (sw, sh)) = pack_rows(&sizes, square);
        assert!(u64::from(w) * u64::from(h) <= u64::from(sw) * u64::from(sh), "{w}x{h} against {sw}x{sh}");

        // Equal panels tile with no waste at all.
        let (_, (w, h)) = shelf_pack(&[(384, 864); 4]);
        assert_eq!(u64::from(w) * u64::from(h), 4 * 384 * 864, "{w}x{h}");
    }

    #[test]
    fn test_a_batch_that_is_too_large_for_one_texture_splits_into_runs_that_each_fit() {
        let jobs: Vec<FilterJob> = (0..9).map(|_| job(600, 500, 12.0)).collect();
        let limit = 1500;
        assert!(!Layout::new(&jobs).fits(limit));
        let runs = pages(&jobs, limit);
        assert!(runs.len() > 1);
        assert_eq!(runs.first().map(|r| r.start), Some(0));
        assert_eq!(runs.last().map(|r| r.end), Some(jobs.len()));
        assert!(runs.windows(2).all(|w| w[0].end == w[1].start));
        assert!(runs.iter().all(|r| Layout::new(&jobs[r.clone()]).fits(limit)));
        assert_eq!(pages(&jobs[..2], 8192), vec![0..2]);
        assert!(pages(&[], 8192).is_empty());
    }
}
