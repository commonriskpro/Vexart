//! Overlay components: floating menus, modal dialog (focus trap), popover, tooltip, dropdown
//! menu and toasts. All content is mounted in the overlay layer through portals and exists only
//! while open (built when it opens, destroyed with its reactive scope when it closes).

use super::nav::Nav;
use super::{Flag, IntoFlag, Ix, Model};
use crate::dynamic::{each, show};
use crate::events::{EventKind, Key};
use crate::portal::{Alignment, Anchor, Placement};
use crate::reactive::{batch, create_signal, push_focus, FocusOp, Signal};
use crate::style::*;
use crate::timers::{clear_timer, set_timeout, TimerId};
use crate::tree::NodeId;
use crate::ui::{boxed, El};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

/// How a floating panel behaves while it is open (see [`menu_layer_with`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LayerOpts {
    /// A press outside the panel closes it (default `true`).
    pub close_on_outside: bool,
    /// Escape closes it when it is the top overlay (default `true`; see [`crate::overlay`]).
    pub close_on_escape: bool,
    /// Keyboard focus is confined to the panel while it is open: Tab cycles inside, focus moves
    /// to its first focusable node on open and returns to what had it on close (default `false`:
    /// focus stays on the trigger, as a menu with a virtual highlight needs).
    pub trap_focus: bool,
}

impl Default for LayerOpts {
    fn default() -> Self {
        LayerOpts { close_on_outside: true, close_on_escape: true, trap_focus: false }
    }
}

/// A floating panel anchored to `anchor`, shown while `open()`: `content()` is built when it
/// opens and positioned with `placement`/`align` (flipping near the frame edge). A transparent
/// full-frame layer behind it calls `close` when clicked, so an outside click dismisses; Escape
/// closes it while it is the top overlay. Equivalent to [`menu_layer_with`] with the default
/// [`LayerOpts`].
pub fn menu_layer(
    anchor: Anchor,
    placement: Placement,
    align: Alignment,
    gap: f32,
    open: impl Fn() -> bool + 'static,
    close: impl Fn() + 'static,
    content: impl Fn() -> El + 'static,
) -> El {
    menu_layer_with(anchor, placement, align, gap, LayerOpts::default(), open, close, content)
}

/// [`menu_layer`] with explicit [`LayerOpts`]. The panel is on the overlay stack while open, and
/// when it closes focus goes back to the anchor if the focused node was inside the panel.
#[allow(clippy::too_many_arguments)]
pub fn menu_layer_with(
    anchor: Anchor,
    placement: Placement,
    align: Alignment,
    gap: f32,
    opts: LayerOpts,
    open: impl Fn() -> bool + 'static,
    close: impl Fn() + 'static,
    content: impl Fn() -> El + 'static,
) -> El {
    let close = Rc::new(close);
    let trigger = match &anchor {
        Anchor::Ref(cell) => Some(cell.clone()),
        _ => None,
    };
    // Absolute: the region only holds two portal placeholders and must not take a flex gap (or
    // widen the trigger button it is a child of) while the menu is open.
    show(open, move || {
        let (close, close_bd) = (close.clone(), close.clone());
        crate::overlay::register(opts.close_on_escape, move || close());
        let panel: Rc<Cell<Option<NodeId>>> = Rc::new(Cell::new(None));
        let (pm, pf) = (panel.clone(), panel);
        if opts.trap_focus {
            push_focus(FocusOp::Scope(pf));
            crate::reactive::on_cleanup(|| push_focus(FocusOp::Release));
        }
        if let Some(t) = trigger.clone() {
            crate::reactive::on_cleanup(move || push_focus(FocusOp::RestoreIfLost(t)));
        }
        boxed().children((
            boxed()
                .width(pct(100.0))
                .height(pct(100.0))
                .on_press(move |_| {
                    if opts.close_on_outside {
                        close_bd()
                    }
                })
                .portal(Anchor::Point(0.0, 0.0), Placement::Below, Alignment::Start, 0.0),
            content().on_mount(move |id| pm.set(Some(id))).portal(anchor.clone(), placement, align, gap),
        ))
    })
    .absolute(0.0, 0.0)
}

// ---- dialog ----

/// Options of a [`dialog`].
pub struct DialogOpts {
    /// Paint of the full-frame backdrop behind the content.
    pub backdrop: Rc<dyn Fn() -> vexart_core::Color>,
    /// Backdrop blur radius (0: none).
    pub blur: f32,
    /// Pressing the backdrop closes the dialog.
    pub close_on_backdrop: bool,
    /// Escape closes the dialog.
    pub close_on_escape: bool,
}

