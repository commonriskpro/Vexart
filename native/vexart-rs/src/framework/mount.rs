//! App mounting: one call that sets the terminal up, builds the context and the root view, runs
//! the loop and restores everything (the counterpart of `createApp`/`mountApp` and `defineConfig`
//! in `@vexart/app`).
//!
//! ```no_run
//! use vexart_rs::framework::{mount, AppOptions};
//! use vexart_rs::{boxed, text};
//!
//! fn main() {
//!     mount(AppOptions::new("hello"), |_ctx| boxed().padding(16.0).child(text("hello"))).expect("run");
//! }
//! ```

use super::terminal::{infer_caps, process_env, Caps, Transmission};
use crate::events::{Event, EventKind, Key};
use crate::term::{MouseMode, TermOptions};
use crate::ui::El;
use crate::{runtime, App, AppConfig, FramePacing, Presentation};
use std::rc::Rc;
use vexart_core::{Gpu, TransportMode};

/// How frames reach the terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Transport {
    /// Pick shared memory for local Kitty-capable terminals and base64 otherwise, like the
    /// TypeScript engine's `transmissionMode`.
    #[default]
    Auto,
    /// Base64 in the escape stream.
    Direct,
    /// POSIX shared memory.
    Shm,
}

/// The theme preset (`theme.preset` of the TypeScript config; only the Void presets exist).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemePreset {
    /// The default dark Void theme.
    #[default]
    Dark,
    /// The light Void theme.
    Light,
}

/// Mounting options (`defineConfig` + `MountOptions` + `CreateAppOptions`).
#[derive(Clone)]
pub struct AppOptions {
    /// Application name (the window title).
    pub name: String,
    /// The route the router starts at when the app uses one.
    pub default_route: String,
    /// How frames reach the terminal.
    pub transport: Transport,
    /// Quit key specs, `ctrl+c` style (`ctrl+`, `alt+`, `shift+` prefixes; `escape`, `enter`,
    /// `tab`, single characters). Default `["ctrl+c"]`. Ctrl+C always works unless a handler
    /// claims it.
    pub quit: Vec<String>,
    /// The theme preset applied before the first frame (`styled` feature).
    pub theme: ThemePreset,
    /// Refuse to start in a terminal smaller than this many columns / rows (0 disables).
    pub min_cols: u16,
    /// See `min_cols`.
    pub min_rows: u16,
    /// Frame size used when the terminal reports none (not a tty, or no pixel size).
    pub fallback_size: (u32, u32),
    /// Write frames to stdout even when it is not a terminal (default: refuse, see
    /// [`MountError::NotATerminal`]).
    pub allow_non_tty: bool,
    /// Probe the terminal for Kitty graphics when the environment does not identify one
    /// (not implemented yet: the field is reserved, the static inference is used).
    pub probe: bool,
    /// Partial emission (see [`AppConfig::partial_emit`]): `Some(true)` turns it on with the
    /// terminal capability probe, `Some(false)` keeps every frame whole whatever the
    /// environment says, and `None` (the default) follows `VEXART_PARTIAL_EMIT`, like the
    /// TypeScript engine.
    pub partial_emission: Option<bool>,
    /// The frame rate cap of the run loop (default: 60 fps); see [`FramePacing`].
    pub frame_pacing: FramePacing,
}

