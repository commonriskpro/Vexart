//! A pure-Rust Vexart frontend over `vexart-core`.
//!
//! * `tree`: arena node tree with exact paint/layout dirty marking, scroll state, hit-testing.
//! * `reactive`: signals/effects (sycamore-reactive) feeding a change queue.
//! * `ui`, `dynamic`, `widgets`: builder authoring API, `show`/`each`, `button`, `text_input`.
//! * `paint` / `app`: layout (taffy + the engine's text layout), draw segments, GPU, Kitty presentation.
//! * `input`, `events`, `interact`: terminal input parsing, events, hover/press/focus/scroll.
//! * `runtime`, `timers`, `term`: the poll-based run loop, timers, terminal lifecycle.
//!
//! # Component layers and the module-versus-crate decision
//!
//! The component library lives in this crate as two feature-gated modules, mirroring the
//! TypeScript `@vexart/headless` and `@vexart/styled` packages:
//!
//! * `headless` (feature `headless`): behaviour only. Keyboard and pointer interaction, focus,
//!   models (`Model<T>`: local, bound to a signal, or controlled) and render-closure hooks; no
//!   colours, no sizes.
//! * `styled` and `theme` (feature `styled`, on by default): the Void design system on top of
//!   `headless`; colour tokens come from a [`theme::Theme`] signal, everything else is the fixed
//!   Void scale. Code highlighting is pluggable; markdown parsing (`pulldown-cmark`) sits behind
//!   the `markdown` feature that `styled` enables.
//!
//! Modules rather than separate crates because the components are generic over the same `El`,
//! `Signal` and `Event` types, the extra crates would only add publishing and version-skew
//! overhead, and unused modules cost nothing (fat LTO drops them: a hello-world binary is the
//! same size with or without `styled`). An application that only needs the primitives builds with
//! `default-features = false`.

pub mod app;
#[cfg(feature = "count-alloc")]
pub mod alloc_count;
pub mod data;
pub mod debug;
pub mod dynamic;
pub mod events;
pub mod extmarks;
pub mod fonts;
pub mod hooks;
pub mod host;
pub mod grid;
pub mod input;
pub mod anim;
pub mod canvas;
pub mod particles;
pub mod interact;
pub mod media;
pub mod paint;
pub mod portal;
pub mod reactive;
pub mod runtime;
pub mod scroll;
pub mod style;
pub mod tasks;
pub mod sys;
pub mod term;
pub mod timers;
pub mod tree;
pub mod ui;
pub mod widgets;

#[cfg(feature = "framework")]
pub mod framework;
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
pub use ui::{boxed, canvas, canvas_ctx, image, text, El};
pub use widgets::{button, text_input, tooltip};
