// native/vexart-core/src/composite/backdrop.rs
// Backdrop filters over many boxes of one target that see the same pixels: one snapshot, a few
// batched passes, and the filtered pixels drawn back into the target's open pass.
//
// A backdrop filter replaces the pixels under a box by a filtered copy of them. Done box by box
// it needs a copy of the target's pixels, the filter passes and a draw back for every box, and
// the copy cannot be taken while the target's pass is open: each box ends the pass and reopens it. Boxes that see the same pixels do not need that.
//
// The caller (the frontend, which knows what it painted where) captures a set of boxes together:
// `capture` ends the target's pass so what it has drawn so far is in the target, copies every box's region of the target
// into one snapshot, filters all of them in a few passes (`filter_batch`) and reopens the
// target's layer. The result is an atlas of finished images; `draw` then puts one box of the set
// onto the target, as a quad in the layer's open pass, whenever paint order says so.
//
// The invariant the caller keeps: the snapshot is the target as it was at `capture`, so a box
// belongs in a set only if nothing drawn to the target between the capture and the moment the
// box is drawn touches the box's region (anything that does is something the box's filter
// must see). Boxes for which that does not hold go in a later set, captured after the thing
// they must see was drawn. The engine cannot check this: it is the frontend's paint-order
// bookkeeping (`vexart-rs`'s `paint.rs`), which the frontend's tests pin down.

use crate::composite::damage::PixelRect;
use crate::composite::effects::{BlurPlan, ColorFilterParams};
use crate::composite::filter_batch::{self, Atlas, FilterJob, Source};
use crate::composite::ops::BackdropFilter;
use crate::error::{Error, Result};
use crate::paint::instances::BackdropQuadInstance;
use crate::paint::{CornerRadii, LoadMode, PaintContext};
use bytemuck::bytes_of;
use std::collections::HashMap;

/// A box whose backdrop is filtered: the region of the target under it, how its corners are
/// rounded and the filter applied to what is under it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackdropBox {
    /// The region of the target, in its pixels. The part outside the target is cut off; a region
    /// entirely outside, or an empty one, is an error.
    pub rect: PixelRect,
    /// Corner radii of the box in pixels: the filtered pixels are drawn through a mask rounded
    /// so (all zero draws the whole rectangle).
    pub radii: CornerRadii,
    /// The filter. One that applies nothing makes the box inert: drawing it draws nothing.
    pub filter: BackdropFilter,
}

/// What the backdrop machinery has done since the context was created.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BackdropStats {
    /// `capture_backdrops` calls that filtered at least one box.
    pub captures: u64,
    /// Snapshots taken: each one is a copy of every captured box's region of the target (a
    /// capture takes one unless its boxes do not fit one texture).
    pub snapshots: u64,
    /// Render passes the captures recorded (the copy of colour-only boxes, blur and colour passes).
    pub passes: u64,
    /// Boxes drawn onto a target with `draw_backdrop`.
    pub draws: u64,
}

/// One filtered image of a set: where it is in the atlases and where it is drawn.
pub(super) struct Member {
    pub(super) atlas: usize,
    /// Top-left texel of the image in the atlas.
    pub(super) at: [u32; 2],
    /// The box's region in the target (cut to the target); for a filtered surface only the size
    /// matters (the surface is placed by the quad it is drawn with).
    pub(super) rect: PixelRect,
    pub(super) radii: [f32; 4],
}

/// The finished images of one `capture` (or one `filter_surfaces`: see `surface_filter`).
pub(crate) struct SetRecord {
    pub(super) atlases: Vec<Atlas>,
    /// One per captured box, in order; `None` for an inert box.
    pub(super) members: Vec<Option<Member>>,
    /// `release` was asked for while an open layer still had a pass that samples the atlases:
    /// they go back to the pool when that layer ends.
    pub(super) release_pending: bool,
}

/// The backdrop sets of a paint context.
#[derive(Default)]
pub(crate) struct BackdropRegistry {
    pub(super) sets: HashMap<u64, SetRecord>,
    pub(crate) stats: BackdropStats,
    /// The batches of filtered surfaces (`surface_filter`).
    pub(crate) surface_stats: super::surface_filter::SurfaceFilterStats,
}

impl BackdropRegistry {
    /// Keep a finished set under a fresh handle.
    pub(super) fn insert(&mut self, handle: u64, atlases: Vec<Atlas>, members: Vec<Option<Member>>) {
        self.sets.insert(handle, SetRecord { atlases, members, release_pending: false });
    }
}

/// The stages a filter applies: its blur and its colour chain (`None` for a stage it skips; both
/// `None` is a filter that applies nothing).
pub(super) fn stages(filter: BackdropFilter) -> (Option<BlurPlan>, Option<ColorFilterParams>) {
    let filter = filter.resolved();
    let blur = filter.has_blur().then(|| BlurPlan::new(filter.blur));
    let color = filter.has_color().then_some(ColorFilterParams {
        brightness: filter.brightness,
        contrast: filter.contrast,
        saturate: filter.saturate,
        grayscale: filter.grayscale,
        invert: filter.invert,
        sepia: filter.sepia,
        hue_rotate_deg: filter.hue_rotate_deg,
    });
    (blur, color)
}

