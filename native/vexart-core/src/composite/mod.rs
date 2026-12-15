// native/vexart-core/src/composite/mod.rs
// GPU composite operations: image layer rendering, region copy, readback, and filter effects.
// Decomposed into focused deep modules for target management, image blitting,
// region extraction, and visual effect chains.

pub(crate) mod backdrop;
pub(crate) mod copy;
pub(crate) mod damage;
pub(crate) mod effects;
pub(crate) mod filter_batch;
pub(crate) mod image_layer;
pub(crate) mod ops;
pub(crate) mod pool;
pub(crate) mod region;
pub(crate) mod surface_filter;
pub(crate) mod readback;
pub(crate) mod target;
pub(crate) mod target_ops;

// Re-export target lifecycle and layer/scissor operations
pub(crate) use target_ops::{
    target_begin_layer, target_create, target_create_view, target_destroy, target_end_layer,
    target_reset_scissor, target_set_scissor,
};

// Re-export image layer blitting and affine quad transforms
pub(crate) use image_layer::{
    composite_layers_batch, composite_render_clipped_region, composite_render_image_layer,
    composite_render_image_transform_layer, composite_update_uniform,
};
pub(crate) use image_layer::BridgeLayerBatchItem;
pub use backdrop::{BackdropBox, BackdropStats};
pub use surface_filter::{SurfaceFilter, SurfaceFilterStats};
pub use damage::{DamagePolicy, PixelRect};
pub use ops::{BackdropFilter, ClippedRegion, ImageQuad, LayerQuad, RoundedMask};

// Re-export region copy and GPU readback
pub(crate) mod clip_selftest;
pub(crate) use clip_selftest::clip_chain_emulation_exact;

pub(crate) use copy::{copy_region_to_image, readback_rgba};
#[cfg(test)]
pub(crate) use copy::readback_region_rgba;

// Re-export visual filter and mask effects
pub(crate) use effects::{
    image_filter_backdrop, image_mask_rounded_rect,
};

#[cfg(test)]
pub(crate) use effects::{remove_temp_image, render_blur_image};

#[cfg(test)]
pub(crate) use crate::error::Error;
#[cfg(test)]
pub(crate) use crate::paint::PaintContext;

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "clip_fuse_tests.rs"]
mod clip_fuse_tests;
