// native/vexart-core/src/lib.rs
// vexart-core: the Vexart engine. A safe, owned `Context` over the GPU paint, composite,
// font and Kitty-transport pipeline. The frontend (`vexart-rs`) uses this crate's public
// surface; everything else here is `pub(crate)` or private.
//
// Public surface:
// * `Context` and its handle/option/stat types (`context`)
// * `Error` / `Result` and the numeric `status` codes
// * `wire`: the packed paint-graph format (header decoder and kind table)
// * `FrameStats` / `NativePresentationStats`: the `#[repr(C)]` stat records callers read
// * `Dispatch`, `Sink`, `LayoutMetrics`, `LineRecord`: types that appear in `Context` signatures

mod composite;
mod context;
mod font;
mod kitty;
mod paint;
mod qos;
mod text;
mod types;

pub mod error;
pub mod wire;

pub use context::{
    decode_text_batch, BackdropSetId, Context, ContextConfig, FontHandle, Gpu, GpuInfo, ImageId, LayoutOptions, Output,
    PlaceholderParams, Recomposed, ResourceStats, ShmHandle, TargetId, TextRun, TextStyle, DEFAULT_BUDGET_BYTES,
    MIN_BUDGET_BYTES,
};
pub use composite::{BackdropBox, BackdropFilter, BackdropStats, ClippedRegion, DamagePolicy, ImageQuad, LayerQuad, PixelRect, RoundedMask, SurfaceFilter, SurfaceFilterStats};
pub use kitty::partial::{PartialEmit, PartialStatus};
pub use error::{Error, Result};
pub use font::layout::{LayoutMetrics, LineRecord, WhiteSpaceMode, WordBreakMode};
pub use kitty::shm::ShmMode;
pub use kitty::transport::TransportMode;
pub use kitty::writer::Sink;
pub use paint::{
    Color, Command, CommandBuffer, CornerRadii, DecodeInfo, Dispatch, Glow, GpuStats, Gradient, LoadMode,
    Radii, Rect, Scissor, Shadow, ShapeRect, Size,
};
pub use types::{FrameStats, NativePresentationStats};

/// Feature-gated surface so the crate's own benches can reach encoder internals.
/// Not part of the API; never enabled by a release build.
#[cfg(feature = "bench-internals")]
#[doc(hidden)]
pub mod bench_support {
    pub use crate::kitty::encoder::encode_frame_direct;
}
