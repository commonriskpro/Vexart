//! Engine-level hooks: the counterparts of the TypeScript engine's `useTerminalDimensions`,
//! `onInput` / `useKeyboard` / `useMouse` / `useInput`, `focusedId` / `setFocus` / `clearFocus` /
//! `pushFocusScope` / `useFocus` and the selection API.
//!
//! The hooks are free functions over the state of the current app (like the theme signal, see
//! `ctx` (the per-app context)): its signals live in the app's reactive root and the app updates them as input,
//! resizes and focus changes happen, so any view or handler can read them without a handle to
//! the `App`.

#![allow(clippy::type_complexity)]

use crate::events::{Input, KeyEvent, Mods, MouseEvent, MouseKind};
use crate::reactive::{create_signal, on_cleanup, push_focus, FocusOp, ReadSignal, Signal};
use crate::tree::NodeId;
use crate::ui::El;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

// ---- terminal dimensions ----

/// Terminal size: cells and pixels.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TerminalSize {
    /// Columns.
    pub cols: u16,
    /// Rows.
    pub rows: u16,
    /// Width in pixels (the frame width).
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

/// The hook state of one app. The signals are created in the app's reactive root and disposed with it.
pub(crate) struct State {
    dims: Signal<TerminalSize>,
    focused: Signal<Option<NodeId>>,
    key: Signal<Option<KeyEvent>>,
    mods: Signal<Mods>,
    pointer: Signal<Pointer>,
    last: Signal<Option<Input>>,
    subs: RefCell<Vec<(u64, Rc<dyn Fn(&Input) -> bool>)>>,
    next: Cell<u64>,
    // Which input state hooks were ever used: the others cost nothing per event.
    used: Cell<u8>,
    selection: Signal<Option<TextSelection>>,
}

impl State {
    /// Must run inside the app's reactive root.
    pub(crate) fn new() -> State {
        State {
            dims: create_signal(TerminalSize::default()),
            focused: create_signal(None),
            key: create_signal(None),
            mods: create_signal(Mods::NONE),
            pointer: create_signal(Pointer::default()),
            last: create_signal(None),
            subs: RefCell::new(Vec::new()),
            next: Cell::new(1),
            used: Cell::new(0),
            selection: create_signal(None),
        }
    }
}

use crate::ctx::Field;
static DIMS: Field<Signal<TerminalSize>> = Field(|c| &c.hooks.dims);
static FOCUSED: Field<Signal<Option<NodeId>>> = Field(|c| &c.hooks.focused);
static KEY: Field<Signal<Option<KeyEvent>>> = Field(|c| &c.hooks.key);
static MODS: Field<Signal<Mods>> = Field(|c| &c.hooks.mods);
static POINTER: Field<Signal<Pointer>> = Field(|c| &c.hooks.pointer);
static LAST: Field<Signal<Option<Input>>> = Field(|c| &c.hooks.last);
static SUBS: Field<RefCell<Vec<(u64, Rc<dyn Fn(&Input) -> bool>)>>> = Field(|c| &c.hooks.subs);
static NEXT: Field<Cell<u64>> = Field(|c| &c.hooks.next);
static USED: Field<Cell<u8>> = Field(|c| &c.hooks.used);
static SELECTION: Field<Signal<Option<TextSelection>>> = Field(|c| &c.hooks.selection);

/// The terminal size as a signal, updated on every resize (`useTerminalDimensions`).
pub fn use_terminal_dimensions() -> ReadSignal<TerminalSize> {
    DIMS.with(|s| **s)
}

pub(crate) fn set_dimensions(size: TerminalSize) {
    DIMS.with(|s| {
        if s.get_untracked() != size {
            s.set(size)
        }
    });
}

// ---- input subscription ----

const KEYBOARD: u8 = 1;
const MOUSE: u8 = 2;
const LAST_INPUT: u8 = 4;

fn mark_used(bit: u8) {
    USED.with(|u| u.set(u.get() | bit));
}