/// Snapshot `boxes` of `target` and filter them. See the module comment.
///
/// The target's layer, if one is open, is ended (everything drawn so far is recorded before the
/// snapshot, which sees it) and a new one is opened with `LoadMode::Load` before returning, whether or
/// not the capture succeeded; the target's scissor is unchanged.
pub(crate) fn capture(pctx: &mut PaintContext, target: u64, boxes: &[BackdropBox]) -> Result<u64> {
    let (tw, th, had_layer) = {
        let rec = pctx.targets.get(target).ok_or(Error::InvalidHandle)?;
        (rec.width, rec.height, rec.active_layer.is_some())
    };
    let max_dim = pctx.wgpu.device.limits().max_texture_dimension_2d;

    // The regions, cut to the target, and what each box applies.
    let mut jobs: Vec<FilterJob> = Vec::with_capacity(boxes.len());
    let mut slots: Vec<Option<(usize, PixelRect)>> = Vec::with_capacity(boxes.len());
    for b in boxes {
        let (x, y) = (b.rect.x.min(tw), b.rect.y.min(th));
        let (w, h) = (b.rect.w.min(tw - x), b.rect.h.min(th - y));
        if b.rect.is_empty() || w == 0 || h == 0 {
            return Err(Error::invalid("a backdrop box needs a non-empty region inside the target"));
        }
        if w > max_dim || h > max_dim {
            return Err(Error::invalid("a backdrop box exceeds the maximum texture dimension"));
        }
        let (blur, color) = stages(b.filter);
        if blur.is_none() && color.is_none() {
            slots.push(None);
            continue;
        }
        slots.push(Some((jobs.len(), PixelRect::new(x, y, w, h))));
        jobs.push(FilterJob { source: [x, y, w, h], blur, color });
    }

    let mut atlases = Vec::new();
    let mut placed = Vec::with_capacity(jobs.len());
    if !jobs.is_empty() {
        if had_layer {
            super::target_end_layer(pctx, target)?;
        }
        let filtered = filter_pages(pctx, target, (tw, th), max_dim, &jobs, &mut atlases, &mut placed);
        // The layer is reopened whatever happened, to keep the caller's begin/end balanced.
        if had_layer {
            let reopened = super::target_begin_layer(pctx, target, LoadMode::Load);
            filtered?;
            reopened?;
        } else {
            filtered?;
        }
    }

    let members = boxes
        .iter()
        .zip(&slots)
        .map(|(b, slot)| {
            let (job, rect) = (*slot)?;
            let (atlas, at) = placed[job];
            let r = b.radii;
            Some(Member { atlas, at, rect, radii: [r.tl, r.tr, r.br, r.bl] })
        })
        .collect();
    let handle = pctx.alloc_image_handle();
    pctx.backdrops.insert(handle, atlases, members);
    Ok(handle)
}

/// Run the batches of `jobs` (one per run of jobs that fits a texture) over `target`.
fn filter_pages(
    pctx: &mut PaintContext,
    target: u64,
    size: (u32, u32),
    max_dim: u32,
    jobs: &[FilterJob],
    atlases: &mut Vec<Atlas>,
    placed: &mut Vec<(usize, [u32; 2])>,
) -> Result<()> {
    let bind_group = {
        let rec = pctx.targets.get_mut(target).ok_or(Error::InvalidHandle)?;
        rec.ensure_sample_bind_group(&pctx.wgpu.device, &pctx.wgpu.image_bind_group_layout, &pctx.wgpu.cached_sampler).clone()
    };
    let source = Source::Target { bind_group, size };
    pctx.backdrops.stats.captures += 1;
    for run in filter_batch::pages(jobs, max_dim) {
        let out = filter_batch::run(pctx, &source, &jobs[run])?;
        let base = atlases.len();
        placed.extend(out.placed.iter().map(|&(atlas, at)| (base + atlas, at)));
        atlases.extend(out.atlases);
        pctx.backdrops.stats.snapshots += 1;
        pctx.backdrops.stats.passes += u64::from(out.passes);
    }
    Ok(())
}