/// A modal dialog: while `open` is true a full-frame backdrop centres `content()` in the overlay
/// layer, focus is trapped inside (Tab cycles within it; the previous focus is restored on
/// close), and the wheel and clicks cannot reach the UI behind (the backdrop is hit first, which
/// is also the scroll lock). Escape and a backdrop press close it (`open.set(false)`).
pub fn dialog(open: impl Into<Model<bool>>, opts: DialogOpts, content: impl Fn() -> El + 'static) -> El {
    let open: Model<bool> = open.into();
    let cell: Rc<Cell<Option<NodeId>>> = Rc::new(Cell::new(None));
    let (rd, close_bd, close_esc) = (open.reader(), open.clone(), open.clone());
    let content = Rc::new(content);
    let cell_for_build = cell.clone();
    let was = Cell::new(false);
    // Focus scope follows `open`: pushed after the layer is mounted (queue order), released on close.
    let (fc, fo) = (cell.clone(), open.reader());
    crate::reactive::create_effect(move || {
        let on = fo();
        if on == was.get() {
            return;
        }
        was.set(on);
        push_focus(if on { FocusOp::Scope(fc.clone()) } else { FocusOp::Release });
    });
    show(rd, move || {
        let (bd, content, cell, close_bd, close_esc) = (opts.backdrop.clone(), content.clone(), cell_for_build.clone(), close_bd.clone(), close_esc.clone());
        let (on_bd, on_esc, blur) = (opts.close_on_backdrop, opts.close_on_escape, opts.blur);
        crate::overlay::register(on_esc, move || close_esc.set(false));
        let layer = boxed()
            .width(pct(100.0))
            .height(pct(100.0))
            .align(Align::Center)
            .justify(Justify::Center)
            .bg(move || bd())
            .on_mount(move |id| cell.set(Some(id)))
            .on_press(move |_| {
                if on_bd {
                    close_bd.set(false);
                }
            })
            .child(content().on_press(|e| e.stop_propagation()));
        let layer = if blur > 0.0 { layer.backdrop_blur(blur) } else { layer };
        layer.portal(Anchor::Point(0.0, 0.0), Placement::Below, Alignment::Start, 0.0)
    })
}

// ---- popover ----

/// Context handed to the popover trigger render closure.
pub struct PopoverCtx {
    /// `true` while the panel is open.
    pub open: Rc<dyn Fn() -> bool>,
    /// Open the panel if closed, close it if open.
    pub toggle: Rc<dyn Fn()>,
    /// Close the panel.
    pub close: Rc<dyn Fn()>,
}

/// A trigger with a floating panel: `render_trigger` draws the trigger (call `ctx.toggle` from its
/// press), `content` the panel, placed against the trigger. A press outside and Escape (while it
/// is the top overlay) close it; focus stays on the trigger. See [`popover_with`] for a focus
/// trap and to turn the dismissals off.
pub fn popover(
    open: impl Into<Model<bool>>,
    placement: Placement,
    align: Alignment,
    gap: f32,
    render_trigger: impl FnOnce(PopoverCtx) -> El,
    content: impl Fn() -> El + 'static,
) -> El {
    popover_with(open, placement, align, gap, LayerOpts::default(), render_trigger, content)
}

/// [`popover`] with explicit [`LayerOpts`]: `trap_focus` confines Tab to the panel (focus moves
/// into it on open and returns to the trigger on close), `close_on_outside` and
/// `close_on_escape` switch the dismissals off for a panel that must be closed explicitly.
pub fn popover_with(
    open: impl Into<Model<bool>>,
    placement: Placement,
    align: Alignment,
    gap: f32,
    opts: LayerOpts,
    render_trigger: impl FnOnce(PopoverCtx) -> El,
    content: impl Fn() -> El + 'static,
) -> El {
    let open: Model<bool> = open.into();
    let anchor = Anchor::cell();
    let (r, t, c, c2) = (open.reader(), open.clone(), open.clone(), open.clone());
    let ctx = PopoverCtx {
        open: Rc::new(r),
        toggle: Rc::new(move || t.set(!t.get())),
        close: Rc::new(move || c.set(false)),
    };
    let a = anchor.clone();
    let trigger = render_trigger(ctx).on_mount(move |id| a.set(Some(id)));
    let wrap = boxed().child(trigger);
    wrap.child(menu_layer_with(Anchor::Ref(anchor), placement, align, gap, opts, open.reader(), move || c2.set(false), content))
}

// ---- tooltip ----

/// Default hover time before a tooltip appears (400 ms).
pub const TOOLTIP_DELAY: Duration = Duration::from_millis(400);

