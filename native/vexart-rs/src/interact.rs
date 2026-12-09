//! Input dispatch for `App`: hit-testing, hover tracking, press/click, wheel scrolling, keyboard
//! focus and key delivery.
//!
//! Model:
//! * A mouse position is hit-tested against the laid-out tree (`Tree::hit_test`: deepest node
//!   whose rectangle holds the point, later siblings first, scroll offsets applied; clipped
//!   content cannot be hit outside its clip because the clip is the container's own rectangle).
//! * Mouse events go to the hit node and bubble to the root. The *hover path* (hit node and
//!   all its ancestors) carries `FLAG_HOVER`; `Enter`/`Leave` fire on the nodes that join or
//!   leave the path and do not bubble.
//! * `Press` is a click: the mouse went down and up on nodes with a common ancestor; the event
//!   starts at that ancestor and bubbles. While the button is held the press path carries
//!   `FLAG_ACTIVE`.
//! * Wheel ticks first fire `Scroll` (bubbling, can `prevent_default`), then scroll the nearest
//!   ancestor that can still move that way.
//! * Keyboard focus is one node. A press on a focusable node (or inside one) focuses it, Tab /
//!   Shift+Tab walk the focusable nodes in tree order. Keys go to the focused node and bubble;
//!   unhandled Tab, Enter/Space (on a node with a press handler), arrows/page/home/end (scroll),
//!   Esc (blur) and Ctrl+C (quit) have default actions.

use crate::app::App;
use crate::events::*;
use crate::paint::{scrollbar_thumb, SCROLLBAR_INSET, SCROLLBAR_THICK};
use crate::tree::{NodeId, FLAG_ACTIVE, FLAG_FOCUS, FLAG_HOVER};

/// Interaction state of an app: hover, active, focus, pointer position and pending input.
pub struct State {
    /// Hovered node and its ancestors, leaf first.
    pub(crate) hover: Vec<NodeId>,
    next: Vec<NodeId>,
    /// Nodes under the pressed mouse button, leaf first (empty when no button is down).
    press: Vec<NodeId>,
    pub(crate) focus: Option<NodeId>,
    /// Focus scopes, innermost last: Tab and clicks only reach nodes inside the innermost.
    scopes: Vec<Scope>,
    /// The node holding the pointer capture.
    capture: Option<NodeId>,
    /// A scrollbar thumb being dragged.
    thumb: Option<ThumbDrag>,
    mouse: (f32, f32),
    /// A text selection being dragged: the selectable root it started in and its anchor point.
    sel_drag: Option<(NodeId, crate::hooks::TextPoint)>,
    order: Vec<NodeId>,
    quit: bool,
    pub(crate) resize: bool,
    /// The terminal window has keyboard focus (focus-in/out events).
    pub window_focused: bool,
    /// Wheel distance applied since the last frame (for the `scroll_speed` cap).
    pub(crate) wheel_acc: [f32; 2],
}

impl Default for State {
    fn default() -> Self {
        State {
            hover: Vec::new(),
            next: Vec::new(),
            press: Vec::new(),
            focus: None,
            scopes: Vec::new(),
            capture: None,
            thumb: None,
            mouse: (-1.0, -1.0),
            sel_drag: None,
            order: Vec::new(),
            quit: false,
            resize: false,
            window_focused: true,
            wheel_acc: [0.0; 2],
        }
    }
}

/// A focus trap: `root` is the subtree focus is confined to; `prev` the focus to give back.
struct Scope {
    root: NodeId,
    prev: Option<NodeId>,
}

/// A scrollbar thumb under the pointer: `axis` 0 horizontal, 1 vertical; `grab` is the distance
/// from the thumb's start to where it was grabbed.
#[derive(Clone, Copy)]
struct ThumbDrag {
    node: NodeId,
    axis: usize,
    grab: f32,
}

/// How wide the strip along a scrollable box's edge that grabs its scrollbar is.
const SCROLLBAR_GRAB: f32 = SCROLLBAR_THICK + 2.0 * SCROLLBAR_INSET + 3.0;