/// Draw box `index` of `set` onto `target`, into the target's open layer, in paint order with
/// what is drawn before and after. The layer's pass is the one the layer's other draws share: this
/// does not end or open a pass of its own.
pub(crate) fn draw(pctx: &mut PaintContext, target: u64, set: u64, index: usize) -> Result<()> {
    let record = pctx.backdrops.sets.get(&set).filter(|r| !r.release_pending).ok_or_else(|| Error::invalid("unknown backdrop set"))?;
    let member = record.members.get(index).ok_or_else(|| Error::invalid("backdrop index out of range"))?;
    let Some(member) = member else { return Ok(()) };
    let (tw, th) = {
        let rec = pctx.targets.get(target).ok_or(Error::InvalidHandle)?;
        if rec.active_layer.is_none() {
            return Err(Error::invalid("a backdrop is drawn into an open layer: the target has none"));
        }
        (rec.width as f32, rec.height as f32)
    };
    let r = member.rect;
    let masked = member.radii.iter().any(|&v| v > 0.0);
    let instance = BackdropQuadInstance {
        rect: [r.x as f32 / tw * 2.0 - 1.0, 1.0 - (r.y + r.h) as f32 / th * 2.0, r.w as f32 / tw * 2.0, r.h as f32 / th * 2.0],
        origin: [member.at[0] as f32, member.at[1] as f32, r.x as f32, r.y as f32],
        radii: member.radii,
        size: [r.w as f32, r.h as f32, if masked { 1.0 } else { 0.0 }, 0.0],
    };
    record_quad(pctx, target, set, member.atlas, bytes_of(&instance), Quad::Backdrop)?;
    pctx.backdrops.stats.draws += 1;
    Ok(())
}

/// The pipeline a quad of a set is drawn with.
#[derive(Clone, Copy)]
pub(super) enum Quad {
    /// A backdrop box (`backdrop_composite.wgsl`, `BackdropQuadInstance`).
    Backdrop,
    /// A filtered surface (`image_transform.wgsl` region entry points, `SurfaceQuadInstance`).
    Surface,
}

/// Record one instance of `kind`, sampling atlas `atlas` of `set`, in the open layer of `target`:
/// the layer's shared pass (no pass of its own), under the layer's scissor. The layer keeps the
/// set alive until it ends.
pub(super) fn record_quad(pctx: &mut PaintContext, target: u64, set: u64, atlas: usize, instance: &[u8], kind: Quad) -> Result<()> {
    let offset = pctx.alloc_vertex_space(instance.len());
    pctx.stage_upload(offset, instance);

    let PaintContext { targets, backdrops, vertex_buffer, wgpu, recorder, .. } = pctx;
    let Some(record) = backdrops.sets.get(&set) else { return Err(Error::invalid("unknown backdrop set")) };
    let Some(rec) = targets.get_mut(target) else { return Err(Error::InvalidHandle) };
    let (width, height) = (rec.width, rec.height);
    let baseline = rec.active_layer.as_ref().and_then(|l| l.scissor).or(rec.scissor);
    let Some(layer) = rec.active_layer.as_mut() else { return Err(Error::invalid("the target's layer ended")) };
    if layer.backdrop_sets.last() != Some(&set) {
        layer.backdrop_sets.push(set);
    }
    let pass = recorder.shared_pass(&wgpu.device, target, &rec.view, (width, height), &crate::composite::target::Frame::whole(target, (width, height)), || layer.take_first_load_op());
    let window = match baseline {
        Some(s) => crate::composite::target::clamp_scissor(s, width, height),
        None => Some([0, 0, width, height]),
    };
    if let Some([sx, sy, sw, sh]) = window {
        pass.set_scissor_rect(sx, sy, sw, sh);
        pass.set_pipeline(match kind {
            Quad::Backdrop => wgpu.pipelines.backdrop_composite(),
            Quad::Surface => wgpu.pipelines.image_transform_region(),
        });
        pass.set_vertex_buffer(0, vertex_buffer.slice(offset as u64..(offset + instance.len()) as u64));
        pass.set_bind_group(0, &record.atlases[atlas].bind_group, &[]);
        pass.draw(0..6, 0..1);
    }
    Ok(())
}

/// Give up a set: its atlases go back to the texture pool, now or, when an open layer has a pass
/// that samples them, once that layer ends (see `layer_ended`).
pub(crate) fn release(pctx: &mut PaintContext, set: u64) -> Result<()> {
    if !pctx.backdrops.sets.contains_key(&set) {
        return Err(Error::invalid("unknown backdrop set"));
    }
    if pctx.targets.layer_uses_backdrop_set(set) {
        if let Some(record) = pctx.backdrops.sets.get_mut(&set) {
            record.release_pending = true;
        }
        return Ok(());
    }
    free(pctx, set);
    Ok(())
}

/// A layer that drew `set` ended: complete a release that waited for it, unless another
/// open layer still samples the set.
pub(crate) fn layer_ended(pctx: &mut PaintContext, set: u64) {
    let pending = pctx.backdrops.sets.get(&set).is_some_and(|r| r.release_pending);
    if pending && !pctx.targets.layer_uses_backdrop_set(set) {
        free(pctx, set);
    }
}

fn free(pctx: &mut PaintContext, set: u64) {
    if let Some(record) = pctx.backdrops.sets.remove(&set) {
        for atlas in record.atlases {
            filter_batch::release_atlas(pctx, atlas);
        }
    }
}
