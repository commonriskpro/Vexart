// native/vexart-core/src/text/mod.rs
// MSDF text pipeline — glyph instance dispatch.
// Per design §4.3, REQ-2B-202/203/204.

pub(crate) mod atlas;

use crate::error::{Error, Result};
use crate::paint::PaintContext;

/// One draw of the glyphs that share an atlas: their instance bytes in the vertex buffer
/// and the atlas whose bind group they sample.
pub(crate) struct PreparedGlyphDraw {
    offset: usize,
    size: usize,
    atlas_id: u32,
    instance_count: u32,
}

/// Buffers `dispatch_glyph_instances` reuses from call to call, so a text batch allocates
/// nothing for grouping or for its draw list once they have grown to the batch's size.
#[derive(Default)]
pub(crate) struct GlyphDispatchScratch {
    /// The glyphs ordered by atlas, used only when the input is not already ordered.
    sorted: Vec<crate::paint::instances::MsdfGlyphInstance>,
    draws: Vec<PreparedGlyphDraw>,
}

/// Dispatch glyph instances through the glyph pipeline.
/// Groups by atlas_id (ascending, instances keeping their order within an atlas) and
/// issues one draw call per atlas in a single render pass.
pub(crate) fn dispatch_glyph_instances(
    pctx: &mut PaintContext,
    target: u64,
    glyphs: &[crate::paint::instances::MsdfGlyphInstance],
) -> Result<()> {
    if glyphs.is_empty() {
        return Ok(());
    }
    let mut scratch = std::mem::take(&mut pctx.glyph_scratch);
    let outcome = dispatch_grouped(pctx, target, glyphs, &mut scratch);
    pctx.glyph_scratch = scratch;
    outcome
}

