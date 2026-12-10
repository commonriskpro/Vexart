//! Reactivity glue over `sycamore-reactive` (signals, memos, effects; synchronous, single thread).
//!
//! A reactive prop is an effect that evaluates its closure (tracking the signals it reads)
//! and queues `(node, Change)`. Effects therefore never touch the tree while user code is
//! running (no re-entrancy, no `RefCell` around the tree); `App::frame` drains the queue and
//! `Tree::apply` marks exactly the affected node paint- or layout-dirty.

use crate::dynamic::Op;
use crate::tree::{Change, NodeId};
use std::cell::RefCell;

pub use sycamore_reactive::{
    create_child_scope, create_memo, create_reducer, create_root, create_selector, create_signal, on_cleanup, provide_context,
    provide_context_in_new_scope, try_use_context, use_context, use_context_or_else, use_current_scope, NodeHandle, ReadSignal, RootHandle,
    Signal,
};

/// Run `f` with the runtime's batch open: signal writes inside it propagate once, at the end.
/// Unlike the runtime's own `batch` the batch is closed when `f` panics (the panic then
/// continues), so a panic contained by an error boundary cannot leave reactivity frozen.
pub fn batch<T>(f: impl FnOnce() -> T) -> T {
    let mut caught = None;
    let out = sycamore_reactive::batch(|| match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(v) => Some(v),
        Err(payload) => {
            caught = Some(payload);
            None
        }
    });
    match (out, caught) {
        (Some(v), _) => v,
        (None, Some(payload)) => std::panic::resume_unwind(payload),
        (None, None) => unreachable!("a batch yields a value or a caught panic"),
    }
}

/// Run `f` without tracking the signals it reads. Restores tracking when `f` panics (the panic
/// then continues), like [`batch`].
pub fn untrack<T>(f: impl FnOnce() -> T) -> T {
    let mut caught = None;
    let out = sycamore_reactive::untrack(|| match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(v) => Some(v),
        Err(payload) => {
            caught = Some(payload);
            None
        }
    });
    match (out, caught) {
        (Some(v), _) => v,
        (None, Some(payload)) => std::panic::resume_unwind(payload),
        (None, None) => unreachable!("untrack yields a value or a caught panic"),
    }
}

/// A reactive effect: runs `f` now and again whenever a signal it read changes. Inside an
/// [`error_boundary`](crate::error::error_boundary) a panic in `f` is contained there (the
/// unwind stops inside the effect, never crossing the runtime's own frames).
///
/// The effect belongs to the app it was created in: whatever writes the signal, `f` runs with that
/// app's context current (see `ctx` (the per-app context)).
pub fn create_effect(mut f: impl FnMut() + 'static) {
    let owner = crate::ctx::current_weak();
    match crate::error::guard_for_new_closure() {
        None => sycamore_reactive::create_effect(move || crate::ctx::run_as(&owner, &mut f)),
        Some(b) => sycamore_reactive::create_effect(move || {
            crate::ctx::run_as(&owner, || crate::error::guarded(&b, crate::error::Source::Update, &mut f));
        }),
    }
}

/// Something an effect asks the app to do on the tree at the next frame.
pub enum Pending {
    /// Apply a property change to a node.
    Change(NodeId, Change),
    /// Structural change of a dynamic region (see `dynamic`).
    Op(Op),
    /// A keyboard-focus request (see `FocusOp`), applied after the frame's changes.
    Focus(FocusOp),
}

/// A focus request from component code, which has no `App`. The node is given by a cell filled
/// from `El::on_mount`, so the request can be queued before the node exists.
pub enum FocusOp {
    /// Confine focus to the subtree of the node (a dialog, a menu).
    Scope(std::rc::Rc<std::cell::Cell<Option<NodeId>>>),
    /// Leave the innermost focus scope, restoring the previous focus.
    Release,
    /// Focus the node.
    Focus(std::rc::Rc<std::cell::Cell<Option<NodeId>>>),
    /// Focus the first focusable node inside the node (or clear focus when it has none).
    FirstIn(std::rc::Rc<std::cell::Cell<Option<NodeId>>>),
    /// Focus the node when focus is lost (nothing focused, or the focused node was removed with
    /// an overlay): where a closed menu or popover hands focus back to its trigger.
    RestoreIfLost(std::rc::Rc<std::cell::Cell<Option<NodeId>>>),
    /// Clear keyboard focus.
    Clear,
    /// Scroll the node to an absolute offset.
    ScrollTo(std::rc::Rc<std::cell::Cell<Option<NodeId>>>, [f32; 2]),
    /// Scroll the node by a distance.
    ScrollBy(std::rc::Rc<std::cell::Cell<Option<NodeId>>>, [f32; 2]),
    /// Scroll the containers of the node so it is visible, with a padding.
    IntoView(std::rc::Rc<std::cell::Cell<Option<NodeId>>>, f32),
}

