// native/vexart-core/src/context/partial.rs
// Partial (dirty-region) emission API of a `Context`: configuration, the retained-target
// recomposition that feeds it damage, and the terminal-input hook that completes its
// capability probe and detects rejection. On by default for a context built from
// `ContextConfig::from_env` (behind the probe); see `kitty::partial`
// for the protocol design and `docs/packages/native-wgpu-boundary.md` for how a frontend
// uses it.

use super::{Context, TargetId};
use crate::composite::damage::{plan_damage, DamagePlan, PixelRect};
use crate::composite::{self, BridgeLayerBatchItem, LayerQuad};
use crate::error::{Error, Result};
use crate::kitty::partial::{PartialEmit, PartialStatus};
use crate::paint::{Color, LoadMode};

/// What `Context::recompose` did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recomposed {
    /// The whole target was cleared and every layer drawn again.
    Full,
    /// Only the damaged rectangles were cleared and drawn again; the rest of the target kept
    /// its pixels.
    Damaged,
    /// The damage was empty: the target was not touched.
    Unchanged,
}

impl Context {
    /// Turn partial emission on (`Some`) or off (`None`) for this context. Frames stay full
    /// frames until the terminal confirms support (see `PartialEmit::probe`), and always
    /// until a first full frame has been presented. Turning it off or on again forgets what
    /// the terminal was told, so the next frame is a full transmit.
    pub fn set_partial_emit(&mut self, config: Option<PartialEmit>) {
        self.transport.partial.configure(config);
        // A change of mode invalidates every patch base the frame cache holds.
        self.transport.frames.clear();
        if config.is_some() {
            if let Some(paint) = self.paint.as_ref() {
                // Compile the rectangle-reset pipeline now, not inside the first damaged frame.
                let _ = paint.wgpu.pipelines.image_transform_replace();
            }
        }
    }

    /// The configuration in force, `None` when the mode is off.
    pub fn partial_emit(&self) -> Option<PartialEmit> {
        self.transport.partial.config()
    }

    /// Where the mode stands (off, waiting for the probe, armed, or rejected for the session).
    pub fn partial_emit_status(&self) -> PartialStatus {
        self.transport.partial.status()
    }

    /// Forward terminal input to the mode: the answer to its probe arms it, an error reply to
    /// a patch rejects it for the rest of the session. The bytes are only observed, never
    /// consumed, so a frontend calls this with everything it reads from the terminal and then
    /// handles the same bytes itself. Cheap when the mode is off. Never blocks.
    pub fn observe_terminal_input(&mut self, bytes: &[u8]) {
        if self.transport.partial.observe(bytes) {
            self.transport.frames.clear();
            self.repair_after_rejection();
        }
    }

    /// The terminal refused a patch, so its image is stale or partly edited. Send the retained
    /// final target whole right now: without this a static screen would stay wrong until the
    /// next change. A failure (SHM ring full, say) is not fatal: the frame cache is cleared and
    /// the mode is rejected, so the next frame is a full transmit anyway.
    fn repair_after_rejection(&mut self) {
        let Some((target, image_id, ring)) = self.transport.partial.last_presented() else { return };
        let target = TargetId(target);
        let _ = if ring { self.emit_frame_shm_ring(target, image_id).map(|_| ()) } else { self.emit_frame(target, image_id).map(|_| ()) };
    }

    /// Reject the mode for the rest of the session (the frontend learned by other means that
    /// the terminal does not take patches). The next frame is a full transmit.
    pub fn reject_partial_emit(&mut self) {
        self.transport.partial.reject();
        self.transport.frames.clear();
        self.repair_after_rejection();
    }