struct Outcome {
    prevented: bool,
    stopped: bool,
    capture: Option<NodeId>,
    release: bool,
    focus: Option<NodeId>,
    reveal: Option<(NodeId, f32)>,
}

impl App {
    /// Parse terminal input bytes and dispatch the events they contain.
    pub fn feed(&mut self, bytes: &[u8]) {
        let _entered = self.enter();
        // The terminal's answers to the engine's own queries (partial-emission probe and error
        // replies) arrive on the same stream; the engine only observes them.
        self.core.observe_terminal_input(bytes);
        let mut events = std::mem::take(&mut self.inbuf);
        self.parser.feed(bytes, &mut events);
        for input in events.drain(..) {
            self.dispatch_input(input);
        }
        self.inbuf = events;
    }

    /// Route one input event: subscribers first, then focus, hover, press and scroll handling.
    pub fn dispatch_input(&mut self, input: Input) {
        let _entered = self.enter();
        // Subscribers (`hooks::on_input`) see every input first and may consume it.
        if self.in_root(|| crate::hooks::dispatch(&input)) {
            return;
        }
        match input {
            Input::Key(k) => self.key(k),
            Input::Mouse(m) => self.mouse(m),
            Input::Paste(text) => {
                let target = self.key_target();
                if let Some(t) = target {
                    let out = self.fire(t, Class::Paste, EventKind::Paste(&text), true);
                    self.apply_focus_request(out);
                }
            }
            Input::Focus(on) => {
                self.ix.window_focused = on;
            }
            Input::Resize => self.ix.resize = true,
        }
    }

    /// The focused node, if it still exists.
    pub fn focused(&self) -> Option<NodeId> {
        self.ix.focus.filter(|&f| self.tree.node(f).is_some())
    }

    /// The deepest hovered node.
    pub fn hovered(&self) -> Option<NodeId> {
        self.ix.hover.first().copied().filter(|&h| self.tree.node(h).is_some())
    }

    /// A quit was requested (unhandled Ctrl+C, or `request_quit`).
    pub fn quit_requested(&self) -> bool {
        self.ix.quit || self.in_root(crate::host::quit_requested)
    }

    /// Ask the run loop to exit.
    pub fn request_quit(&mut self) {
        self.ix.quit = true;
    }

    /// Whether a resize was signalled through the input stream (`Input::Resize`).
    pub fn take_resize_request(&mut self) -> bool {
        std::mem::take(&mut self.ix.resize)
    }

    /// Last pointer position in frame pixels `(x, y)`.
    pub fn mouse_position(&self) -> (f32, f32) {
        self.ix.mouse
    }

    /// Drop references to nodes that no longer exist (focus is lost silently: its node and
    /// handlers are gone).
    pub(crate) fn fix_stale_interaction(&mut self) {
        if self.ix.focus.is_some_and(|f| self.tree.node(f).is_none()) {
            self.ix.focus = None;
        }
        let tree = &self.tree;
        self.ix.hover.retain(|&n| tree.node(n).is_some());
        // A scope whose root is gone (its dialog was removed) ends; focus is not restored behind
        // the application's back.
        while self.ix.scopes.last().is_some_and(|s| self.tree.node(s.root).is_none()) {
            self.ix.scopes.pop();
        }
        if self.ix.capture.is_some_and(|c| self.tree.node(c).is_none()) {
            self.ix.capture = None;
        }
        if self.ix.thumb.is_some_and(|t| self.tree.node(t.node).is_none()) {
            self.ix.thumb = None;
        }
        self.ix.press.retain(|&n| tree.node(n).is_some());
    }