/// A registered input subscriber; `cancel` removes it (it is also removed when the scope that
/// registered it is disposed).
#[derive(Clone, Copy, Debug)]
pub struct Subscription(u64);

impl Subscription {
    /// Stop receiving input.
    pub fn cancel(self) {
        SUBS.with(|s| s.borrow_mut().retain(|(id, _)| *id != self.0));
    }
}

/// Subscribe to every input event before the tree sees it (`onInput`). Return `true` to consume
/// the event (the focused node and its ancestors then never see it). Inside a reactive scope the
/// subscription ends with the scope.
pub fn on_input(f: impl Fn(&Input) -> bool + 'static) -> Subscription {
    let id = NEXT.with(|n| {
        let v = n.get();
        n.set(v + 1);
        v
    });
    SUBS.with(|s| s.borrow_mut().push((id, Rc::new(f))));
    let sub = Subscription(id);
    on_cleanup(move || sub.cancel());
    sub
}

/// Run the subscribers and the state hooks for `input`; `true` when a subscriber consumed it.
pub(crate) fn dispatch(input: &Input) -> bool {
    let used = USED.with(Cell::get);
    match input {
        Input::Key(k) if used & KEYBOARD != 0 => {
            KEY.with(|s| s.set(Some(*k)));
            MODS.with(|s| s.set(k.mods));
        }
        Input::Mouse(m) if used & MOUSE != 0 => POINTER.with(|s| {
            let mut p = s.get_untracked();
            p.x = m.x;
            p.y = m.y;
            p.mods = m.mods;
            match m.kind {
                MouseKind::Down(_) => p.down = true,
                MouseKind::Up(_) => p.down = false,
                _ => {}
            }
            s.set(p);
        }),
        _ => {}
    }
    if used & LAST_INPUT != 0 {
        LAST.with(|s| s.set(Some(input.clone())));
    }
    let subs: Vec<Rc<dyn Fn(&Input) -> bool>> = SUBS.with(|s| s.borrow().iter().map(|(_, f)| f.clone()).collect());
    // Every subscriber sees the event (no short circuit), even after one consumed it.
    #[allow(clippy::unnecessary_fold)]
    subs.iter().fold(false, |taken, f| f(input) || taken)
}

/// The last key pressed and the modifiers it carried (`useKeyboard`).
#[derive(Clone, Copy)]
pub struct Keyboard {
    /// The last key event.
    pub key: ReadSignal<Option<KeyEvent>>,
    /// Modifiers of the last key event.
    pub mods: ReadSignal<Mods>,
}

impl Keyboard {
    /// Whether the last key event was `key` (tracked).
    pub fn pressed(&self, key: crate::events::Key) -> bool {
        self.key.get().is_some_and(|k| k.key == key)
    }
}

/// Pointer state.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Pointer {
    /// Frame x in pixels.
    pub x: f32,
    /// Frame y in pixels.
    pub y: f32,
    /// A button is held.
    pub down: bool,
    /// Modifiers of the last mouse event.
    pub mods: Mods,
}

/// Keyboard state as signals (`useKeyboard`).
pub fn use_keyboard() -> Keyboard {
    mark_used(KEYBOARD);
    Keyboard { key: KEY.with(|s| **s), mods: MODS.with(|s| **s) }
}

/// Pointer position and button state as a signal (`useMouse`).
pub fn use_mouse() -> ReadSignal<Pointer> {
    mark_used(MOUSE);
    POINTER.with(|s| **s)
}

/// The last input event of any kind as a signal (`useInput`).
pub fn use_input() -> ReadSignal<Option<Input>> {
    mark_used(LAST_INPUT);
    LAST.with(|s| **s)
}

// ---- focus ----

/// The focused node as a signal (`focusedId`); `None` when nothing has focus.
pub fn focused() -> ReadSignal<Option<NodeId>> {
    FOCUSED.with(|s| **s)
}

