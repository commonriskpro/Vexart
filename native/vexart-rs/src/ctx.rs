//! The per-[`App`](crate::App) context: the state the free-function component API (hooks, timers,
//! overlays, fonts, tasks, host requests, the theme, error boundaries, the reactive change
//! queue) keeps for one app.
//!
//! The component API is made of free functions (`timers::set_timeout`, `hooks::focused`,
//! `overlay::register`, ...) so that a view or handler needs no handle to the `App`. They read the
//! *current context*: a thread-local pointer that every `App` entry point installs for its duration
//! with an [`Entered`] guard, and restores when it ends (guards nest: an entry point of app B
//! called from a handler of app A puts A's context back when it returns, also when it unwinds).
//! Two apps on one thread therefore each see only their own state, with nothing shared and nothing
//! to reset between them.
//!
//! The entry points are the code the app runs: [`App::new`](crate::App::new) (the view closure),
//! `update`, `frame`, `feed`, `dispatch_input`, `resize`, `in_root` and the other methods that run
//! user code, and the app's `Drop` (disposing the root runs cleanups that touch this state).
//!
//! Using the API with no context installed (outside any of those, on another thread, or with
//! handles that outlived their app) panics with a message that says so: a defined failure, never
//! a stale read. Signals follow the same rule through the reactive runtime: a signal whose app was
//! dropped is disposed, and reading or writing it panics with the runtime's `signal was disposed`.
//! Reactive effects belong to the app that created them: [`create_effect`](crate::reactive::create_effect)
//! remembers the creating app and runs the body with that app's context current, so a signal written
//! from another app's handler (or from a test, outside any entry point) still queues its changes on the
//! right app.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// All per-app state. Created inside the app's reactive root (the signals it holds are owned by
/// that root and disposed with it).
pub(crate) struct Ctx {
    me: Weak<Ctx>,
    pub(crate) queue: RefCell<Vec<crate::reactive::Pending>>,
    pub(crate) errors: crate::error::State,
    pub(crate) host: crate::host::State,
    pub(crate) scroll: crate::scroll::State,
    pub(crate) hooks: crate::hooks::State,
    pub(crate) tasks: crate::tasks::Tasks,
    pub(crate) overlay: crate::overlay::State,
    pub(crate) timers: RefCell<crate::timers::Timers>,
    pub(crate) frames: RefCell<crate::frames::Frames>,
    pub(crate) fonts: crate::fonts::State,
    #[cfg(feature = "styled")]
    pub(crate) theme: crate::reactive::Signal<crate::theme::Theme>,
    #[cfg(feature = "devtools")]
    pub(crate) exposed: RefCell<Vec<(String, crate::devtools::Reader)>>,
    #[cfg(feature = "hot-restart")]
    pub(crate) persist: RefCell<crate::persist::Store>,
}

impl Ctx {
    /// A fresh context. Must run inside the app's reactive root.
    pub(crate) fn new() -> Rc<Ctx> {
        Rc::new_cyclic(|me| Ctx {
            me: me.clone(),
            queue: RefCell::new(Vec::new()),
            errors: Default::default(),
            host: Default::default(),
            scroll: Default::default(),
            hooks: crate::hooks::State::new(),
            tasks: Default::default(),
            overlay: Default::default(),
            timers: RefCell::new(Default::default()),
            frames: RefCell::new(Default::default()),
            fonts: Default::default(),
            #[cfg(feature = "styled")]
            theme: crate::reactive::create_signal(crate::theme::Theme::dark()),
            #[cfg(feature = "devtools")]
            exposed: RefCell::new(Vec::new()),
            #[cfg(feature = "hot-restart")]
            persist: RefCell::new(Default::default()),
        })
    }
}

thread_local! {
    static CURRENT: Cell<*const Ctx> = const { Cell::new(std::ptr::null()) };
}

/// Keeps a context current until dropped; restores the previous one (also while unwinding).
pub(crate) struct Entered {
    prev: *const Ctx,
    // Keeps the context alive for as long as the pointer to it is installed.
    _ctx: Rc<Ctx>,
}

/// Make `ctx` the current context until the guard is dropped.
pub(crate) fn enter(ctx: &Rc<Ctx>) -> Entered {
    let prev = CURRENT.with(|c| c.replace(Rc::as_ptr(ctx)));
    Entered { prev, _ctx: ctx.clone() }
}

impl Drop for Entered {
    fn drop(&mut self) {
        CURRENT.with(|c| c.set(self.prev));
    }
}