    /// Run the handlers of `class` from `start` (and, when `bubble`, up its ancestors) inside
    /// the reactive root, so handlers may write signals.
    fn fire(&mut self, start: NodeId, class: Class, kind: EventKind<'_>, bubble: bool) -> Outcome {
        let mut ev = Event::new(kind, start);
        let tree = &self.tree;
        let mut probe = crate::app::TreeProbe { tree, core: &mut self.core };
        ev.probe = Some(&mut probe);
        let mut run = || {
            let mut cur = Some(start);
            while let Some(id) = cur {
                let handler = tree.node(id).and_then(|n| n.ext()).and_then(|e| e.handlers.get(class)).cloned();
                if let Some(h) = handler {
                    ev.current = id;
                    ev.rect = tree.abs_rect(id).unwrap_or([0.0; 4]);
                    h(&mut ev);
                    if ev.stopped {
                        break;
                    }
                }
                if !bubble {
                    break;
                }
                cur = tree.parent(id);
            }
        };
        match &self.root {
            Some(root) => root.run_in(&mut run),
            None => run(),
        }
        Outcome { prevented: ev.prevented, stopped: ev.stopped, capture: ev.capture, release: ev.release, focus: ev.focus_request, reveal: ev.reveal }
    }

    /// Like `fire` for the motion classes (`on_mouse_move`, `on_mouse_over`, `on_mouse_out`),
    /// which bubble from `start`. Nothing runs when no element registered one.
    fn fire_motion(&mut self, start: NodeId, class: Motion, kind: EventKind<'_>) {
        if self.tree.motion.is_empty() || self.tree.node(start).is_none() {
            return;
        }
        let mut ev = Event::new(kind, start);
        let tree = &self.tree;
        let mut probe = crate::app::TreeProbe { tree, core: &mut self.core };
        ev.probe = Some(&mut probe);
        let mut run = || {
            let mut cur = Some(start);
            while let Some(id) = cur {
                if let Some(h) = tree.motion.get(&id).and_then(|m| m.get(class)).cloned() {
                    ev.current = id;
                    ev.rect = tree.abs_rect(id).unwrap_or([0.0; 4]);
                    h(&mut ev);
                    if ev.stopped {
                        break;
                    }
                }
                cur = tree.parent(id);
            }
        };
        match &self.root {
            Some(root) => root.run_in(&mut run),
            None => run(),
        }
        let out = Outcome { prevented: ev.prevented, stopped: ev.stopped, capture: ev.capture, release: ev.release, focus: ev.focus_request, reveal: ev.reveal };
        self.apply_focus_request(out);
    }

    fn apply_focus_request(&mut self, out: Outcome) {
        if let Some(f) = out.focus {
            self.set_focus(Some(f));
        }
        if let Some((node, pad)) = out.reveal {
            // The handler's signal writes are applied first, so the layout it reveals is current.
            self.update();
            self.tree.scroll_into_view_padded(node, pad);
        }
    }

    /// Move keyboard focus (`None` clears it). Fires `Blur` then `Focus`, sets the focus
    /// paint state and scrolls the node into view.
    pub fn set_focus(&mut self, node: Option<NodeId>) {
        let _entered = self.enter();
        let node = node.filter(|&n| self.tree.node(n).is_some());
        let old = self.ix.focus;
        self.in_root(|| crate::hooks::set_focused(node));
        if old == node {
            return;
        }
        self.ix.focus = node;
        if let Some(o) = old {
            self.tree.set_flag(o, FLAG_FOCUS, false);
            self.fire(o, Class::Blur, EventKind::Blur, false);
        }
        if let Some(n) = node {
            self.tree.set_flag(n, FLAG_FOCUS, true);
            // Layout must be current for the scroll position to be right.
            self.update();
            self.tree.scroll_into_view(n);
            self.fire(n, Class::Focus, EventKind::Focus, false);
        }
    }

    /// Confine keyboard focus to the subtree of `root` (a dialog, a menu) until the matching
    /// `pop_focus_scope`: Tab cycles inside it, clicks outside do not take focus, and keys with
    /// no focused node go to it. Focus moves to the first focusable node inside; the previous
    /// focus is remembered and restored on pop. Scopes nest (the innermost rules).
    pub fn push_focus_scope(&mut self, root: NodeId) {
        let _entered = self.enter();
        let prev = self.ix.focus;
        self.ix.scopes.push(Scope { root, prev });
        let mut order = std::mem::take(&mut self.ix.order);
        self.tree.focus_order_in(Some(root), &mut order);
        let first = order.first().copied();
        self.ix.order = order;
        self.set_focus(first);
    }