/// Queue a focus request.
pub fn push_focus(op: FocusOp) {
    QUEUE.with(|q| q.borrow_mut().push(Pending::Focus(op)));
}

/// The change queue of the current app (see `ctx` (the per-app context)).
static QUEUE: crate::ctx::Field<RefCell<Vec<Pending>>> = crate::ctx::Field(|c| &c.queue);

/// Bind `node`'s property to `f`: runs now (queueing the initial value) and again whenever a
/// signal it read changes.
pub fn bind<T: 'static>(node: NodeId, f: impl Fn() -> T + 'static, wrap: fn(T) -> Change) {
    create_effect(move || {
        let change = wrap(f());
        QUEUE.with(|q| q.borrow_mut().push(Pending::Change(node, change)));
    });
}

/// Queue one property change.
pub fn push_change(node: NodeId, change: Change) {
    QUEUE.with(|q| q.borrow_mut().push(Pending::Change(node, change)));
}

/// Queue a structural operation (from an effect of a dynamic region).
pub fn push_op(op: Op) {
    QUEUE.with(|q| q.borrow_mut().push(Pending::Op(op)));
}

/// Swap the pending items into `scratch` (which must be empty); both keep their capacity.
pub fn take_pending(scratch: &mut Vec<Pending>) {
    debug_assert!(scratch.is_empty());
    QUEUE.with(|q| std::mem::swap(&mut *q.borrow_mut(), scratch));
}

/// Number of queued pending operations.
pub fn pending_len() -> usize {
    QUEUE.with(|q| q.borrow().len())
}

/// A prop value: fixed, or recomputed from signals.
pub enum Reactive<T> {
    /// A fixed value.
    Static(T),
    /// A value recomputed from signals each time it is read.
    Dyn(Box<dyn Fn() -> T>),
}

/// Conversion of values and closures into a `Reactive` prop.
pub trait IntoReactive<T> {
    /// Wrap `self` as a static or dynamic prop.
    fn into_reactive(self) -> Reactive<T>;
}

// Closures. `Fn` traits are fundamental, so these do not overlap with the concrete impls below.
impl<T, F: Fn() -> T + 'static> IntoReactive<T> for F {
    fn into_reactive(self) -> Reactive<T> {
        Reactive::Dyn(Box::new(self))
    }
}

macro_rules! static_into_reactive {
    ($($t:ty),* $(,)?) => {$(
        impl IntoReactive<$t> for $t {
            fn into_reactive(self) -> Reactive<$t> { Reactive::Static(self) }
        }
    )*};
}

static_into_reactive!(
    f32,
    u16,
    [f32; 4],
    [f32; 2],
    Option<[f32; 2]>,
    vexart_core::Color,
    crate::style::Dim,
    crate::style::Dir,
    crate::style::Align,
    crate::style::Justify,
    crate::style::Border,
    crate::style::Overflow,
    [crate::style::Overflow; 2],
    crate::style::TextAlign,
    crate::style::WhiteSpace,
    crate::style::WordBreak,
    bool,
    Option<crate::style::LinearGradient>,
    Option<crate::style::GradientFill>,
    Option<crate::style::BoxShadow>,
    [Option<crate::style::BoxShadow>; crate::style::MAX_SHADOWS],
    Option<crate::style::Glow>,
    Option<crate::style::Transform>,
    Option<vexart_core::BackdropFilter>,
    Option<f32>,
    Option<[f32; 4]>,
    [Option<f32>; 2],
    Option<crate::style::Align>,
    i32,
    crate::media::Fit,
    String,
);

impl IntoReactive<String> for &str {
    fn into_reactive(self) -> Reactive<String> {
        Reactive::Static(self.to_owned())
    }
}

impl IntoReactive<crate::style::Dim> for f32 {
    fn into_reactive(self) -> Reactive<crate::style::Dim> {
        Reactive::Static(crate::style::Dim::Px(self))
    }
}

impl<T: Copy + 'static> IntoReactive<T> for Signal<T> {
    fn into_reactive(self) -> Reactive<T> {
        Reactive::Dyn(Box::new(move || self.get()))
    }
}

impl<T> IntoReactive<T> for Reactive<T> {
    fn into_reactive(self) -> Reactive<T> {
        self
    }
}

pub use crate::ctx::{Scope, ScopeGuard};