/// `trigger` with a tooltip built by `content` after the pointer rests on it for `delay`
/// (hover intent); it goes away when the pointer leaves. Like the TypeScript tooltip there is no
/// focus trigger.
pub fn tooltip(trigger: El, delay: Duration, placement: Placement, gap: f32, content: impl Fn() -> El + 'static) -> El {
    let visible = create_signal(false);
    let pending: Rc<Cell<Option<TimerId>>> = Rc::new(Cell::new(None));
    let cell = Anchor::cell();
    let (ep, lp, mc, tc) = (pending.clone(), pending, cell.clone(), cell);
    trigger
        .on_enter(move |_| {
            if let Some(t) = ep.take() {
                clear_timer(t);
            }
            let done = ep.clone();
            ep.set(Some(set_timeout(delay, move || {
                done.set(None);
                visible.set(true);
            })));
        })
        .on_leave(move |_| {
            if let Some(t) = lp.take() {
                clear_timer(t);
            }
            visible.set(false);
        })
        .on_mount(move |id| mc.set(Some(id)))
        .child(show(move || visible.get(), move || {
            // Escape dismisses a shown tooltip first, like any top overlay.
            crate::overlay::register(true, move || visible.set(false));
            content().passthrough(true).portal(Anchor::Ref(tc.clone()), placement, Alignment::Center, gap)
        }))
}

// ---- dropdown menu ----

/// One entry of a dropdown menu.
pub enum MenuEntry {
    /// A selectable item.
    Item {
        /// Text of the item.
        label: String,
        /// Optional shortcut hint shown at the right.
        shortcut: Option<String>,
        /// Skipped by navigation and not activatable.
        disabled: bool,
        /// Drawn in the destructive style.
        destructive: bool,
        /// Runs when the item is activated.
        on_select: Rc<dyn Fn()>,
    },
    /// A divider line between entries.
    Separator,
    /// A non-selectable section heading.
    Label(String),
}

impl MenuEntry {
    /// Mark an item destructive (red text and tinted highlight).
    pub fn destructive(mut self) -> MenuEntry {
        if let MenuEntry::Item { destructive, .. } = &mut self {
            *destructive = true;
        }
        self
    }

    /// Grey the item out: it is skipped by navigation and cannot be activated.
    pub fn disabled(mut self) -> MenuEntry {
        if let MenuEntry::Item { disabled, .. } = &mut self {
            *disabled = true;
        }
        self
    }

    /// Show `s` (e.g. `"Ctrl+S"`) at the right of the item; display only, no key binding.
    pub fn shortcut(mut self, s: &str) -> MenuEntry {
        if let MenuEntry::Item { shortcut, .. } = &mut self {
            *shortcut = Some(s.to_owned());
        }
        self
    }

    /// A selectable item that runs `on_select` when activated.
    pub fn item(label: &str, on_select: impl Fn() + 'static) -> MenuEntry {
        MenuEntry::Item { label: label.to_owned(), shortcut: None, disabled: false, destructive: false, on_select: Rc::new(on_select) }
    }

    /// A section heading with `text`.
    pub fn label(text: &str) -> MenuEntry {
        MenuEntry::Label(text.to_owned())
    }
}

/// Context handed to the dropdown trigger render closure.
pub struct MenuCtx {
    /// `true` while the menu is open.
    pub open: Rc<dyn Fn() -> bool>,
    /// Pointer and focus state of the trigger.
    pub ix: Ix,
}

/// Context handed to the dropdown item render closure.
pub struct MenuItemCtx {
    /// `true` while the item is the highlighted one (virtual highlight).
    pub highlighted: Rc<dyn Fn() -> bool>,
    /// The item is disabled.
    pub disabled: bool,
}