    /// Leave the innermost focus scope and give focus back to what had it (or, if that is gone
    /// or outside the now-innermost scope, the first focusable node of that scope).
    pub fn pop_focus_scope(&mut self) {
        let _entered = self.enter();
        let Some(scope) = self.ix.scopes.pop() else { return };
        let inside = |tree: &crate::tree::Tree, n: NodeId, scopes: &[Scope]| scopes.last().is_none_or(|s| tree.is_within(n, s.root));
        match scope.prev.filter(|&p| self.tree.node(p).is_some() && inside(&self.tree, p, &self.ix.scopes)) {
            Some(p) => self.set_focus(Some(p)),
            None => {
                let outer = self.ix.scopes.last().map(|s| s.root);
                let mut order = std::mem::take(&mut self.ix.order);
                self.tree.focus_order_in(outer, &mut order);
                let first = order.first().copied();
                self.ix.order = order;
                self.set_focus(if outer.is_some() { first } else { None });
            }
        }
    }

    /// Nothing has keyboard focus, or the focused node was removed.
    pub(crate) fn ix_focus_lost(&self) -> bool {
        self.ix.focus.is_none_or(|f| self.tree.node(f).is_none())
    }

    /// The root of the innermost focus scope.
    pub fn focus_scope(&self) -> Option<NodeId> {
        self.ix.scopes.last().map(|s| s.root).filter(|&r| self.tree.node(r).is_some())
    }

    fn move_focus(&mut self, back: bool) {
        let mut order = std::mem::take(&mut self.ix.order);
        self.tree.focus_order_in(self.focus_scope(), &mut order);
        if !order.is_empty() {
            let len = order.len();
            let cur = self.ix.focus.and_then(|f| order.iter().position(|&n| n == f));
            let next = match (cur, back) {
                (None, false) => 0,
                (None, true) => len - 1,
                (Some(i), false) => (i + 1) % len,
                (Some(i), true) => (i + len - 1) % len,
            };
            let target = order[next];
            self.set_focus(Some(target));
        }
        self.ix.order = order;
    }

    /// Where keys go: the focused node, or the scene root.
    fn key_target(&self) -> Option<NodeId> {
        self.focused().or_else(|| self.focus_scope()).or_else(|| self.tree.root().and_then(|r| self.tree.children(r).next()))
    }

    fn key(&mut self, ke: KeyEvent) {
        let Some(target) = self.key_target() else { return };
        let out = self.fire(target, Class::Key, EventKind::Key(ke), true);
        let (prevented, stopped) = (out.prevented, out.stopped);
        self.apply_focus_request(out);
        if prevented {
            return;
        }
        let plain = !ke.mods.ctrl && !ke.mods.alt && !ke.mods.meta;
        // Escape belongs to the top overlay (see `overlay`); with none open it blurs.
        if ke.key == Key::Escape && plain {
            // A handler that stopped the key already acted on it (a menu closing itself).
            if stopped {
                return;
            }
            if let Some(close) = crate::overlay::escape() {
                self.in_root(|| close());
                return;
            }
        }
        match ke.key {
            Key::Tab if plain => self.move_focus(ke.mods.shift),
            Key::Enter | Key::Char(' ') if plain => {
                if let Some(f) = self.focused() {
                    let has_press = self.tree.node(f).and_then(|n| n.ext()).is_some_and(|e| e.handlers.get(Class::Press).is_some());
                    if has_press {
                        let r = self.tree.abs_rect(f).unwrap_or([0.0; 4]);
                        let kind = EventKind::Press { x: r[0] + r[2] / 2.0, y: r[1] + r[3] / 2.0, button: Button::Left };
                        let o = self.fire(f, Class::Press, kind, true);
                        self.apply_focus_request(o);
                    }
                }
            }
            Key::Escape => self.set_focus(None),
            Key::Char('c') if ke.mods.ctrl => self.ix.quit = true,
            Key::Up | Key::Down | Key::PageUp | Key::PageDown | Key::Home | Key::End if plain => self.key_scroll(ke.key),
            _ => {}
        }
    }

