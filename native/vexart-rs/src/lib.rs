//! PROTOTYPE of a pure-Rust Vexart frontend over `vexart-core`.
//!
//! * `tree`: arena node tree with exact paint/layout dirty marking.
//! * `reactive`: signals/effects (sycamore-reactive) feeding a change queue.
//! * `ui`: builder authoring API.
//! * `paint` / `app`: layout (taffy + font measure), command building, GPU, Kitty presentation.
//! * `term`, `sys`: terminal lifecycle and process stats for the benchmark example.

pub mod app;
#[cfg(feature = "count-alloc")]
pub mod alloc_count;
pub mod paint;
pub mod reactive;
pub mod style;
pub mod sys;
pub mod term;
pub mod tree;
pub mod ui;

pub use app::{App, AppConfig, FrameTimes, Presentation};
pub use style::*;
pub use tree::{Change, NodeId, Tree};
pub use ui::{boxed, text, El};