impl AppOptions {
    /// Options with the TypeScript defaults (80x24 minimum, `ctrl+c` quits, route `/`).
    pub fn new(name: &str) -> AppOptions {
        AppOptions {
            name: name.to_owned(),
            default_route: "/".to_owned(),
            transport: Transport::Auto,
            quit: vec!["ctrl+c".to_owned()],
            theme: ThemePreset::Dark,
            min_cols: 80,
            min_rows: 24,
            fallback_size: (1280, 720),
            allow_non_tty: false,
            probe: false,
            partial_emission: None,
            frame_pacing: FramePacing::default(),
        }
    }
    /// Choose the transport.
    pub fn transport(mut self, t: Transport) -> Self {
        self.transport = t;
        self
    }
    /// Choose the frame rate cap of the run loop.
    pub fn frame_pacing(mut self, p: FramePacing) -> Self {
        self.frame_pacing = p;
        self
    }
    /// Choose the theme preset.
    pub fn theme(mut self, t: ThemePreset) -> Self {
        self.theme = t;
        self
    }
    /// Replace the quit keys.
    pub fn quit(mut self, keys: &[&str]) -> Self {
        self.quit = keys.iter().map(|k| (*k).to_owned()).collect();
        self
    }
    /// Minimum terminal size in cells (0 disables the check).
    pub fn min_size(mut self, cols: u16, rows: u16) -> Self {
        self.min_cols = cols;
        self.min_rows = rows;
        self
    }
    /// The initial route.
    pub fn default_route(mut self, path: &str) -> Self {
        self.default_route = path.to_owned();
        self
    }
}

/// What the root view receives: capabilities and the options the app was mounted with.
#[derive(Clone)]
pub struct AppContext {
    /// The inferred terminal capabilities.
    pub caps: Rc<Caps>,
    /// The options.
    pub options: Rc<AppOptions>,
}

/// Why mounting failed.
#[derive(Debug)]
pub enum MountError {
    /// Standard output is not a terminal and `allow_non_tty` is off.
    NotATerminal,
    /// The terminal is smaller than `min_cols` x `min_rows`.
    TooSmall {
        /// Columns reported.
        cols: u16,
        /// Rows reported.
        rows: u16,
        /// Columns required.
        need_cols: u16,
        /// Rows required.
        need_rows: u16,
    },
    /// The engine failed (no GPU adapter, transport failure).
    Engine(vexart_core::Error),
}

impl std::fmt::Display for MountError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MountError::NotATerminal => write!(f, "standard output is not a terminal (Kitty graphics need one)"),
            MountError::TooSmall { cols, rows, need_cols, need_rows } => {
                write!(f, "terminal is {cols}x{rows} cells; this app needs at least {need_cols}x{need_rows}")
            }
            MountError::Engine(e) => write!(f, "engine error: {e:?}"),
        }
    }
}

impl std::error::Error for MountError {}

impl From<vexart_core::Error> for MountError {
    fn from(e: vexart_core::Error) -> Self {
        MountError::Engine(e)
    }
}

/// Use [`AppContext`] from inside the root view's scope.
pub fn use_app() -> AppContext {
    sycamore_reactive::use_context::<AppContext>()
}

/// Whether a key event matches a quit spec such as `ctrl+c`, `q`, `escape`, `shift+tab`.
pub fn key_matches(spec: &str, e: &crate::events::KeyEvent) -> bool {
    let spec = spec.to_lowercase().replace(' ', "");
    let mut parts: Vec<&str> = spec.split('+').collect();
    let Some(name) = parts.pop() else { return false };
    let name = if name.is_empty() { "+" } else { name };
    let want = |m: &str| parts.contains(&m);
    // Shift is part of the character for printable keys (`Q` is shift+q).
    let shift_ok = matches!(e.key, Key::Char(_)) || want("shift") == e.mods.shift;
    if want("ctrl") != e.mods.ctrl || want("alt") != e.mods.alt || !shift_ok {
        return false;
    }
    match e.key {
        Key::Char(c) => c.to_lowercase().to_string() == name || (name == "space" && c == ' '),
        Key::Enter => name == "enter" || name == "return",
        Key::Tab => name == "tab",
        Key::Escape => name == "escape" || name == "esc",
        Key::Backspace => name == "backspace",
        Key::Delete => name == "delete",
        Key::Up => name == "up",
        Key::Down => name == "down",
        Key::Left => name == "left",
        Key::Right => name == "right",
        Key::Home => name == "home",
        Key::End => name == "end",
        Key::PageUp => name == "pageup",
        Key::PageDown => name == "pagedown",
        Key::Insert => name == "insert",
        Key::F(n) => name == format!("f{n}"),
    }
}

