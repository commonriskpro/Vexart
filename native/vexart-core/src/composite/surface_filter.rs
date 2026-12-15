// native/vexart-core/src/composite/surface_filter.rs
// Filters on offscreen surfaces, in a constant number of passes however many surfaces there are.
//
// A surface with a filter (a blur or colour chain on an element's own rendered pixels) is drawn
// into a target of its own, filtered, and composited into its parent. Filtering each one alone
// costs a copy, two blur passes (and a colour pass) and a pass of its own to composite it: about
// four passes per surface, each of which the Metal driver keeps ~2 MB for until the GPU retires
// it. Surfaces that are finished together are filtered together instead: the caller hands over
// every finished surface of a batch, `filter` snapshots them all into one atlas (one pass, one
// draw per surface) and runs the same batched blur and colour passes the backdrop sets run
// (`filter_batch`), and `draw` then places each result in its parent's open pass, in paint order,
// as a quad of any shape (a transformed surface included).
//
// Unlike a backdrop (`backdrop`), a surface's pixels do not depend on what the parent has drawn:
// the surface is rendered into a target of its own that the caller finishes before filtering
// it. Nothing about ordering or overlap constrains which surfaces share a batch: the filtered
// images are only read when their quads are drawn, and that happens in paint order.
//
// The finished images live in a set of the backdrop registry (same atlases, same lifetime rules:
// `Context::release_backdrops`, a layer that drew the set keeps it until it ends).

use crate::composite::backdrop::{record_quad, stages, Member, Quad};
use crate::composite::damage::PixelRect;
use crate::composite::filter_batch::{self, Atlas, FilterJob, Source};
use crate::composite::ops::BackdropFilter;
use crate::context::TargetId;
use crate::error::{Error, Result};
use crate::paint::instances::{BridgeImageTransformInstance, SurfaceQuadInstance};
use crate::paint::PaintContext;
use bytemuck::bytes_of;

/// One finished offscreen surface and the filter applied to all of its pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SurfaceFilter {
    /// The surface's target, or a view of one (`Context::create_target_view`): the surface is
    /// then the view's rectangle. The target's layer (a view's parent's) must have been ended (its
    /// draws recorded).
    pub target: TargetId,
    /// The filter. One that applies nothing is an error: draw such a surface itself.
    pub filter: BackdropFilter,
}

/// What the surface filters have done since the context was created.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SurfaceFilterStats {
    /// `filter_surfaces` calls that filtered at least one surface.
    pub calls: u64,
    /// Batches run: one per call unless its surfaces do not fit one texture.
    pub batches: u64,
    /// Surfaces filtered.
    pub surfaces: u64,
    /// Render passes the batches recorded (snapshot, blur and colour passes).
    pub passes: u64,
    /// Surfaces drawn onto a target with `draw_filtered_surface`.
    pub draws: u64,
}

/// Filter `surfaces`. See the module comment.
/// `surfaces` are `(target handle, filter)` pairs: the handles of `SurfaceFilter`s.
pub(crate) fn filter(pctx: &mut PaintContext, surfaces: &[(u64, BackdropFilter)]) -> Result<u64> {
    if surfaces.is_empty() {
        return Err(Error::invalid("no surfaces to filter"));
    }
    let max_dim = pctx.wgpu.device.limits().max_texture_dimension_2d;
    let mut jobs: Vec<FilterJob> = Vec::with_capacity(surfaces.len());
    let mut sources = Vec::with_capacity(surfaces.len());
    for &(target, filter) in surfaces {
        // A plain target is read whole; a view is its rectangle of its parent's texture.
        let (owner, region) = pctx.targets.source_region(target).ok_or(Error::InvalidHandle)?;
        let rec = pctx.targets.get_mut(owner).ok_or(Error::InvalidHandle)?;
        if rec.active_layer.is_some() {
            return Err(Error::invalid("a surface is filtered after its layer has ended"));
        }
        let (blur, color) = stages(filter);
        if blur.is_none() && color.is_none() {
            return Err(Error::invalid("a surface filter that applies nothing: draw the surface itself"));
        }
        // The texture the job reads is the owner's whole; the job's region of it is the surface.
        let size = (rec.width, rec.height);
        let bind_group = rec.ensure_sample_bind_group(&pctx.wgpu.device, &pctx.wgpu.image_bind_group_layout, &pctx.wgpu.cached_sampler).clone();
        jobs.push(FilterJob { source: region, blur, color });
        sources.push((bind_group, size));
    }

    let mut atlases: Vec<Atlas> = Vec::new();
    let mut placed: Vec<(usize, [u32; 2])> = Vec::with_capacity(jobs.len());
    let mut passes = 0u64;
    let mut batches = 0u64;
    let mut failure = None;
    for run in filter_batch::pages(&jobs, max_dim) {
        match filter_batch::run(pctx, &Source::Targets { sources: sources[run.clone()].to_vec() }, &jobs[run]) {
            Ok(out) => {
                let base = atlases.len();
                placed.extend(out.placed.iter().map(|&(atlas, at)| (base + atlas, at)));
                atlases.extend(out.atlases);
                passes += u64::from(out.passes);
                batches += 1;
            }
            Err(e) => {
                failure = Some(e);
                break;
            }
        }
    }
    if let Some(e) = failure {
        // Nothing was handed out: the batches that did run give their textures back.
        for atlas in atlases {
            filter_batch::release_atlas(pctx, atlas);
        }
        return Err(e);
    }

    let members = jobs
        .iter()
        .zip(&placed)
        .map(|(job, &(atlas, at))| Some(Member { atlas, at, rect: PixelRect::new(0, 0, job.source[2], job.source[3]), radii: [0.0; 4] }))
        .collect();
    let handle = pctx.alloc_image_handle();
    pctx.backdrops.insert(handle, atlases, members);
    let stats = &mut pctx.backdrops.surface_stats;
    stats.calls += 1;
    stats.batches += batches;
    stats.surfaces += surfaces.len() as u64;
    stats.passes += passes;
    Ok(handle)
}

/// Draw surface `index` of `set` as the quad `quad` into the open layer of `target`: the shared
/// pass of the layer, in paint order with what is drawn before and after.
pub(crate) fn draw(pctx: &mut PaintContext, target: u64, set: u64, index: usize, quad: &BridgeImageTransformInstance) -> Result<()> {
    let record = pctx.backdrops.sets.get(&set).filter(|r| !r.release_pending).ok_or_else(|| Error::invalid("unknown surface set"))?;
    let member = record.members.get(index).and_then(Option::as_ref).ok_or_else(|| Error::invalid("surface index out of range"))?;
    let atlas_size = record.atlases[member.atlas].size;
    let (atlas, at, size) = (member.atlas, member.at, (member.rect.w, member.rect.h));
    if pctx.targets.get(target).ok_or(Error::InvalidHandle)?.active_layer.is_none() {
        return Err(Error::invalid("a surface is drawn into an open layer: the target has none"));
    }
    let (aw, ah) = (atlas_size.0 as f32, atlas_size.1 as f32);
    let instance = SurfaceQuadInstance { quad: *quad, region: [at[0] as f32 / aw, at[1] as f32 / ah, size.0 as f32 / aw, size.1 as f32 / ah] };
    record_quad(pctx, target, set, atlas, bytes_of(&instance), Quad::Surface)?;
    pctx.backdrops.surface_stats.draws += 1;
    Ok(())
}