/// A menu opened from a trigger. Keys go to the trigger (the highlight is virtual): Enter/Space/
/// Down open, then Up/Down move over the enabled items, Enter/Space activate, Escape closes;
/// activating an item runs `on_select` and closes. `render_item` draws an item (a label and
/// separator are drawn by `render_other`).
pub fn dropdown_menu(
    entries: Vec<MenuEntry>,
    disabled: impl IntoFlag,
    render_trigger: impl FnOnce(MenuCtx) -> El,
    render_item: impl Fn(&MenuEntry, MenuItemCtx) -> El + 'static,
    render_other: impl Fn(&MenuEntry) -> El + 'static,
    render_panel: impl Fn(Vec<El>) -> El + 'static,
) -> El {
    let disabled = disabled.into_flag();
    let open = create_signal(false);
    let hi: Signal<Option<usize>> = create_signal(None);
    let ix = Ix::new();
    let anchor = Anchor::cell();
    let entries = Rc::new(entries);
    let off = {
        let e = entries.clone();
        move |i: usize| !matches!(&e[i], MenuEntry::Item { disabled: false, .. })
    };
    let trigger = render_trigger(MenuCtx { open: Rc::new(move || open.get()), ix });
    let activate = {
        let e = entries.clone();
        move |i: usize| {
            if let Some(MenuEntry::Item { on_select, disabled: false, .. }) = e.get(i) {
                let f = on_select.clone();
                open.set(false);
                f();
            }
        }
    };
    let (pd, kd) = (disabled.clone(), disabled);
    let (ke, koff, kact) = (entries.clone(), off.clone(), activate.clone());
    let nav = Nav::default();
    let first = {
        let (e, off) = (entries.clone(), off);
        move || Nav::first(e.len(), &|i| !matches!(&e[i], MenuEntry::Item { disabled: false, .. })).or_else(|| {
            let _ = &off;
            None
        })
    };
    let (fo, fo2) = (first.clone(), first);
    let a = anchor.clone();
    ix.attach(trigger)
        .focusable()
        .on_mount(move |id| a.set(Some(id)))
        .on_press(move |_| {
            if pd() {
                return;
            }
            if open.get_untracked() {
                open.set(false);
            } else {
                batch(|| {
                    hi.set(fo());
                    open.set(true);
                });
            }
        })
        .on_key(move |e| {
            let EventKind::Key(k) = e.kind else { return };
            if kd() {
                return;
            }
            let is_open = open.get_untracked();
            match k.key {
                Key::Down if !is_open => {
                    batch(|| {
                        hi.set(fo2());
                        open.set(true);
                    });
                    e.stop_propagation();
                    e.prevent_default();
                }
                Key::Enter | Key::Char(' ') if is_open => {
                    if let Some(i) = hi.get_untracked() {
                        kact(i);
                    }
                    e.stop_propagation();
                    e.prevent_default();
                }
                _ if is_open && nav.handles(k) => {
                    if let Some(to) = nav.key(k, ke.len(), hi.get_untracked(), &koff) {
                        hi.set(Some(to));
                    }
                    e.stop_propagation();
                    e.prevent_default();
                }
                _ => {}
            }
        })
        .child(menu_layer(
            Anchor::Ref(anchor),
            Placement::Below,
            Alignment::Start,
            4.0,
            move || open.get(),
            move || open.set(false),
            move || {
                let rows: Vec<El> = entries
                    .iter()
                    .enumerate()
                    .map(|(i, en)| match en {
                        MenuEntry::Item { disabled, .. } => {
                            let d = *disabled;
                            let act = activate.clone();
                            render_item(en, MenuItemCtx { highlighted: Rc::new(move || hi.get() == Some(i)), disabled: d })
                                .on_enter(move |_| {
                                    if !d {
                                        hi.set(Some(i))
                                    }
                                })
                                .on_press(move |_| act(i))
                        }
                        other => render_other(other),
                    })
                    .collect();
                render_panel(rows)
            },
        ))
}

// ---- toasts ----

/// Semantic kind of a toast.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToastVariant {
    /// Neutral.
    #[default]
    Default,
    /// Operation succeeded.
    Success,
    /// Operation failed.
    Error,
    /// Needs attention.
    Warning,
    /// Informational.
    Info,
}

/// Screen corner or edge where the toast stack sits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToastPosition {
    /// Top right corner.
    TopRight,
    /// Top left corner.
    TopLeft,
    /// Top edge, centred.
    TopCenter,
    /// Bottom right corner (default).
    #[default]
    BottomRight,
    /// Bottom left corner.
    BottomLeft,
    /// Bottom edge, centred.
    BottomCenter,
}

/// A toast in the stack.
#[derive(Debug, Clone, PartialEq)]
pub struct ToastData {
    /// Unique id returned by `push`, used to dismiss it.
    pub id: u32,
    /// Main text.
    pub message: String,
    /// Semantic kind.
    pub variant: ToastVariant,
    /// How long it stays; zero keeps it until dismissed.
    pub duration: Duration,
    /// Optional secondary text.
    pub description: Option<String>,
}

/// Options of a [`Toaster`].
pub struct ToasterOpts {
    /// Where the stack sits (default bottom right).
    pub position: ToastPosition,
    /// Most toasts shown at once; older ones are dropped (default 5).
    pub max_visible: usize,
    /// Duration of toasts pushed without one (default 3000 ms).
    pub default_duration: Duration,
    /// Space between toasts, in px (default 4).
    pub gap: f32,
    /// Space between the stack and the frame edge, in px (default 16).
    pub padding: f32,
}

