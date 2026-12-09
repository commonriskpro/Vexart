//! Error containment: [`error_boundary`], the Rust counterpart of the TypeScript `ErrorBoundary`.
//!
//! A boundary owns a subtree. When something inside it fails, the subtree is destroyed (its
//! reactive scope is disposed, so every signal, effect, handler and timer it created goes with it),
//! a fallback view is shown in its place, the error is reported to the reporter
//! ([`set_reporter`]) and the rest of the app keeps running. The fallback gets a `retry`
//! callback that rebuilds the subtree from scratch.
//!
//! # Two mechanisms, and which one is primary
//!
//! 1. **`Result` (always available, primary).** `error_boundary` takes a *fallible* builder,
//!    `Fn() -> Result<El, E>`. An `Err` shows the fallback. This works in every build profile and
//!    involves no unwinding, so it is what library and application code should use for expected
//!    failures (bad input, a missing resource, a parse error). [`ErrorHandle::fail`] reports a
//!    failure from a later callback in the same way (a handler or timer that returned an `Err`).
//! 2. **Panics (where unwinding is enabled, which is the default and the workspace's release
//!    profile).** Rust has no exceptions: a panic is contained by `catch_unwind`, which only works
//!    when the program is built with `panic = "unwind"`. The workspace sets `unwind` for
//!    `--release` too (an owner decision of 2026-12-09: containment over the +16-19 % binary size),
//!    so a panic in a boundary's handler, effect, timer, task completion or builder shows the
//!    fallback in a shipped build as well. An application that builds with `panic = "abort"` gets
//!    a smaller binary and no panic containment: a panic then ends the process before any catch
//!    can run. [`CAN_CONTAIN_PANICS`] reports which one you got; with `abort` the boundary still
//!    handles every `Result` failure, only the panic safety net is absent. A panic that no
//!    boundary contains is not swallowed: the terminal is restored and the process exits (status
//!    101).
//!
//! # What is guarded
//!
//! Every user closure that this crate calls from inside a boundary's subtree: the builder
//! itself, handlers (`on_press`, `on_key`, ...), reactive props and `create_effect` bodies, the
//! builders of `show`/`each`, timers and task completions created there. The guard is installed
//! when the closure is created, and only if a boundary is live at that moment; with no boundary
//! nothing is wrapped (no per-node memory, no cost, and a panic stays fatal exactly as before).
//! Panics outside any boundary are not contained.
//!
//! # Why `AssertUnwindSafe` is sound here
//!
//! After a panic is caught the code that observed partial state is thrown away: the subtree's
//! scope is disposed and its nodes removed, so nothing built by the failed closure is read again.
//! What survives is (a) state the closure shared with the rest of the app (the same risk as any
//! `catch_unwind`: keep invariants in the subtree, or make the shared state tolerate a half-run
//! closure) and (b) the reactive runtime, which is why `reactive::batch` and `reactive::untrack`
//! are panic-safe wrappers: they restore the batch depth and the tracker while unwinding.
//! `create_memo` closures must not panic: the runtime has taken the callback out of its node
//! while it runs, so a panicking memo cannot be repaired from outside; derive fallible values
//! with `Result` instead. The engine itself (tree, layout, GPU) never runs inside a guard.

use crate::reactive::{create_signal, Signal};
use crate::ui::{boxed, El};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use sycamore_reactive::{on_cleanup, provide_context, try_use_context};

/// Whether a panic inside a boundary can be contained: `false` when the program is built with
/// `panic = "abort"` (not the workspace's profiles: they unwind), where only `Result` failures
/// reach the fallback.
pub const CAN_CONTAIN_PANICS: bool = cfg!(panic = "unwind");

/// Where a contained failure came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The boundary's builder returned `Err` or panicked.
    Build,
    /// A handler, reactive prop, effect, `show`/`each` builder, timer or task callback failed.
    Update,
}

/// A failure caught by a boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorInfo {
    /// The error's `Display` text, or the panic message.
    pub message: String,
    /// What was running.
    pub source: Source,
    /// The failure was a panic (`false`: a returned `Err`).
    pub panicked: bool,
}

/// What a fallback view calls to rebuild the failed subtree.
pub type Retry = Rc<dyn Fn()>;

type Reporter = Rc<dyn Fn(&ErrorInfo)>;

/// The boundary bookkeeping of one app.
#[derive(Default)]
pub(crate) struct State {
    live: Cell<usize>,
    reporter: RefCell<Option<Reporter>>,
}

static LIVE: crate::ctx::Field<Cell<usize>> = crate::ctx::Field(|c| &c.errors.live);
static REPORTER: crate::ctx::Field<RefCell<Option<Reporter>>> = crate::ctx::Field(|c| &c.errors.reporter);

