//! An imperative handle on a scroll container: the counterpart of the TypeScript
//! `createScrollHandle`. Attach it to an element, then scroll it from any handler, and read its
//! position as signals.
//!
//! ```no_run
//! use vexart_rs::scroll::ScrollHandle;
//! use vexart_rs::style::px;
//! use vexart_rs::{boxed, text};
//!
//! // Inside a view (a reactive root):
//! let handle = ScrollHandle::new();
//! let list = handle.attach(boxed().scroll_y().height(px(100.0)).child(text("row")));
//! handle.scroll_to(0.0, 40.0); // applied at the next frame
//! let _ = (list, handle.y());
//! ```

use crate::reactive::{create_signal, push_focus, FocusOp, ReadSignal, Signal};
use crate::tree::{NodeId, Tree};
use crate::ui::El;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

pub(crate) struct Inner {
    pub(crate) node: Rc<Cell<Option<NodeId>>>,
    x: Signal<f32>,
    y: Signal<f32>,
    max_x: Signal<f32>,
    max_y: Signal<f32>,
}

/// The live scroll handles of one app.
#[derive(Default)]
pub(crate) struct State(RefCell<Vec<Weak<Inner>>>);

static LIVE: crate::ctx::Field<RefCell<Vec<Weak<Inner>>>> = crate::ctx::Field(|c| &c.scroll.0);

/// Controls and position of one scroll container.
#[derive(Clone)]
pub struct ScrollHandle {
    inner: Rc<Inner>,
}

impl Default for ScrollHandle {
    fn default() -> Self {
        Self::new()
    }
}

impl ScrollHandle {
    /// A handle not yet attached to an element.
    pub fn new() -> Self {
        let inner = Rc::new(Inner {
            node: Rc::new(Cell::new(None)),
            x: create_signal(0.0),
            y: create_signal(0.0),
            max_x: create_signal(0.0),
            max_y: create_signal(0.0),
        });
        LIVE.with_borrow_mut(|l| {
            l.retain(|w| w.strong_count() > 0);
            l.push(Rc::downgrade(&inner));
        });
        Self { inner }
    }

    /// Bind the handle to `el` (which should scroll: [`El::scroll_y`] or [`El::scroll_x`]).
    pub fn attach(&self, el: El) -> El {
        let node = self.inner.node.clone();
        el.on_mount(move |id| node.set(Some(id)))
    }

    /// Scroll to the offset `(x, y)` pixels, clamped to the content, at the next frame.
    pub fn scroll_to(&self, x: f32, y: f32) {
        push_focus(FocusOp::ScrollTo(self.inner.node.clone(), [x, y]));
    }

    /// Scroll by `(dx, dy)` pixels at the next frame.
    pub fn scroll_by(&self, dx: f32, dy: f32) {
        push_focus(FocusOp::ScrollBy(self.inner.node.clone(), [dx, dy]));
    }

    /// Scroll the containers around the attached element so that it is visible, keeping `pad`
    /// pixels to the edge (attach the handle to the element to reveal, not to the container).
    pub fn scroll_into_view(&self, pad: f32) {
        push_focus(FocusOp::IntoView(self.inner.node.clone(), pad));
    }

    /// Horizontal offset in pixels (tracked).
    pub fn x(&self) -> ReadSignal<f32> {
        *self.inner.x
    }

    /// Vertical offset in pixels (tracked).
    pub fn y(&self) -> ReadSignal<f32> {
        *self.inner.y
    }

    /// The furthest horizontal offset (content width minus viewport; tracked).
    pub fn max_x(&self) -> ReadSignal<f32> {
        *self.inner.max_x
    }

    /// The furthest vertical offset (tracked).
    pub fn max_y(&self) -> ReadSignal<f32> {
        *self.inner.max_y
    }
}

/// Publish the offsets of every live handle (called by the app after each update, inside the
/// reactive root).
pub(crate) fn publish(tree: &Tree) {
    LIVE.with_borrow(|live| {
        for inner in live.iter().filter_map(Weak::upgrade) {
            let Some(id) = inner.node.get().filter(|&n| tree.node(n).is_some()) else { continue };
            let (off, max) = (tree.scroll_offset(id), tree.scroll_max_of(id));
            if inner.x.get_untracked() != off[0] {
                inner.x.set(off[0]);
            }
            if inner.y.get_untracked() != off[1] {
                inner.y.set(off[1]);
            }
            if inner.max_x.get_untracked() != max[0] {
                inner.max_x.set(max[0]);
            }
            if inner.max_y.get_untracked() != max[1] {
                inner.max_y.set(max[1]);
            }
        }
    });
}
