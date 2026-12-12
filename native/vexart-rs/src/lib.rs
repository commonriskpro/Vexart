//! A pure-Rust Vexart frontend over `vexart-core`.
//!
//! * `tree`: arena node tree with exact paint/layout dirty marking, scroll state, hit-testing.
//! * `reactive`: signals/effects (sycamore-reactive) feeding a change queue.
//! * `ui`, `dynamic`, `widgets`: builder authoring API, `show`/`each`, `button`, `text_input`.
//! * `paint` / `app`: layout (taffy + the engine's text layout), draw segments, GPU, Kitty presentation.
//! * `input`, `events`, `interact`: terminal input parsing, events, hover/press/focus/scroll.
//! * `runtime`, `timers`, `frames`, `term`: the poll-based run loop, timers, frame requests (animation), terminal lifecycle.
//!
//! # A first program, without a terminal
//!
//! An [`App`] needs no terminal or GPU to build, lay out and take input: with `Gpu::Lazy` and
//! `Presentation::Discard` it is the headless harness the tests use. The view closure runs once
//! inside the reactive root; signals it creates drive the tree from then on.
//!
//! ```
//! use vexart_core::{Gpu, TransportMode};
//! use vexart_rs::reactive::create_signal;
//! use vexart_rs::{boxed, button, text, App, AppConfig, Presentation};
//!
//! let config = AppConfig {
//!     width: 200,
//!     height: 80,
//!     gpu: Gpu::Lazy,
//!     transport: TransportMode::Direct,
//!     presentation: Presentation::Discard,
//!     ..AppConfig::default()
//! };
//! let mut app = App::new(config, || {
//!     let count = create_signal(0);
//!     boxed()
//!         .column()
//!         .gap(4.0)
//!         .child(text(move || format!("clicked {}", count.get())))
//!         .child(button("Add", move || count.set(count.get() + 1)))
//! })
//! .expect("a lazy context needs no adapter");
//! app.frame().expect("first frame");
//!
//! // Click the button (an SGR-Pixel mouse report at its position), then run the next frame.
//! let at = app.tree().children(app.frame_root()).next().and_then(|root| app.tree().children(root).nth(1)).expect("button");
//! let [x, y, w, h] = app.tree().abs_rect(at).expect("laid out");
//! let (cx, cy) = ((x + w / 2.0) as u32 + 1, (y + h / 2.0) as u32 + 1);
//! app.feed(format!("\x1b[<0;{cx};{cy}M\x1b[<0;{cx};{cy}m").as_bytes());
//! app.frame().expect("second frame");
//! let label = app.tree().children(app.tree().children(app.frame_root()).next().unwrap()).next().unwrap();
//! assert_eq!(app.tree().node(label).expect("live").text, "clicked 1");
//! ```
//!
//! # Context
//!
//! Solid's `createContext` / `useContext` are [`reactive::provide_context`] and
//! [`reactive::use_context`]: a value provided in a scope is visible to the view code of every
//! scope below it, including the children built by [`show`] and [`each`].
//!
//! ```
//! use vexart_rs::reactive::{create_signal, provide_context, use_context};
//! use vexart_rs::{boxed, show, text, App, AppConfig};
//!
//! #[derive(Clone)]
//! struct Greeting(&'static str);
//!
//! let mut app = App::new(AppConfig::headless(200, 80), || {
//!     provide_context(Greeting("hello"));
//!     let on = create_signal(true);
//!     // The child is built later, in its own scope, and still finds the context.
//!     boxed().child(show(move || on.get(), || text(use_context::<Greeting>().0)))
//! })
//! .unwrap();
//! app.frame().unwrap();
//! let shown = app.tree().children(app.frame_root()).flat_map(|n| app.tree().children(n)).flat_map(|n| app.tree().children(n)).any(|n| app.tree().node(n).is_some_and(|n| n.text == "hello"));
//! assert!(shown);
//! ```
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
//!   `headless`; colour tokens come from a `theme::Theme` signal, everything else is the fixed
//!   Void scale. Code highlighting is pluggable; markdown parsing (`pulldown-cmark`) sits behind
//!   the `markdown` feature that `styled` enables.
//!
//! Modules rather than separate crates because the components are generic over the same `El`,
//! `Signal` and `Event` types, the extra crates would only add publishing and version-skew
//! overhead, and unused modules cost nothing (fat LTO drops them: a hello-world binary is the
//! same size with or without `styled`). An application that only needs the primitives builds with
//! `default-features = false`.

#![warn(missing_docs)]

pub mod app;
pub(crate) mod ctx;
#[cfg(feature = "count-alloc")]
pub mod alloc_count;
pub(crate) mod damage;
pub mod data;
pub mod debug;
#[cfg(feature = "devtools")]
pub mod devtools;
pub mod dynamic;
pub mod error;
pub mod events;
pub mod extmarks;
pub mod fonts;
pub mod frames;
pub mod hooks;
pub mod host;
pub mod grid;
pub mod input;
pub mod anim;
pub mod canvas;
pub mod particles;
pub mod interact;
pub mod media;
pub mod overlay;
pub mod pacing;
#[cfg(feature = "hot-restart")]
pub mod persist;
mod qos;
pub mod paint;
pub mod portal;
pub mod reactive;
pub mod runtime;
pub(crate) mod surfaces;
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
pub use vexart_core::{BackdropFilter, Color};
pub use tree::{Change, NodeId, Tree};
pub use media::{Fit, Pixmap};
pub use pacing::{FramePacing, FrameRate};
pub use portal::{Alignment, Anchor, Placement};
pub use ui::{boxed, canvas, canvas_ctx, image, text, El};
pub use widgets::{button, text_input, tooltip};
