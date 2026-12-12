// Typed parameters of the compositing operations. Plain Rust values.

use crate::composite::damage::PixelRect;
use crate::context::TargetId;
use crate::paint::{Radii, Rect};
use bytemuck::{Pod, Zeroable};

/// A CSS-style backdrop filter: a blur followed by a colour chain.
///
/// Percent-like fields use the CSS scale (`100.0` is the identity for `brightness`,
/// `contrast` and `saturate`; `0.0` is the identity for the rest). `NaN` in any field means
/// "absent" and resolves to that field's identity, which is how the TypeScript engine
/// reports an unset parameter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackdropFilter {
    /// Blur radius in pixels.
    pub blur: f32,
    pub brightness: f32,
    pub contrast: f32,
    pub saturate: f32,
    pub grayscale: f32,
    pub invert: f32,
    pub sepia: f32,
    pub hue_rotate_deg: f32,
}

impl BackdropFilter {
    /// Every field at its identity: applies nothing.
    pub const IDENTITY: BackdropFilter = BackdropFilter {
        blur: 0.0,
        brightness: 100.0,
        contrast: 100.0,
        saturate: 100.0,
        grayscale: 0.0,
        invert: 0.0,
        sepia: 0.0,
        hue_rotate_deg: 0.0,
    };

    /// The filter with every `NaN` replaced by its identity and a negative blur clamped to 0.
    pub fn resolved(self) -> Self {
        let or = |value: f32, default: f32| if value.is_nan() { default } else { value };
        let id = Self::IDENTITY;
        Self {
            blur: if self.blur.is_nan() { id.blur } else { self.blur.max(0.0) },
            brightness: or(self.brightness, id.brightness),
            contrast: or(self.contrast, id.contrast),
            saturate: or(self.saturate, id.saturate),
            grayscale: or(self.grayscale, id.grayscale),
            invert: or(self.invert, id.invert),
            sepia: or(self.sepia, id.sepia),
            hue_rotate_deg: or(self.hue_rotate_deg, id.hue_rotate_deg),
        }
    }

    /// Whether the filter applies nothing once resolved (a blur of zero and every colour field at
    /// its identity): such a filter leaves the pixels as they are.
    pub fn is_identity(&self) -> bool {
        let resolved = self.resolved();
        !resolved.has_blur() && !resolved.has_color()
    }

    /// Whether the resolved filter blurs.
    pub(crate) fn has_blur(&self) -> bool {
        self.blur > 0.0
    }

    /// Whether the resolved filter changes colour.
    pub(crate) fn has_color(&self) -> bool {
        (self.brightness - 100.0).abs() > f32::EPSILON
            || (self.contrast - 100.0).abs() > f32::EPSILON
            || (self.saturate - 100.0).abs() > f32::EPSILON
            || self.grayscale.abs() > f32::EPSILON
            || self.invert.abs() > f32::EPSILON
            || self.sepia.abs() > f32::EPSILON
            || self.hue_rotate_deg.abs() > f32::EPSILON
    }
}

impl Default for BackdropFilter {
    fn default() -> Self {
        Self::IDENTITY
    }
}

/// A rounded-rectangle alpha mask applied to an image.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RoundedMask {
    /// Corner radii in pixels of the masked box.
    pub radii: Radii,
    /// The mask box in the output's clip space when it is smaller than the image (a cropped
    /// source); `None` masks the whole image.
    pub region: Option<Rect>,
}

/// A fused clipped-region composite: a `w` x `h` window of a source target starting at
/// (`src_x`, `src_y`) lands at (`dest_x`, `dest_y`) of the destination.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClippedRegion {
    pub dest_x: u32,
    pub dest_y: u32,
    pub w: u32,
    pub h: u32,
    pub src_x: u32,
    pub src_y: u32,
}

