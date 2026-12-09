//! Parsed terminal input and the events handlers receive.
//!
//! `Input` is what the byte parser (`input`) produces; `Event` is what a node handler sees
//! while the app dispatches an input (or a derived event such as a press or a hover change)
//! to the target and then up through its ancestors.

use crate::tree::NodeId;
use std::rc::Rc;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub alt: bool,
    pub ctrl: bool,
    pub meta: bool,
}

impl Mods {
    pub const NONE: Mods = Mods { shift: false, alt: false, ctrl: false, meta: false };

    /// From the terminal's `1 + bitmask` modifier parameter (shift 1, alt 2, ctrl 4, super 8).
    pub fn from_param(param: u32) -> Mods {
        let m = param.saturating_sub(1);
        Mods { shift: m & 1 != 0, alt: m & 2 != 0, ctrl: m & 4 != 0, meta: m & 8 != 0 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// A printable character (a space is `Char(' ')`).
    Char(char),
    Enter,
    /// Shift+Tab is `Tab` with `mods.shift`.
    Tab,
    Escape,
    Backspace,
    Delete,
    Insert,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    F(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyEvent {
    pub key: Key,
    pub mods: Mods,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Left,
    Middle,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MouseKind {
    Down(Button),
    Up(Button),
    Move,
    /// Wheel ticks: `dy` positive scrolls the content down (towards its end).
    Wheel { dx: f32, dy: f32 },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MouseEvent {
    pub kind: MouseKind,
    /// Target pixels.
    pub x: f32,
    pub y: f32,
    pub mods: Mods,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    Key(KeyEvent),
    Mouse(MouseEvent),
    Paste(String),
    /// The terminal window gained (`true`) or lost focus.
    Focus(bool),
    Resize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EventKind<'a> {
    /// Mouse button released over the node it was pressed on (or Enter/Space on a focused node).
    Press { x: f32, y: f32, button: Button },
    MouseDown { x: f32, y: f32, button: Button },
    MouseUp { x: f32, y: f32, button: Button },
    /// The pointer entered the node or one of its descendants (does not bubble).
    Enter,
    Leave,
    Key(KeyEvent),
    Paste(&'a str),
    /// A wheel tick over the node (after the default scrolling took place, if any).
    Scroll { dx: f32, dy: f32 },
    /// The pointer moved while this node holds the pointer capture (`Event::capture_pointer`).
    Drag { x: f32, y: f32 },
    /// The node gained / lost keyboard focus (does not bubble).
    Focus,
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
    pub kind: EventKind<'a>,
    pub target: NodeId,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Press,
    MouseDown,
    MouseUp,
    Enter,
    Leave,
    Key,
    Paste,
    Scroll,
    Drag,
    Focus,
    Blur,
}

#[derive(Default, Clone)]
pub struct Handlers {
    slots: [Option<Handler>; 11],
}

impl Handlers {
    pub fn get(&self, class: Class) -> Option<&Handler> {
        self.slots[class as usize].as_ref()
    }

    pub fn set(&mut self, class: Class, handler: Handler) {
        self.slots[class as usize] = Some(handler);
    }

    pub fn is_empty(&self) -> bool {
        self.slots.iter().all(Option::is_none)
    }
}