    /// What presenting `target` after a frame whose damage is `damage` would cost: whether the
    /// next emission can be a patch at all, answered before anything is drawn.
    ///
    /// * `Recomposed::Damaged`: the mode is armed (the terminal confirmed frame edits and has
    ///   not rejected one), the target is retained and `damage` merges, under the policy, into
    ///   at most `max_rects` rectangles that cover no more than `max_area_percent` of it. This
    ///   is exactly the `plan_damage` rule `recompose` and the emitter apply, so the 50 % rule
    ///   has one definition.
    /// * `Recomposed::Unchanged`: nothing of `damage` is inside the target.
    /// * `Recomposed::Full`: anything else. A frontend that gets this does not need a retained
    ///   scene to recompose from: it may paint the frame straight onto `target` (see
    ///   [`Context::mark_composed`]) and pay no more than whole-frame mode does.
    ///
    /// Unlike `recompose`, a mode that is on but not armed (probe unanswered) answers `Full`:
    /// the emitter would send the frame whole anyway, so the cost of keeping a scene to
    /// recompose from buys nothing yet.
    pub fn plan_recompose(&self, target: TargetId, damage: &[PixelRect]) -> Recomposed {
        let Some(paint) = self.paint.as_ref() else { return Recomposed::Full };
        let Some(record) = paint.targets.get(target.0) else { return Recomposed::Full };
        if !self.transport.partial.armed() || !record.ledger.is_retained() {
            return Recomposed::Full;
        }
        match plan_damage(damage, record.width, record.height, self.transport.damage_policy()) {
            DamagePlan::Nothing => Recomposed::Unchanged,
            DamagePlan::Rects(_) => Recomposed::Damaged,
            DamagePlan::Full => Recomposed::Full,
        }
    }

    /// The caller painted the whole of `target` itself (`begin_layer` ... `end_layer`, every
    /// pixel written) with exactly the pixels `recompose(target, layers, None)` would have
    /// produced from the frame's layers. The target is retained again, as after a full
    /// recomposition, so the next `recompose` of it may redo only damage instead of the whole
    /// target; its next emission is a whole frame. No-op when the mode is off.
    ///
    /// This is the contract the caller must keep: the pixels are the composite, not merely
    /// similar. The Rust frontend uses it for frames whose damage is past the policy's
    /// threshold, which it paints without its separate scene target.
    pub fn mark_composed(&mut self, target: TargetId) -> Result<()> {
        if !self.transport.partial.enabled() {
            return Ok(());
        }
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        let record = paint.targets.get_mut(target.0).ok_or(Error::InvalidHandle)?;
        record.ledger.recomposed_fully();
        Ok(())
    }