/// A textured quad: where an image's corners land, and how it is blended and fitted.
///
/// Same `repr(C)` layout as the GPU instance, so a slice of quads can be handed to the
/// renderer without copying.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Pod, Zeroable)]
pub struct ImageQuad {
    /// Destination corners in the target's clip space (x right and y up, both in -1..1), ordered
    /// top-left, top-right, bottom-left, bottom-right (the vertex order of the two triangles, not a
    /// perimeter walk). `LayerQuad::rect` builds them for a pixel rectangle.
    pub corners: [[f32; 2]; 4],
    pub opacity: f32,
    /// Positive values crop centred source UVs (cover); negative values inset destination
    /// UVs (contain). Zero fills.
    pub fit: [f32; 2],
    /// Corner radius in destination pixels; `0.0` keeps the edges sharp.
    pub radius: f32,
}

/// One source target and the quad it is drawn with, for `Context::composite_layers`.
///
/// `repr(C)`, 56 bytes.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Pod, Zeroable)]
pub struct LayerQuad {
    pub source: TargetId,
    pub quad: ImageQuad,
}

impl LayerQuad {
    /// The unrotated layer: `source` drawn at `rect` (in the final target's pixels) of a
    /// `target_width` x `target_height` target, at `opacity`. Builds the corners in the
    /// order and clip-space coordinates the compositor expects.
    pub fn rect(source: TargetId, rect: PixelRect, target_width: u32, target_height: u32, opacity: f32) -> Self {
        let ndc = |x: u32, y: u32| [x as f32 / target_width as f32 * 2.0 - 1.0, 1.0 - y as f32 / target_height as f32 * 2.0];
        Self {
            source,
            quad: ImageQuad {
                corners: [ndc(rect.x, rect.y), ndc(rect.right(), rect.y), ndc(rect.x, rect.bottom()), ndc(rect.right(), rect.bottom())],
                opacity,
                fit: [0.0, 0.0],
                radius: 0.0,
            },
        }
    }
}

const _: () = {
    use crate::composite::BridgeLayerBatchItem;
    use crate::paint::instances::BridgeImageTransformInstance;
    assert!(std::mem::size_of::<ImageQuad>() == std::mem::size_of::<BridgeImageTransformInstance>());
    assert!(std::mem::align_of::<ImageQuad>() == std::mem::align_of::<BridgeImageTransformInstance>());
    assert!(std::mem::size_of::<LayerQuad>() == std::mem::size_of::<BridgeLayerBatchItem>());
    assert!(std::mem::align_of::<LayerQuad>() == std::mem::align_of::<BridgeLayerBatchItem>());
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_nan_fields_resolve_to_their_identity() {
        let absent = BackdropFilter {
            blur: f32::NAN,
            brightness: f32::NAN,
            contrast: f32::NAN,
            saturate: f32::NAN,
            grayscale: f32::NAN,
            invert: f32::NAN,
            sepia: f32::NAN,
            hue_rotate_deg: f32::NAN,
        };
        let resolved = absent.resolved();
        assert_eq!(resolved, BackdropFilter::IDENTITY);
        assert!(!resolved.has_blur() && !resolved.has_color());
    }

    #[test]
    fn test_negative_blur_clamps_to_nothing_and_each_field_counts_as_an_effect() {
        let negative = BackdropFilter { blur: -4.0, ..BackdropFilter::IDENTITY }.resolved();
        assert_eq!(negative.blur, 0.0);
        assert!(!negative.has_blur());
        let id = BackdropFilter::IDENTITY;
        for changed in [
            BackdropFilter { brightness: 130.0, ..id },
            BackdropFilter { contrast: 90.0, ..id },
            BackdropFilter { saturate: 0.0, ..id },
            BackdropFilter { grayscale: 1.0, ..id },
            BackdropFilter { invert: 1.0, ..id },
            BackdropFilter { sepia: 1.0, ..id },
            BackdropFilter { hue_rotate_deg: 20.0, ..id },
        ] {
            assert!(changed.resolved().has_color(), "{changed:?}");
        }
        assert!(BackdropFilter { blur: 2.0, ..id }.resolved().has_blur());
    }
}