    /// Default arrow/page/home/end scrolling of the nearest scrollable ancestor of the focused
    /// (or else hovered) node.
    fn key_scroll(&mut self, key: Key) {
        let Some(start) = self.focused().or_else(|| self.hovered()) else { return };
        let line = self.wheel_step;
        let mut cur = Some(start);
        while let Some(id) = cur {
            let view = self.tree.rect(id).map_or(0.0, |r| r[3]);
            let dy = match key {
                Key::Up => -line,
                Key::Down => line,
                Key::PageUp => -(view - line).max(line),
                Key::PageDown => (view - line).max(line),
                Key::Home => -1.0e9,
                _ => 1.0e9,
            };
            if self.tree.can_scroll(id, 0.0, dy) {
                self.tree.scroll_by(id, 0.0, dy);
                return;
            }
            cur = self.tree.parent(id);
        }
    }

    fn mouse(&mut self, m: MouseEvent) {
        self.ix.mouse = (m.x, m.y);
        match m.kind {
            MouseKind::Move => {
                if let Some((root, anchor)) = self.ix.sel_drag {
                    if let Some(at) = self.selection_point(root, m.x, m.y) {
                        self.in_root(|| crate::hooks::set_selection_range(anchor, at));
                    }
                    return;
                }
                if let Some(t) = self.ix.thumb {
                    self.drag_thumb(t, m);
                    return;
                }
                if let Some(c) = self.ix.capture {
                    let o = self.fire(c, Class::Drag, EventKind::Drag { x: m.x, y: m.y }, false);
                    if o.release {
                        self.ix.capture = None;
                    }
                    self.apply_focus_request(o);
                    return;
                }
                self.update_hover(m.x, m.y);
                if let Some(leaf) = self.hover_leaf() {
                    self.fire_motion(leaf, Motion::Move, EventKind::Move { x: m.x, y: m.y });
                }
            }
            MouseKind::Down(button) => {
                self.update_hover(m.x, m.y);
                if button == Button::Left && self.scrollbar_press(m.x, m.y) {
                    return;
                }
                let Some(target) = self.hover_leaf() else {
                    self.set_focus(None);
                    return;
                };
                let root = self.selectable_root(target);
                if let (Button::Left, Some(root)) = (button, root) {
                    if let Some(at) = self.selection_point(root, m.x, m.y) {
                        self.ix.sel_drag = Some((root, at));
                        self.in_root(|| crate::hooks::set_selection_range(at, at));
                    }
                } else if button == Button::Left {
                    self.in_root(crate::hooks::clear_selection);
                }
                self.ix.press.clear();
                let mut cur = Some(target);
                while let Some(id) = cur {
                    self.ix.press.push(id);
                    self.tree.set_flag(id, FLAG_ACTIVE, true);
                    cur = self.tree.parent(id);
                }
                // Focus the nearest focusable node under the pointer; clicking elsewhere blurs.
                let scope = self.focus_scope();
                let focusable = self
                    .ix
                    .press
                    .iter()
                    .copied()
                    .find(|&n| self.tree.node(n).is_some_and(|x| x.focusable()) && scope.is_none_or(|s| self.tree.is_within(n, s)));
                // A click outside the scope keeps focus where it is (a modal does not lose it).
                if focusable.is_some() || scope.is_none() {
                    self.set_focus(focusable);
                }
                let o = self.fire(target, Class::MouseDown, EventKind::MouseDown { x: m.x, y: m.y, button }, true);
                self.ix.capture = o.capture;
                self.apply_focus_request(o);
            }
            MouseKind::Up(button) => {
                if self.ix.sel_drag.take().is_some() {
                    let text = self.selected_text();
                    if !text.is_empty() {
                        crate::host::copy_to_clipboard(&text);
                    }
                }
                if self.ix.thumb.take().is_some() {
                    return;
                }
                if let Some(c) = self.ix.capture.take() {
                    let o = self.fire(c, Class::MouseUp, EventKind::MouseUp { x: m.x, y: m.y, button }, false);
                    self.apply_focus_request(o);
                }
                self.update_hover(m.x, m.y);
                let up = self.hover_leaf();
                let press = std::mem::take(&mut self.ix.press);
                for &id in &press {
                    self.tree.set_flag(id, FLAG_ACTIVE, false);
                }
                if let Some(t) = up {
                    let o = self.fire(t, Class::MouseUp, EventKind::MouseUp { x: m.x, y: m.y, button }, true);
                    self.apply_focus_request(o);
                }
                if button == Button::Left && !press.is_empty() {
                    // Nearest node on the up path that was also under the button when it went down.
                    let common = self.ix.hover.iter().copied().find(|n| press.contains(n));
                    if let Some(c) = common {
                        let o = self.fire(c, Class::Press, EventKind::Press { x: m.x, y: m.y, button }, true);
                        self.apply_focus_request(o);
                    }
                }
                self.ix.press = press;
                self.ix.press.clear();
            }
            MouseKind::Wheel { dx, dy } => self.wheel(m, dx, dy),
        }
    }

