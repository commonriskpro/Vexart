//! The overlay stack: which floating layer (dialog, popover, menu, tooltip) owns the Escape key.
//!
//! Every overlay registers itself while it is open and leaves when its reactive scope is
//! destroyed (`on_cleanup`), so acquire and release are balanced by construction, however the
//! overlay closes (a model write, its trigger being removed, the whole view being disposed).
//! The most recently opened overlay is the top of the stack. When Escape reaches the app and no
//! focused handler consumed it (`stop_propagation` / `prevent_default`), only the **top**
//! overlay reacts: its close callback runs and the key is consumed. An overlay registered with
//! `escape: false` (a modal dialog that must be answered) still sits on the stack and swallows
//! the key, so nothing beneath it closes by accident.
//!
//! Focus returns to what had it when an overlay closes: a dialog or a focus-trapping popover
//! releases its focus scope (see `FocusOp::Scope`), and a menu whose focused item was destroyed
//! hands focus back to its trigger (`FocusOp::RestoreIfLost`).
//!
//! Toasts are deliberately not on the stack: they are notifications that expire on their own and
//! let the pointer through, so Escape inside a dialog must not dismiss a toast first.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

struct Entry {
    id: u64,
    escape: bool,
    close: Rc<dyn Fn()>,
}

/// The overlay stack of one app.
#[derive(Default)]
pub(crate) struct State {
    stack: RefCell<Vec<Entry>>,
    next: Cell<u64>,
}

static STACK: crate::ctx::Field<RefCell<Vec<Entry>>> = crate::ctx::Field(|c| &c.overlay.stack);
static NEXT: crate::ctx::Field<Cell<u64>> = crate::ctx::Field(|c| &c.overlay.next);

/// Put an overlay on top of the stack for the lifetime of the current reactive scope.
/// `close` is called when Escape reaches the overlay while it is the top one and `escape` is
/// `true`. Must be called inside the scope that builds the overlay's content (a `show` builder).
pub fn register(escape: bool, close: impl Fn() + 'static) {
    let id = NEXT.with(|n| {
        let id = n.get();
        n.set(id + 1);
        id
    });
    STACK.with(|s| s.borrow_mut().push(Entry { id, escape, close: Rc::new(close) }));
    crate::reactive::on_cleanup(move || STACK.with(|s| s.borrow_mut().retain(|e| e.id != id)));
}

/// Number of open overlays.
pub fn depth() -> usize {
    STACK.with(|s| s.borrow().len())
}

/// Offer Escape to the top overlay. Returns whether an overlay consumed the key. Called by the
/// app after focused handlers declined it; the close callback runs inside the reactive root.
pub(crate) fn escape() -> Option<Rc<dyn Fn()>> {
    STACK.with(|s| s.borrow().last().map(|e| if e.escape { e.close.clone() } else { Rc::new(|| {}) as Rc<dyn Fn()> }))
}