impl Default for ToasterOpts {
    fn default() -> Self {
        ToasterOpts { position: ToastPosition::BottomRight, max_visible: 5, default_duration: Duration::from_millis(3000), gap: 4.0, padding: 16.0 }
    }
}

/// Handle to a toast stack: `toast` pushes (newest first, at most `max_visible`, each removed
/// after its duration unless zero), `dismiss` removes one.
#[derive(Clone)]
pub struct Toaster {
    toasts: Signal<Vec<ToastData>>,
    timers: Rc<RefCell<HashMap<u32, TimerId>>>,
    next: Rc<Cell<u32>>,
    opts: Rc<ToasterOpts>,
}

impl Toaster {
    /// A toast stack with the given options.
    pub fn new(opts: ToasterOpts) -> Toaster {
        Toaster { toasts: create_signal(Vec::new()), timers: Rc::default(), next: Rc::new(Cell::new(0)), opts: Rc::new(opts) }
    }

    /// Push a default-variant toast; returns its id.
    pub fn toast(&self, message: &str) -> u32 {
        self.push(message, ToastVariant::Default, None, None)
    }

    /// Push a toast with full options (`duration` `None` uses the default); returns its id.
    pub fn push(&self, message: &str, variant: ToastVariant, description: Option<&str>, duration: Option<Duration>) -> u32 {
        let id = self.next.get();
        self.next.set(id + 1);
        let data = ToastData {
            id,
            message: message.to_owned(),
            variant,
            duration: duration.unwrap_or(self.opts.default_duration),
            description: description.map(str::to_owned),
        };
        let dur = data.duration;
        let mut list = self.toasts.get_clone_untracked();
        list.insert(0, data);
        for t in list.split_off(list.len().min(self.opts.max_visible)) {
            if let Some(timer) = self.timers.borrow_mut().remove(&t.id) {
                clear_timer(timer);
            }
        }
        self.toasts.set(list);
        if !dur.is_zero() {
            let me = self.clone();
            let t = set_timeout(dur, move || me.dismiss(id));
            self.timers.borrow_mut().insert(id, t);
        }
        id
    }

    /// Remove the toast `id` (no-op if it is already gone).
    pub fn dismiss(&self, id: u32) {
        if let Some(t) = self.timers.borrow_mut().remove(&id) {
            clear_timer(t);
        }
        let list: Vec<ToastData> = self.toasts.get_clone_untracked().into_iter().filter(|t| t.id != id).collect();
        self.toasts.set(list);
    }

    /// Remove every toast.
    pub fn dismiss_all(&self) {
        for (_, t) in self.timers.borrow_mut().drain() {
            clear_timer(t);
        }
        self.toasts.set(Vec::new());
    }

    /// Currently visible toasts (tracked).
    pub fn visible(&self) -> Vec<ToastData> {
        self.toasts.get_clone()
    }

    /// The stack, mounted in the overlay layer at the configured corner; the pointer passes
    /// through the empty parts. Mount once, where the app builds its root.
    pub fn view(&self, render: impl Fn(&ToastData, Rc<dyn Fn()>) -> El + 'static) -> El {
        let (ax, ay) = match self.opts.position {
            ToastPosition::TopRight => (Justify::End, Align::Start),
            ToastPosition::TopLeft => (Justify::Start, Align::Start),
            ToastPosition::TopCenter => (Justify::Center, Align::Start),
            ToastPosition::BottomRight => (Justify::End, Align::End),
            ToastPosition::BottomLeft => (Justify::Start, Align::End),
            ToastPosition::BottomCenter => (Justify::Center, Align::End),
        };
        let (me, me2) = (self.clone(), self.clone());
        let render = Rc::new(render);
        // Rows are keyed by id; cross axis (vertical) via the column's justification.
        let list = each(move || me.toasts.get_clone(), |t| t.id, move |t| {
            let m = me2.clone();
            let id = t.id;
            render(&t, Rc::new(move || m.dismiss(id)))
        })
        .column()
        .gap(self.opts.gap)
        .passthrough(true);
        let vertical = if ay == Align::End { Justify::End } else { Justify::Start };
        let horizontal = match ax {
            Justify::End => Align::End,
            Justify::Center => Align::Center,
            _ => Align::Start,
        };
        boxed()
            .column()
            .width(pct(100.0))
            .height(pct(100.0))
            .padding(self.opts.padding)
            .justify(vertical)
            .align(horizontal)
            .passthrough(true)
            .child(list)
            .portal(Anchor::Point(0.0, 0.0), Placement::Below, Alignment::Start, 0.0)
    }
}

#[allow(dead_code)]
fn unused(_: Flag) {}