fn dispatch_grouped(
    pctx: &mut PaintContext,
    target: u64,
    glyphs: &[crate::paint::instances::MsdfGlyphInstance],
    scratch: &mut GlyphDispatchScratch,
) -> Result<()> {
    // 1. Resolve where the glyphs land (the whole texture, or the window of a view), whether the
    // layer is open, and its scissor. A target without an open layer (or the default target) is
    // drawn in a pass of its own that loads; a view has no pass of its own, so its parent's layer
    // must be open.
    let (has_layer, frame) = match (target != 0).then(|| pctx.targets.frame(target)).flatten() {
        Some(frame) => {
            let has_layer = pctx.targets.get(frame.owner).is_some_and(|rec| rec.active_layer.is_some());
            if frame.is_view && !has_layer {
                return Err(Error::invalid("a view is drawn while its parent has an open layer: the parent has none"));
            }
            (has_layer, frame)
        }
        None => {
            let size = (pctx.target_texture.width(), pctx.target_texture.height());
            (false, crate::composite::target::Frame::whole(0, size))
        }
    };

    // Group glyphs by atlas_id: text batches almost always arrive ordered already (one atlas
    // page), and then they are drawn straight from the caller's slice.
    let ordered = glyphs.windows(2).all(|pair| pair[0].atlas_id <= pair[1].atlas_id);
    let grouped: &[crate::paint::instances::MsdfGlyphInstance] = if ordered {
        glyphs
    } else {
        scratch.sorted.clear();
        scratch.sorted.extend_from_slice(glyphs);
        // Stable: instances keep their relative order within an atlas.
        scratch.sorted.sort_by_key(|glyph| glyph.atlas_id);
        &scratch.sorted
    };

    // 2. For each atlas run, stage its instances in the frame's upload and prepare its draw.
    scratch.draws.clear();
    for run in grouped.chunk_by(|a, b| a.atlas_id == b.atlas_id) {
        let payload: &[u8] = bytemuck::cast_slice(run);
        let offset = pctx.alloc_vertex_space(payload.len());
        pctx.stage_upload(offset, payload);

        scratch.draws.push(PreparedGlyphDraw {
            offset,
            size: payload.len(),
            atlas_id: run[0].atlas_id,
            instance_count: run.len() as u32,
        });
    }

    // 3. Record into the layer's shared pass, which stays open for the next dispatch (same
    // target, same blend state (pipeline-owned), same draw order: only the load/store round trip
    // between two passes on one attachment disappears), or into a pass of its own.
    let PaintContext { targets, recorder, wgpu, atlases, fallback_bind_group, target_view, vertex_buffer, .. } = pctx;
    let draw_all = |pass: &mut wgpu::RenderPass<'_>| {
        pass.set_pipeline(wgpu.pipelines.glyph(crate::paint::pipelines::Variant::for_view(frame.is_view)));
        // Every dispatch sets its own scissor, so none needs restoring here.
        let Some([sx, sy, sw, sh]) = frame.baseline() else { return };
        pass.set_scissor_rect(sx, sy, sw, sh);
        for draw in &scratch.draws {
            pass.set_vertex_buffer(0, vertex_buffer.slice(draw.offset as u64..(draw.offset + draw.size) as u64));
            // The atlas bind group, or the fallback when that atlas is not loaded yet.
            pass.set_bind_group(0, glyph_bind_group(atlases, fallback_bind_group, draw.atlas_id), &[]);
            pass.draw(0..6, 0..draw.instance_count);
        }
    };
    if has_layer {
        let rec = targets.get_mut(frame.owner).ok_or(Error::InvalidHandle)?;
        let extent = (rec.width, rec.height);
        let Some(layer) = rec.active_layer.as_mut() else {
            return Err(Error::invalid("text dispatch: target has no active layer"));
        };
        let pass = recorder.shared_pass(&wgpu.device, frame.owner, &rec.view, extent, &frame, || layer.take_first_load_op());
        draw_all(pass);
    } else {
        let view = (target != 0).then(|| targets.get(target)).flatten().map_or(&*target_view, |rec| &rec.view);
        let mut pass = recorder.render_pass(
            &wgpu.device,
            &wgpu::RenderPassDescriptor {
                label: Some("vexart-glyph-render-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            },
        );
        draw_all(&mut pass);
    }

    Ok(())
}

/// The bind group a glyph draw samples: its atlas, or the fallback texture when that atlas
/// has not been uploaded.
fn glyph_bind_group<'a>(
    atlases: &'a atlas::AtlasRegistry,
    fallback: &'a wgpu::BindGroup,
    atlas_id: u32,
) -> &'a wgpu::BindGroup {
    match atlases.get(atlas_id) {
        Some(atlas) => &atlas.bind_group,
        None => fallback,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dispatch_glyph_instances_should_return_ok_when_empty() {
        let mut pctx = PaintContext::new();
        let glyphs: Vec<crate::paint::instances::MsdfGlyphInstance> = Vec::new();
        let rc = dispatch_glyph_instances(&mut pctx, 0, &glyphs);
        rc.unwrap();
    }

    #[test]
    fn dispatch_glyph_instances_should_batch_glyphs_by_atlas_and_render_to_default_target() {
        let mut pctx = PaintContext::new();
        let mut glyphs = vec![crate::paint::instances::MsdfGlyphInstance::default(); 3];
        glyphs[0].atlas_id = 1;
        glyphs[0].w = 10.0;
        glyphs[0].h = 12.0;

        glyphs[1].atlas_id = 2;
        glyphs[1].w = 14.0;
        glyphs[1].h = 16.0;

        glyphs[2].atlas_id = 1;
        glyphs[2].w = 18.0;
        glyphs[2].h = 20.0;

        let rc = dispatch_glyph_instances(&mut pctx, 0, &glyphs);
        rc.unwrap();
    }

    #[test]
    fn dispatch_groups_by_ascending_atlas_keeping_order_and_reuses_its_scratch() {
        let glyph = |atlas_id: u32, x: f32| crate::paint::instances::MsdfGlyphInstance {
            x,
            w: 10.0,
            h: 12.0,
            atlas_id,
            ..Default::default()
        };
        let mut pctx = PaintContext::new();
        // Unordered input: grouped 1,2,3 with the two 1s and the two 3s in input order.
        let glyphs = [glyph(3, 0.0), glyph(1, 1.0), glyph(2, 2.0), glyph(1, 3.0), glyph(3, 4.0)];
        dispatch_glyph_instances(&mut pctx, 0, &glyphs).unwrap();
        let draws: Vec<(u32, u32)> = pctx.glyph_scratch.draws.iter().map(|d| (d.atlas_id, d.instance_count)).collect();
        assert_eq!(draws, [(1, 2), (2, 1), (3, 2)]);
        let xs: Vec<f32> = pctx.glyph_scratch.sorted.iter().map(|g| g.x).collect();
        assert_eq!(xs, [1.0, 3.0, 2.0, 0.0, 4.0]);

        // Ordered input is drawn from the caller's slice: no copy, and the scratch is kept.
        let capacity = pctx.glyph_scratch.sorted.capacity();
        let ordered = [glyph(1, 0.0), glyph(1, 1.0), glyph(2, 2.0)];
        dispatch_glyph_instances(&mut pctx, 0, &ordered).unwrap();
        let draws: Vec<(u32, u32)> = pctx.glyph_scratch.draws.iter().map(|d| (d.atlas_id, d.instance_count)).collect();
        assert_eq!(draws, [(1, 2), (2, 1)]);
        assert_eq!(pctx.glyph_scratch.sorted.capacity(), capacity);
    }

    #[test]
    fn dispatch_glyph_instances_should_render_to_target_active_layer_and_honor_scissor() {
        let mut pctx = PaintContext::new();
        let target = crate::composite::target_create(&mut pctx, 128, 128).unwrap();
        crate::composite::target_set_scissor(&mut pctx, target, 10, 10, 40, 40).unwrap();
        crate::composite::target_begin_layer(&mut pctx, target, crate::LoadMode::Clear(crate::Color::TRANSPARENT)).unwrap();

        let glyph = crate::paint::instances::MsdfGlyphInstance {
            w: 12.0,
            h: 14.0,
            atlas_id: 1,
            ..Default::default()
        };
        let rc = dispatch_glyph_instances(&mut pctx, target, &[glyph]);
        rc.unwrap();

        crate::composite::target_end_layer(&mut pctx, target).unwrap();
        crate::composite::target_destroy(&mut pctx, target).unwrap();
    }

    #[test]
    fn dispatch_glyph_instances_should_handle_out_of_bounds_scissor_gracefully() {
        let mut pctx = PaintContext::new();
        let target = crate::composite::target_create(&mut pctx, 64, 64).unwrap();
        // Scissor entirely outside target bounds
        crate::composite::target_set_scissor(&mut pctx, target, 200, 200, 50, 50).unwrap();
        crate::composite::target_begin_layer(&mut pctx, target, crate::LoadMode::Clear(crate::Color::TRANSPARENT)).unwrap();

        let glyph = crate::paint::instances::MsdfGlyphInstance {
            w: 10.0,
            h: 10.0,
            atlas_id: 1,
            ..Default::default()
        };
        let rc = dispatch_glyph_instances(&mut pctx, target, &[glyph]);
        rc.unwrap();

        crate::composite::target_end_layer(&mut pctx, target).unwrap();
        crate::composite::target_destroy(&mut pctx, target).unwrap();
    }

    #[test]
    fn test_persistent_pass_interleaved_with_glyph_instances() {
        let mut pctx = PaintContext::new();
        let target = crate::composite::target_create(&mut pctx, 64, 64).unwrap();
        crate::composite::target_begin_layer(&mut pctx, target, crate::LoadMode::Clear(crate::Color::TRANSPARENT)).unwrap();

        // 1. Dispatch a paint rect to create and hold open a persistent render pass
        let rect = crate::paint::instances::BridgeShapeRectInstance {
            x: -1.0,
            y: 1.0,
            w: 2.0,
            h: -2.0,
            fill_r: 1.0,
            fill_g: 0.0,
            fill_b: 0.0,
            fill_a: 1.0,
            ..Default::default()
        };
        let payload = bytemuck::bytes_of(&rect);
        let cmd_prefix_size = 8usize;
        let total_payload = cmd_prefix_size + payload.len();
        let mut graph_buf = vec![0u8; 16 + total_payload];
        graph_buf[0..4].copy_from_slice(&crate::wire::GRAPH_MAGIC.to_le_bytes());
        graph_buf[4..8].copy_from_slice(&crate::wire::GRAPH_VERSION.to_le_bytes());
        graph_buf[8..12].copy_from_slice(&1u32.to_le_bytes()); // cmd_count = 1
        graph_buf[12..16].copy_from_slice(&(total_payload as u32).to_le_bytes());
        graph_buf[16..18].copy_from_slice(&1u16.to_le_bytes()); // cmd_kind = 1 (shape_rect)
        graph_buf[18..20].copy_from_slice(&0u16.to_le_bytes()); // flags = 0
        graph_buf[20..24].copy_from_slice(&(payload.len() as u32).to_le_bytes());
        graph_buf[24..24 + payload.len()].copy_from_slice(payload);

        pctx.dispatch(target, &graph_buf).expect("dispatch succeeds");

        // Verify that layer.pass is Some
        {
            let rec = pctx.targets.get(target).unwrap();
            let layer = rec.active_layer.as_ref().unwrap();
            assert_eq!(pctx.recorder.open_target(), Some(target), "Render pass must persist after paint dispatch");
        }

        // 2. Dispatch glyph instances without ending the layer or submitting encoder!
        // Glyphs draw inside the same persistent pass (no pass split, no panic).
        let glyph = crate::paint::instances::MsdfGlyphInstance {
            w: 12.0,
            h: 14.0,
            atlas_id: 1,
            ..Default::default()
        };
        dispatch_glyph_instances(&mut pctx, target, &[glyph]).unwrap();

        // The persistent pass must survive the glyph dispatch.
        {
            let rec = pctx.targets.get(target).unwrap();
            let layer = rec.active_layer.as_ref().unwrap();
            assert_eq!(pctx.recorder.open_target(), Some(target), "Render pass must persist across glyph dispatch");
        }

        // 3. A later paint dispatch keeps drawing in the same pass.
        pctx.dispatch(target, &graph_buf).expect("dispatch succeeds");
        {
            let rec = pctx.targets.get(target).unwrap();
            let layer = rec.active_layer.as_ref().unwrap();
            assert_eq!(pctx.recorder.open_target(), Some(target), "Render pass must persist after the next paint dispatch");
        }

        // 4. End layer cleanly
        crate::composite::target_end_layer(&mut pctx, target).unwrap();
        crate::composite::target_destroy(&mut pctx, target).unwrap();
    }
}