    /// Compose `layers` (back to front) onto the final `target`, redoing only `damage` when
    /// the mode allows it.
    ///
    /// * `damage = None`, a target whose pixels are not known to be the previous
    ///   recomposition, a mode that is off or rejected, or damage past the policy's
    ///   threshold: the target is cleared to transparent and every layer is drawn.
    /// * Otherwise only the damaged rectangles (merged under the policy) are reset to
    ///   transparent and the layers drawn inside them, with the scissor; the rest of the
    ///   target keeps its pixels. The result is byte-identical to a full recomposition
    ///   provided `damage` covers every pixel whose composite differs from the previous
    ///   call's: that is the caller's contract, in the target's pixel coordinates.
    ///
    /// The target's damage ledger records what changed; the next `emit_*` of the target sends
    /// exactly that as patches (or a full frame when patching is not possible).
    ///
    /// # Using it from a frontend
    ///
    /// Each frame, work out which pixels of the final target differ from the previous frame
    /// (for each layer that moved, appeared, vanished or repaired: its old and new boxes grown
    /// by whatever it paints beyond them, such as a shadow or glow; for every layer that samples
    /// what is below it, its own box whenever damage reaches what it samples; where two layers
    /// swapped their stacking order, the part where they overlap) and pass them as
    /// [`PixelRect`]s. Pass `None` on the first frame, after a resize and whenever the damage
    /// is not known: that is always correct, only slower. Under-reporting is the one error that
    /// shows (stale pixels), over-reporting only costs time. Forward everything read from the
    /// terminal to [`Context::observe_terminal_input`] so the capability probe is answered.
    /// The mode is on for a context built from `ContextConfig::from_env` (unless the environment
    /// opts out) and off for `ContextConfig::default()`.
    ///
    /// ```no_run
    /// use vexart_core::{Context, ContextConfig, LayerQuad, PartialEmit, PixelRect, Result};
    ///
    /// # fn frame(sprite_old: PixelRect, sprite_new: PixelRect) -> Result<()> {
    /// let mut ctx = Context::new(ContextConfig { partial_emit: Some(PartialEmit::default()), ..ContextConfig::default() })?;
    /// let (w, h) = (1280, 720);
    /// let background = ctx.create_target(w, h)?;
    /// let sprite = ctx.create_target(64, 64)?;
    /// let screen = ctx.create_target(w, h)?;
    /// // ... paint `background` and `sprite` with begin_layer / submit / end_layer ...
    ///
    /// let layers = |at: PixelRect| [
    ///     LayerQuad::rect(background, PixelRect::whole(w, h), w, h, 1.0),
    ///     LayerQuad::rect(sprite, at, w, h, 1.0),
    /// ];
    /// // First frame: damage unknown, so the whole target is composed and sent.
    /// ctx.recompose(screen, &layers(sprite_old), None)?;
    /// ctx.emit_frame(screen, 1)?;
    /// // Next frame: the sprite moved, so its old and new boxes changed and nothing else did.
    /// ctx.recompose(screen, &layers(sprite_new), Some(&[sprite_old, sprite_new]))?;
    /// ctx.emit_frame(screen, 1)?; // a patch of the two boxes, not a full frame
    /// # Ok(())
    /// # }
    /// ```
    pub fn recompose(
        &mut self,
        target: TargetId,
        layers: &[LayerQuad],
        damage: Option<&[PixelRect]>,
    ) -> Result<Recomposed> {
        let usable = self.transport.partial.enabled() && self.transport.partial.status() != PartialStatus::Rejected;
        let policy = self.transport.damage_policy();
        let paint = Self::gpu(&mut self.paint, self.image_handle_floor)?;
        let (width, height, retained) = {
            let record = paint.targets.get(target.0).ok_or(Error::InvalidHandle)?;
            (record.width, record.height, record.ledger.is_retained())
        };
        let plan = match damage {
            Some(damage) if usable && retained => plan_damage(damage, width, height, policy),
            _ => DamagePlan::Full,
        };
        let items: &[BridgeLayerBatchItem] = bytemuck::cast_slice(layers);
        match plan {
            DamagePlan::Nothing => Ok(Recomposed::Unchanged),
            DamagePlan::Full => {
                composite::target_begin_layer(paint, target.0, LoadMode::Clear(Color::from_rgba_u32(0)))?;
                let drawn = composite::composite_layers_batch(paint, target.0, items);
                let ended = composite::target_end_layer(paint, target.0);
                drawn?;
                ended?;
                if let Some(record) = paint.targets.get_mut(target.0) {
                    record.ledger.recomposed_fully();
                }
                Ok(Recomposed::Full)
            }
            DamagePlan::Rects(rects) => {
                // Compile (once) outside the pass; the rectangle reset needs it.
                let _ = paint.wgpu.pipelines.image_transform_replace();
                let device: *const wgpu::Device = &paint.wgpu.device;
                // SAFETY: the device is a stable field of the paint context for this call.
                paint.targets.begin_layer_tracked(unsafe { &*device }, target.0, LoadMode::Load, false)?;
                let drawn = rects.iter().try_for_each(|rect| -> Result<()> {
                    composite::target_set_scissor(paint, target.0, rect.x, rect.y, rect.w, rect.h)?;
                    composite::region::clear_region(paint, target.0)?;
                    composite::composite_layers_batch(paint, target.0, items)
                });
                let reset = composite::target_reset_scissor(paint, target.0);
                let ended = composite::target_end_layer(paint, target.0);
                drawn?;
                reset?;
                ended?;
                if let Some(record) = paint.targets.get_mut(target.0) {
                    record.ledger.recomposed_damage(&rects, width, height, policy);
                }
                Ok(Recomposed::Damaged)
            }
        }
    }
}