    /// A left press on a visible scrollbar of a scrollable box under the pointer: grabs the thumb,
    /// or pages toward the click on the track. Returns whether the press was consumed.
    fn scrollbar_press(&mut self, x: f32, y: f32) -> bool {
        let mut cur = self.tree.hit_test(x, y);
        while let Some(id) = cur {
            cur = self.tree.parent(id);
            let Some(node) = self.tree.node(id) else { continue };
            if !node.style.scrollbar.is_visible() || !node.clips() {
                continue;
            }
            let Some(r) = self.tree.abs_rect(id) else { continue };
            let max = self.tree.scroll_max_of(id);
            let s = self.tree.scroll_offset(id);
            for axis in [1usize, 0] {
                if max[axis] <= 0.0 {
                    continue;
                }
                let (along, across, view, rstart, rcross, rcross_len) =
                    if axis == 1 { (y, x, r[3], r[1], r[0], r[2]) } else { (x, y, r[2], r[0], r[1], r[3]) };
                if across < rcross + rcross_len - SCROLLBAR_GRAB || across > rcross + rcross_len || along < rstart || along > rstart + view {
                    continue;
                }
                let (off, len) = scrollbar_thumb(view, max[axis], s[axis]);
                let rel = along - rstart;
                if rel >= off && rel <= off + len {
                    self.ix.thumb = Some(ThumbDrag { node: id, axis, grab: rel - off });
                } else {
                    // Track click: one page toward the pointer.
                    let page = (view - self.wheel_step).max(self.wheel_step);
                    let d = if rel < off { -page } else { page };
                    if axis == 1 {
                        self.tree.scroll_by(id, 0.0, d);
                    } else {
                        self.tree.scroll_by(id, d, 0.0);
                    }
                }
                return true;
            }
        }
        false
    }

    fn drag_thumb(&mut self, t: ThumbDrag, m: MouseEvent) {
        let Some(r) = self.tree.abs_rect(t.node) else { return };
        let max = self.tree.scroll_max_of(t.node);
        let (view, rstart, along) = if t.axis == 1 { (r[3], r[1], m.y) } else { (r[2], r[0], m.x) };
        let (_, len) = scrollbar_thumb(view, max[t.axis], 0.0);
        let track = (view - len).max(1.0);
        let want = ((along - rstart - t.grab) / track).clamp(0.0, 1.0) * max[t.axis];
        let cur = self.tree.scroll_offset(t.node);
        let d = want - cur[t.axis];
        if t.axis == 1 {
            self.tree.scroll_by(t.node, 0.0, d);
        } else {
            self.tree.scroll_by(t.node, d, 0.0);
        }
    }

