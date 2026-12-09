//! Parsed terminal input and the events handlers receive.
//!
//! `Input` is what the byte parser (`input`) produces; `Event` is what a node handler sees
//! while the app dispatches an input (or a derived event such as a press or a hover change)
//! to the target and then up through its ancestors.

use crate::tree::NodeId;
use std::rc::Rc;

/// Modifier keys held during a key or mouse input.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Mods {
    /// Shift held.
    pub shift: bool,
    /// Alt (Option) held.
    pub alt: bool,
    /// Ctrl held.
    pub ctrl: bool,
    /// Meta (Super / Cmd) held.
    pub meta: bool,
}

impl Mods {
    /// No modifier held.
    pub const NONE: Mods = Mods { shift: false, alt: false, ctrl: false, meta: false };

    /// From the terminal's `1 + bitmask` modifier parameter (shift 1, alt 2, ctrl 4, super 8).
    pub fn from_param(param: u32) -> Mods {
        let m = param.saturating_sub(1);
        Mods { shift: m & 1 != 0, alt: m & 2 != 0, ctrl: m & 4 != 0, meta: m & 8 != 0 }
    }
}

/// A key, independent of its modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// A printable character (a space is `Char(' ')`).
    Char(char),
    /// Enter / Return.
    Enter,
    /// Shift+Tab is `Tab` with `mods.shift`.
    Tab,
    /// Escape.
    Escape,
    /// Backspace.
    Backspace,
    /// Forward delete.
    Delete,
    /// Insert.
    Insert,
    /// Left arrow.
    Left,
    /// Right arrow.
    Right,
    /// Up arrow.
    Up,
    /// Down arrow.
    Down,
    /// Home.
    Home,
    /// End.
    End,
    /// Page Up.
    PageUp,
    /// Page Down.
    PageDown,
    /// Function key by number (`F(1)` is F1).
    F(u8),
}

/// A key press together with the modifiers held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyEvent {
    /// The key pressed.
    pub key: Key,
    /// Modifiers held while it was pressed.
    pub mods: Mods,
}

/// A mouse button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    /// Primary button.
    Left,
    /// Wheel / middle button.
    Middle,
    /// Secondary button.
    Right,
}

/// What a mouse input did.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MouseKind {
    /// A button was pressed.
    Down(Button),
    /// A button was released.
    Up(Button),
    /// The pointer moved.
    Move,
    /// Wheel ticks: `dy` positive scrolls the content down (towards its end).
    Wheel {
        /// Horizontal ticks.
        dx: f32,
        /// Vertical ticks.
        dy: f32,
    },
}

/// A mouse input at a pointer position.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MouseEvent {
    /// What happened.
    pub kind: MouseKind,
    /// Target pixels.
    pub x: f32,
    /// Vertical position, in target pixels.
    pub y: f32,
    /// Modifiers held during the input.
    pub mods: Mods,
}

/// One parsed unit of terminal input.
#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    /// A key press.
    Key(KeyEvent),
    /// A mouse input.
    Mouse(MouseEvent),
    /// Pasted text (bracketed paste).
    Paste(String),
    /// The terminal window gained (`true`) or lost focus.
    Focus(bool),
    /// The terminal was resized.
    Resize,
}

