//! Reactivity glue over `sycamore-reactive` (signals, memos, effects; synchronous, single thread).
//!
//! A reactive prop is an effect that evaluates its closure (tracking the signals it reads)
//! and queues `(node, Change)`. Effects therefore never touch the tree while user code is
//! running (no re-entrancy, no `RefCell` around the tree); `App::frame` drains the queue and
//! `Tree::apply` marks exactly the affected node paint- or layout-dirty.

use crate::tree::{Change, NodeId};
use std::cell::RefCell;

pub use sycamore_reactive::{batch, create_effect, create_memo, create_selector, create_signal, create_root, RootHandle, Signal, ReadSignal};

thread_local! {
    static QUEUE: RefCell<Vec<(NodeId, Change)>> = const { RefCell::new(Vec::new()) };
}

/// Bind `node`'s property to `f`: runs now (queueing the initial value) and again whenever a
/// signal it read changes.
pub fn bind<T: 'static>(node: NodeId, f: impl Fn() -> T + 'static, wrap: fn(T) -> Change) {
    create_effect(move || {
        let change = wrap(f());
        QUEUE.with(|q| q.borrow_mut().push((node, change)));
    });
}

/// Swap the pending changes into `scratch` (which must be empty); both keep their capacity.
pub fn take_pending(scratch: &mut Vec<(NodeId, Change)>) {
    debug_assert!(scratch.is_empty());
    QUEUE.with(|q| std::mem::swap(&mut *q.borrow_mut(), scratch));
}

pub fn pending_len() -> usize {
    QUEUE.with(|q| q.borrow().len())
}

/// A prop value: fixed, or recomputed from signals.
pub enum Reactive<T> {
    Static(T),
    Dyn(Box<dyn Fn() -> T>),
}

pub trait IntoReactive<T> {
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
    vexart_core::Color,
    crate::style::Dim,
    crate::style::Dir,
    crate::style::Align,
    crate::style::Justify,
    crate::style::Border,
    Option<crate::style::LinearGradient>,
    Option<crate::style::BoxShadow>,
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