fn transport_mode(t: Transport, caps: &Caps) -> TransportMode {
    match t {
        Transport::Direct => TransportMode::Direct,
        Transport::Shm => TransportMode::Shm,
        // tmux: the placeholder transport is not wired in this frontend, so Direct (graphics
        // inside a pane need `allow-passthrough` and will not display until it is).
        Transport::Auto if caps.transmission == Transmission::Shm && !caps.tmux => TransportMode::Shm,
        Transport::Auto => TransportMode::Direct,
    }
}

/// The terminal setup for the capabilities: pixel mouse where reported, Kitty keyboard where
/// the terminal speaks it.
pub fn term_options(caps: &Caps) -> TermOptions {
    TermOptions {
        mouse: if caps.mouse_pixel { MouseMode::Pixels } else { MouseMode::Cells },
        focus: true,
        paste: true,
        kitty_keys: caps.kitty_keyboard,
        tmux: caps.tmux,
    }
}

/// Build the app without running it: the configuration step of [`mount`]. `size` overrides the
/// frame size (tests, scripted rendering); `presentation` where frames go.
pub fn build_app(
    options: &AppOptions,
    caps: Caps,
    size: (u32, u32),
    presentation: Presentation,
    gpu: Gpu,
    root: impl FnOnce(&AppContext) -> El,
) -> Result<App, MountError> {
    let ctx = AppContext { caps: Rc::new(caps.clone()), options: Rc::new(options.clone()) };
    let transport = transport_mode(options.transport, &caps);
    let partial_emit = match options.partial_emission {
        Some(true) => Some(vexart_core::PartialEmit::default()),
        Some(false) => None,
        None => vexart_core::PartialEmit::from_env(),
    };
    let cfg = AppConfig { width: size.0, height: size.1, transport, presentation, gpu, partial_emit, full_frames_only: caps.tmux, frame_pacing: options.frame_pacing, ..AppConfig::default() };
    let theme = options.theme;
    let quit: Rc<Vec<String>> = Rc::new(options.quit.clone());
    let app = App::new(cfg, move || {
        sycamore_reactive::provide_context(ctx.clone());
        #[cfg(feature = "styled")]
        crate::theme::set_theme(match theme {
            ThemePreset::Dark => crate::theme::Theme::dark(),
            ThemePreset::Light => crate::theme::Theme::light(),
        });
        #[cfg(not(feature = "styled"))]
        let _ = theme;
        let view = root(&ctx);
        let quit = quit.clone();
        crate::ui::boxed().column().width(crate::pct(100.0)).height(crate::pct(100.0)).child(view).on_key(move |e: &mut Event| {
            if let EventKind::Key(k) = &e.kind {
                if quit.iter().any(|s| key_matches(s, k)) {
                    crate::host::request_quit();
                }
            }
        })
    })?;
    Ok(app)
}

/// Mount an app on the terminal and run it until it quits: detect the terminal, choose the
/// transport, enter raw mode, build the root view inside the app's reactive root, run the loop
/// and restore the terminal (also on panic and on SIGINT/SIGTERM/SIGHUP).
pub fn mount(options: AppOptions, root: impl FnOnce(&AppContext) -> El) -> Result<(), MountError> {
    let caps = infer_caps(&process_env);
    if unsafe { libc::isatty(1) } != 1 && !options.allow_non_tty {
        return Err(MountError::NotATerminal);
    }
    if let Some(s) = crate::term::size() {
        if (options.min_cols > 0 && s.cols < options.min_cols) || (options.min_rows > 0 && s.rows < options.min_rows) {
            return Err(MountError::TooSmall { cols: s.cols, rows: s.rows, need_cols: options.min_cols, need_rows: options.min_rows });
        }
    }
    let size = runtime::term_pixels().map(|(w, h, _, _)| (w, h)).unwrap_or(options.fallback_size);
    let mut app = build_app(&options, caps.clone(), size, Presentation::Stdout, Gpu::Eager, root)?;
    app.in_root(|| crate::host::set_title(&options.name));
    runtime::run(&mut app, term_options(&caps))?;
    Ok(())
}