/// The current context, as a handle an effect keeps to find its app again (`None` outside any app).
pub(crate) fn current_weak() -> Option<Weak<Ctx>> {
    let p = CURRENT.with(Cell::get);
    // SAFETY: as in `with`.
    (!p.is_null()).then(|| unsafe { &*p }.me.clone())
}

/// Run `f` with `owner` current: the app that created a reactive computation owns what it does, so
/// a signal written from anywhere (another app's handler, a test) still queues the change on the app
/// the effect belongs to. Free when `owner` already is current.
#[inline]
pub(crate) fn run_as<R>(owner: &Option<Weak<Ctx>>, f: impl FnOnce() -> R) -> R {
    let Some(owner) = owner else { return f() };
    if std::ptr::eq(owner.as_ptr(), CURRENT.with(Cell::get)) {
        return f();
    }
    match owner.upgrade() {
        Some(ctx) => {
            let _entered = enter(&ctx);
            f()
        }
        // The app is gone; so is the effect (its root was disposed with it).
        None => f(),
    }
}

#[cold]
#[inline(never)]
#[track_caller]
fn no_app() -> ! {
    panic!(
        "vexart: no App is current on this thread. The component API (timers, overlays, hooks, fonts, \
         tasks, theme, host requests) belongs to an App and works only in code the App runs: the view \
         closure, handlers, effects, timers, task completions, or inside `App::in_root`. This call was \
         made outside of those (another thread, or after the App was dropped)."
    )
}

/// Run `f` with the current context. Panics (see the module docs) when none is installed.
#[track_caller]
pub(crate) fn with<R>(f: impl FnOnce(&Ctx) -> R) -> R {
    let p = CURRENT.with(Cell::get);
    if p.is_null() {
        no_app();
    }
    // SAFETY: a non-null CURRENT was installed by `enter`, whose guard holds an `Rc` to the context
    // and clears the pointer (restoring the previous one) before it releases it; the guard lives on
    // the stack of an entry point that is still running, and `Ctx` is not `Send`.
    f(unsafe { &*p })
}

/// A field of the current context, named by a `static` in the module that owns the state, so that
/// the module's code reads `QUEUE.with(|q| ...)` as it did when the state was a thread-local.
pub(crate) struct Field<T: 'static>(pub(crate) fn(&Ctx) -> &T);

impl<T> Field<T> {
    /// Run `f` on the field of the current context.
    #[track_caller]
    pub(crate) fn with<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        with(|c| f((self.0)(c)))
    }
}

impl<T> Field<RefCell<T>> {
    /// `RefCell::borrow` of the field.
    #[track_caller]
    pub(crate) fn with_borrow<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        with(|c| f(&(self.0)(c).borrow()))
    }

    /// `RefCell::borrow_mut` of the field.
    #[track_caller]
    pub(crate) fn with_borrow_mut<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        with(|c| f(&mut (self.0)(c).borrow_mut()))
    }
}

/// A reactive root with a context of its own, for code that drives a [`Tree`](crate::Tree) without an
/// [`App`](crate::App) (tests, tools): the free-function component API and the change queue work
/// inside [`Scope::new`]'s closure, inside [`Scope::run_in`], and while an [`Scope::enter`] guard is held.
pub struct Scope {
    ctx: Rc<Ctx>,
    root: sycamore_reactive::RootHandle,
}

/// Keeps a [`Scope`] current until dropped.
pub struct ScopeGuard(#[allow(dead_code)] Entered);

impl Scope {
    /// Create the root and its context and run `f` inside them.
    pub fn new(f: impl FnOnce()) -> Scope {
        let mut made = None;
        let root = sycamore_reactive::create_root(|| made = Some(Ctx::new()));
        let ctx = made.expect("create_root runs its closure");
        let scope = Scope { ctx, root };
        scope.run_in(f);
        scope
    }

    /// Run `f` in the scope's root with its context current.
    pub fn run_in<T>(&self, f: impl FnOnce() -> T) -> T {
        let _entered = enter(&self.ctx);
        self.root.run_in(f)
    }

    /// Make the scope's context current until the guard is dropped.
    pub fn enter(&self) -> ScopeGuard {
        ScopeGuard(enter(&self.ctx))
    }

    /// Dispose the root (its cleanups run with the context current).
    pub fn dispose(self) {
        let _entered = enter(&self.ctx);
        self.root.dispose();
    }
}