    /// The nearest ancestor-or-self of `node` marked `selectable`: the region a drag from `node` selects in.
    fn selectable_root(&self, node: NodeId) -> Option<NodeId> {
        let mut cur = Some(node);
        while let Some(id) = cur {
            if self.tree.node(id).is_some_and(|n| n.ext().is_some_and(|e| e.selectable)) {
                return Some(id);
            }
            cur = self.tree.parent(id);
        }
        None
    }

    fn hover_leaf(&self) -> Option<NodeId> {
        self.ix.hover.first().copied()
    }

    fn wheel(&mut self, m: MouseEvent, dx: f32, dy: f32) {
        let Some(target) = self.tree.hit_test(m.x, m.y) else { return };
        let step = self.wheel_step;
        let (mut dx, mut dy) = (dx * step, dy * step);
        if m.mods.shift && dx == 0.0 {
            dx = dy;
            dy = 0.0;
        }
        if let Some(cap) = self.scroll_speed {
            // Between two frames the wheel moves at most `cap` lines (ticks beyond that are dropped).
            let max = cap * step;
            let acc = &mut self.ix.wheel_acc;
            let (cx, cy) = ((acc[0] + dx).clamp(-max, max), (acc[1] + dy).clamp(-max, max));
            (dx, dy) = (cx - acc[0], cy - acc[1]);
            *acc = [cx, cy];
        }
        let out = self.fire(target, Class::Scroll, EventKind::Scroll { dx, dy }, true);
        if !out.prevented {
            let mut cur = Some(target);
            while let Some(id) = cur {
                if self.tree.can_scroll(id, dx, dy) {
                    // A container's own speed scales the tick, whichever container it is.
                    let k = if self.tree.aux.is_empty() { 1.0 } else { self.tree.aux.get(&id).and_then(|a| a.scroll_speed).unwrap_or(1.0) };
                    self.tree.scroll_by(id, dx * k, dy * k);
                    break;
                }
                cur = self.tree.parent(id);
            }
        }
        // Content moved under a still pointer.
        self.update_hover(m.x, m.y);
    }

    /// Recompute the hover path for a pointer at `(x, y)`; fire `Leave` (innermost first) and
    /// `Enter` (outermost first) on the nodes that left / joined it.
    fn update_hover(&mut self, x: f32, y: f32) {
        let target = self.tree.hit_test(x, y);
        let mut next = std::mem::take(&mut self.ix.next);
        next.clear();
        let mut cur = target;
        while let Some(id) = cur {
            next.push(id);
            cur = self.tree.parent(id);
        }
        let old = std::mem::take(&mut self.ix.hover);
        let mut common = 0;
        while common < old.len() && common < next.len() && old[old.len() - 1 - common] == next[next.len() - 1 - common] {
            common += 1;
        }
        // The DOM's order: out, leave (inner first), over, enter (outer first).
        let (old_leaf, new_leaf) = (old.first().copied(), next.first().copied());
        let moved = old_leaf != new_leaf;
        if let (true, Some(leaf)) = (moved, old_leaf) {
            self.fire_motion(leaf, Motion::Out, EventKind::Out);
        }
        for &id in &old[..old.len() - common] {
            self.tree.set_flag(id, FLAG_HOVER, false);
            self.fire(id, Class::Leave, EventKind::Leave, false);
        }
        if let (true, Some(leaf)) = (moved, new_leaf) {
            self.fire_motion(leaf, Motion::Over, EventKind::Over);
        }
        for &id in next[..next.len() - common].iter().rev() {
            self.tree.set_flag(id, FLAG_HOVER, true);
            self.fire(id, Class::Enter, EventKind::Enter, false);
        }
        self.ix.hover = next;
        self.ix.next = old;
    }
}