pub(crate) fn set_focused(id: Option<NodeId>) {
    FOCUSED.with(|s| {
        if s.get_untracked() != id {
            s.set(id)
        }
    });
}

/// Take focus away from whatever has it (`clearFocus`), at the next frame.
pub fn clear_focus() {
    push_focus(FocusOp::Clear);
}

/// Confine keyboard focus to the subtree of the element built by `use_focus().attach` /
/// [`FocusHandle::scope`] (`pushFocusScope`).
pub fn release_focus_scope() {
    push_focus(FocusOp::Release);
}

/// A focusable element's focus state and controls (`useFocus`).
#[derive(Clone)]
pub struct FocusHandle {
    /// The element has keyboard focus (tracked).
    pub focused: Signal<bool>,
    node: Rc<Cell<Option<NodeId>>>,
}

/// Make an element focusable and track its focus: `let f = use_focus(); boxed().apply(...)`.
pub fn use_focus() -> FocusHandle {
    FocusHandle { focused: create_signal(false), node: Rc::new(Cell::new(None)) }
}

impl FocusHandle {
    /// Wire `el`: focusable, with `focused` following it.
    pub fn attach(&self, el: El) -> El {
        let (f1, f2, node) = (self.focused, self.focused, self.node.clone());
        el.focusable().on_focus(move |_| f1.set(true)).on_blur(move |_| f2.set(false)).on_mount(move |id| node.set(Some(id)))
    }

    /// Move focus to the element (at the next frame).
    pub fn focus(&self) {
        push_focus(FocusOp::Focus(self.node.clone()));
    }

    /// Confine focus to the element's subtree until [`release_focus_scope`] (`pushFocusScope`).
    pub fn scope(&self) {
        push_focus(FocusOp::Scope(self.node.clone()));
    }
}

// ---- selection ----

/// A position in the text of one node: `offset` characters in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextPoint {
    /// The text node.
    pub node: NodeId,
    /// Characters before the point (`0..=` the node's character count).
    pub offset: usize,
}

/// A selected range of text between two points, in the DOM's terms: where it was anchored and
/// where it extends to (`head`, which may come before `anchor` in the document). The points may be
/// in the same text node or in different ones; the text between them, in every text node the
/// range crosses, is selected. The app orders the two by document (tree) position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextSelection {
    /// Where the selection was started.
    pub anchor: TextPoint,
    /// Where it extends to.
    pub head: TextPoint,
}

impl TextSelection {
    /// `Some((node, first, one_past_last))` when both points are in one node.
    pub fn within_node(&self) -> Option<(NodeId, usize, usize)> {
        let (a, b) = (self.anchor, self.head);
        (a.node == b.node).then(|| (a.node, a.offset.min(b.offset), a.offset.max(b.offset)))
    }
}

/// The current selection as a signal (`selectionSignal`).
pub fn selection() -> ReadSignal<Option<TextSelection>> {
    SELECTION.with(|s| **s)
}

/// Select characters `start..end` of one text node (`setSelection`). The range is painted and
/// [`crate::App::selected_text`] returns its text; the endpoints may be given in either order.
pub fn set_selection(node: NodeId, start: usize, end: usize) {
    let (start, end) = (start.min(end), start.max(end));
    SELECTION.with(|s| s.set(Some(TextSelection { anchor: TextPoint { node, offset: start }, head: TextPoint { node, offset: end } })));
}

/// Select from `a` to `b`, which may be in different text nodes (in either order).
pub fn set_selection_range(a: TextPoint, b: TextPoint) {
    SELECTION.with(|s| s.set(Some(TextSelection { anchor: a, head: b })));
}

/// Forget the selection (`clearSelection`).
pub fn clear_selection() {
    SELECTION.with(|s| s.set(None));
}

/// The mouse events of an input, if it is one (a helper for subscribers).
pub fn as_mouse(input: &Input) -> Option<&MouseEvent> {
    match input {
        Input::Mouse(m) => Some(m),
        _ => None,
    }
}
