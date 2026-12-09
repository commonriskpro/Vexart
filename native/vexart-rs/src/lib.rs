//! A pure-Rust Vexart frontend over `vexart-core`.
//!
//! * `tree`: arena node tree with exact paint/layout dirty marking, scroll state, hit-testing.
//! * `reactive`: signals/effects (sycamore-reactive) feeding a change queue.
//! * `ui`, `dynamic`, `widgets`: builder authoring API, `show`/`each`, `button`, `text_input`.
//! * `paint` / `app`: layout (taffy + the engine's text layout), draw segments, GPU, Kitty presentation.
//! * `input`, `events`, `interact`: terminal input parsing, events, hover/press/focus/scroll.
//! * `runtime`, `timers`, `term`: the poll-based run loop, timers, terminal lifecycle.

pub mod app;
#[cfg(feature = "count-alloc")]
pub mod alloc_count;
pub mod dynamic;
pub mod events;
pub mod host;
pub mod grid;
pub mod input;
pub mod anim;
pub mod interact;
pub mod media;
pub mod paint;
pub mod portal;
pub mod reactive;
pub mod runtime;
pub mod style;
pub mod sys;
pub mod term;
pub mod timers;
pub mod tree;
pub mod ui;
pub mod widgets;

#[cfg(feature = "headless")]
pub mod headless;
#[cfg(feature = "styled")]
pub mod styled;
#[cfg(feature = "styled")]
pub mod theme;

pub use app::{App, AppConfig, FrameTimes, Presentation};
pub use dynamic::{each, show};
pub use events::{Event, EventKind, Input, Key, KeyEvent, Mods, MouseEvent, MouseKind};
pub use style::*;
pub use vexart_core::BackdropFilter;
pub use tree::{Change, NodeId, Tree};
pub use media::{Fit, Pixmap};
pub use portal::{Alignment, Anchor, Placement};
pub use ui::{boxed, canvas, image, text, El};
pub use widgets::{button, text_input, tooltip};