/// What happened to a node, as seen by its handler.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EventKind<'a> {
    /// Mouse button released over the node it was pressed on (or Enter/Space on a focused node).
    Press {
        /// Pointer x, in target pixels.
        x: f32,
        /// Pointer y, in target pixels.
        y: f32,
        /// The button involved.
        button: Button,
    },
    /// Mouse button pressed over the node.
    MouseDown {
        /// Pointer x, in target pixels.
        x: f32,
        /// Pointer y, in target pixels.
        y: f32,
        /// The button involved.
        button: Button,
    },
    /// Mouse button released over the node.
    MouseUp {
        /// Pointer x, in target pixels.
        x: f32,
        /// Pointer y, in target pixels.
        y: f32,
        /// The button involved.
        button: Button,
    },
    /// The pointer entered the node or one of its descendants (does not bubble).
    Enter,
    /// The pointer left the node and all its descendants (does not bubble).
    Leave,
    /// The pointer moved over the node or one of its descendants (bubbles). Not sent while a
    /// node holds the pointer capture (that node gets `Drag` instead).
    Move {
        /// Pointer x, in frame pixels.
        x: f32,
        /// Pointer y, in frame pixels.
        y: f32,
    },
    /// The pointer arrived on this node (the deepest one under it) from another node or from
    /// outside the frame (bubbles, like the DOM's `mouseover`; `Enter` does not).
    Over,
    /// The pointer left this node (the deepest one under it) for another node (bubbles, like
    /// the DOM's `mouseout`; `Leave` does not).
    Out,
    /// A key press on the focused node.
    Key(KeyEvent),
    /// Pasted text delivered to the focused node.
    Paste(&'a str),
    /// A wheel tick over the node (after the default scrolling took place, if any).
    Scroll {
        /// Horizontal ticks.
        dx: f32,
        /// Vertical ticks.
        dy: f32,
    },
    /// The pointer moved while this node holds the pointer capture (`Event::capture_pointer`).
    Drag {
        /// Pointer x, in target pixels.
        x: f32,
        /// Pointer y, in target pixels.
        y: f32,
    },
    /// The node gained / lost keyboard focus (does not bubble).
    Focus,
    /// The node lost keyboard focus.
    Blur,
}

/// Layout and text queries a handler may make while it runs (the tree is not otherwise
/// reachable from handlers): the rectangle of a node and the character index under a pointer x.
pub trait Probe {
    /// The node's rectangle in frame pixels (`[x, y, w, h]`).
    fn rect(&self, node: NodeId) -> Option<[f32; 4]>;
    /// Character index (into the concatenated text of the node's text descendants) nearest to
    /// the frame x position `x`: the caret index a click at `x` means for a row of text.
    fn char_index(&mut self, row: NodeId, x: f32) -> Option<usize>;
}

/// What a handler receives. `target` is the node the event started at, `current` the node
/// whose handler is running.
pub struct Event<'a> {
    /// What happened.
    pub kind: EventKind<'a>,
    /// The node the event started at.
    pub target: NodeId,
    /// The node whose handler is running now.
    pub current: NodeId,
    pub(crate) stopped: bool,
    pub(crate) prevented: bool,
    pub(crate) focus_request: Option<NodeId>,
    pub(crate) reveal: Option<(NodeId, f32)>,
    pub(crate) capture: Option<NodeId>,
    pub(crate) release: bool,
    pub(crate) rect: [f32; 4],
    pub(crate) probe: Option<&'a mut dyn Probe>,
}

impl<'a> Event<'a> {
    pub(crate) fn new(kind: EventKind<'a>, target: NodeId) -> Self {
        Event { kind, target, current: target, stopped: false, prevented: false, focus_request: None, reveal: None, capture: None, release: false, rect: [0.0; 4], probe: None }
    }

    /// The current node's rectangle in frame pixels (`[x, y, w, h]`, scroll and transforms of
    /// its ancestors applied): what a slider needs to map a pointer position to a value.
    pub fn rect(&self) -> [f32; 4] {
        self.rect
    }

    /// The rectangle of any live node in frame pixels, as of the last layout.
    pub fn node_rect(&self, node: NodeId) -> Option<[f32; 4]> {
        self.probe.as_deref().and_then(|p| p.rect(node))
    }

    /// The character index nearest to frame x `x` along the text descendants of `row` (see
    /// [`Probe::char_index`]).
    pub fn char_index(&mut self, row: NodeId, x: f32) -> Option<usize> {
        self.probe.as_deref_mut().and_then(|p| p.char_index(row, x))
    }

    /// Do not run the handlers of the ancestors.
    pub fn stop_propagation(&mut self) {
        self.stopped = true;
    }