/// Install the function called with every failure a boundary contains (logging, telemetry, a
/// toast). It runs inside the reactive root, on the app thread. Replaces the previous reporter.
pub fn set_reporter(f: impl Fn(&ErrorInfo) + 'static) {
    REPORTER.with(|r| *r.borrow_mut() = Some(Rc::new(f)));
}

/// A way to report a failure to the boundary around the code that called [`error_handle`]:
/// for a fallible callback (a handler that returned an `Err`) rather than a panic.
#[derive(Clone)]
pub struct ErrorHandle(Boundary);

impl ErrorHandle {
    /// Report `message` as a failed update: the boundary replaces its subtree with the fallback.
    pub fn fail(&self, message: impl std::fmt::Display) {
        self.0.fail(ErrorInfo { message: message.to_string(), source: Source::Update, panicked: false });
    }
}

/// The handle of the innermost live boundary around the current reactive scope, if any.
pub fn error_handle() -> Option<ErrorHandle> {
    current().map(ErrorHandle)
}

#[derive(Clone)]
pub(crate) struct Boundary(Rc<dyn Fn(ErrorInfo)>);

impl Boundary {
    fn fail(&self, info: ErrorInfo) {
        let reporter = REPORTER.with(|r| r.borrow().clone());
        if let Some(r) = reporter {
            r(&info);
        }
        (self.0)(info);
    }
}

/// The boundary guarding the current reactive scope. Cheap when no boundary is live.
pub(crate) fn current() -> Option<Boundary> {
    if LIVE.with(Cell::get) == 0 {
        return None;
    }
    try_use_context::<Boundary>()
}

/// [`current`] for installing a panic guard: `None` when panics cannot be contained anyway, so a
/// `panic = "abort"` build wraps nothing.
pub(crate) fn guard_for_new_closure() -> Option<Boundary> {
    if CAN_CONTAIN_PANICS {
        current()
    } else {
        None
    }
}

/// Run `f` under `boundary`: a panic is caught and reported as a failed `source`; `None` then.
/// Without unwinding there is nothing to catch and `f` just runs.
pub(crate) fn guarded<T>(boundary: &Boundary, source: Source, f: impl FnOnce() -> T) -> Option<T> {
    if !CAN_CONTAIN_PANICS {
        return Some(f());
    }
    match crate::term::catch(f) {
        Ok(v) => Some(v),
        Err(message) => {
            boundary.fail(ErrorInfo { message, source, panicked: true });
            None
        }
    }
}

/// An error boundary. `build` makes the subtree; if it returns `Err(e)` (or panics, where
/// [`CAN_CONTAIN_PANICS`]) the subtree is not shown and `fallback(&info, retry)` is shown instead.
/// The same happens when something inside the subtree fails later (see the module docs).
/// `retry()` discards the fallback and builds the subtree again.
///
/// The result is a wrapper box around the subtree or the fallback: size or place it like any
/// other element. For a builder that cannot fail, return `Ok::<_, std::convert::Infallible>(el)`.
pub fn error_boundary<E: std::fmt::Display + 'static>(
    build: impl Fn() -> Result<El, E> + 'static,
    fallback: impl Fn(&ErrorInfo, Retry) -> El + 'static,
) -> El {
    let failed: Signal<Option<Rc<ErrorInfo>>> = create_signal(None);
    let (build, fallback) = (Rc::new(build), Rc::new(fallback));
    let ok = crate::dynamic::show(
        move || failed.with(Option::is_none),
        move || {
            // Entering: later closures created in this scope find this boundary through the
            // context, and `LIVE` makes the lookup worth doing.
            let me = Boundary(Rc::new(move |info| {
                // The first failure wins; the subtree is already on its way out.
                if failed.with_untracked(Option::is_none) {
                    failed.set(Some(Rc::new(info)));
                }
            }));
            provide_context(me.clone());
            LIVE.with(|l| l.set(l.get() + 1));
            on_cleanup(|| LIVE.with(|l| l.set(l.get() - 1)));
            match guarded(&me, Source::Build, || build()) {
                Some(Ok(el)) => el,
                Some(Err(e)) => {
                    me.fail(ErrorInfo { message: e.to_string(), source: Source::Build, panicked: false });
                    boxed()
                }
                None => boxed(),
            }
        },
    );
    let shown = crate::dynamic::show(
        move || failed.with(Option::is_some),
        move || {
            let info = failed.get_clone_untracked().expect("shown only while failed");
            fallback(&info, Rc::new(move || failed.set(None)))
        },
    );
    boxed().children((ok, shown))
}
