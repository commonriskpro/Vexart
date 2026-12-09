//! The application framework: a router, app mounting and a utility-class mapper, the Rust
//! counterpart of `@vexart/app`. Feature `framework` (on by default).
//!
//! * [`router`](mod@router): nested routes with params, history, layouts with outlets, redirects and guards.
//! * [`mount`](mod@mount): terminal detection, transport selection and the one-call app entry point.
//! * [`class`]: `class("p-4 rounded-lg bg-card")` parsed once per distinct string.
//! * [`terminal`]: pure terminal and capability detection shared with the TypeScript engine's logic.

pub mod class;
pub mod mount;
pub mod router;
pub mod terminal;

pub use mount::{build_app, mount, use_app, AppContext, AppOptions, MountError, ThemePreset, Transport};
pub use router::{route, router, Guard, Navigation, Params, Route, RouteProps, Router};