    /// Suppress the default action (Tab focus movement, wheel scrolling, Enter/Space press).
    pub fn prevent_default(&mut self) {
        self.prevented = true;
    }

    /// Once the handler returns and the tree is up to date, scroll the ancestors of `node` so that
    /// it is inside their viewports with `pad` pixels to spare (a caret that follows typing).
    pub fn reveal(&mut self, node: NodeId, pad: f32) {
        self.reveal = Some((node, pad));
    }

    /// From a `MouseDown` handler: route the pointer to this node until the button is released.
    /// Moves arrive as `Drag` events (they do not bubble) wherever the pointer is, and the
    /// release as `MouseUp`, even outside the node.
    pub fn capture_pointer(&mut self) {
        self.capture = Some(self.current);
    }

    /// From a `Drag` handler: give the pointer back before the button is released
    /// (`releasePointerCapture`). Moves are hover events again; the release no longer reaches
    /// the node as a captured `MouseUp`.
    pub fn release_pointer(&mut self) {
        self.release = true;
    }

    /// Move keyboard focus to the node whose handler is running (once the handler returns).
    pub fn focus_current(&mut self) {
        self.focus_request = Some(self.current);
    }
}

/// A node handler. Handlers only see their event: shared state goes through signals.
pub type Handler = Rc<dyn for<'a> Fn(&mut Event<'a>)>;

/// The kind of event a handler is registered for; one slot per class in `Handlers`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    /// Mouse button released over the node it was pressed on (or Enter/Space on a focused node).
    Press,
    /// Mouse button pressed over the node.
    MouseDown,
    /// Mouse button released over the node.
    MouseUp,
    /// Pointer entered the node.
    Enter,
    /// Pointer left the node.
    Leave,
    /// Key press.
    Key,
    /// Pasted text.
    Paste,
    /// Wheel tick.
    Scroll,
    /// Pointer move under pointer capture.
    Drag,
    /// Node gained keyboard focus.
    Focus,
    /// Node lost keyboard focus.
    Blur,
}

/// The handlers registered on one node, at most one per `Class`.
#[derive(Default, Clone)]
pub struct Handlers {
    slots: [Option<Handler>; 11],
}

impl Handlers {
    /// The handler registered for `class`, if any.
    pub fn get(&self, class: Class) -> Option<&Handler> {
        self.slots[class as usize].as_ref()
    }

    /// Registers `handler` for `class`, replacing any previous one.
    pub fn set(&mut self, class: Class, handler: Handler) {
        self.slots[class as usize] = Some(handler);
    }

    /// Whether no handler is registered.
    pub fn is_empty(&self) -> bool {
        self.slots.iter().all(Option::is_none)
    }
}

/// Pointer-motion event classes (`on_mouse_move`, `on_mouse_over`, `on_mouse_out`). Kept apart
/// from [`Class`] so a node that uses none of them pays nothing: the handlers live in a table of
/// the tree that stays empty until an element registers one (see `Tree::motion`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    /// The pointer moved.
    Move,
    /// The pointer arrived on the deepest node under it.
    Over,
    /// The pointer left the deepest node it was on.
    Out,
}

/// The motion handlers of one node, at most one per [`Motion`] class.
#[derive(Default, Clone)]
pub struct MotionHandlers {
    slots: [Option<Handler>; 3],
}

impl MotionHandlers {
    /// The handler registered for `class`, if any.
    pub fn get(&self, class: Motion) -> Option<&Handler> {
        self.slots[class as usize].as_ref()
    }

    /// Registers `handler` for `class`, chained after a previous one.
    pub fn add(&mut self, class: Motion, handler: Handler) {
        let slot = &mut self.slots[class as usize];
        *slot = Some(match slot.take() {
            Some(prev) => Rc::new(move |e: &mut Event<'_>| {
                prev(e);
                handler(e);
            }),
            None => handler,
        });
    }
}
