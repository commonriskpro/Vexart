//! Input components: button, checkbox/switch (`toggle`), radio group, slider, input and
//! textarea (one editor), select and combobox.

use super::editor::Doc;
use super::nav::Nav;
use super::overlays::menu_layer;
use super::{is_activate, no, Flag, IntoFlag, Ix, Model};
use crate::dynamic::each;
use crate::events::{Button, EventKind, Key};
use crate::portal::{Alignment, Anchor, Placement};
use crate::reactive::{batch, create_memo, create_signal, untrack, ReadSignal, Signal};
use crate::style::*;
use crate::tree::NodeId;
use crate::ui::{boxed, text, El};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use vexart_core::Color;

/// A colour that may change (theme tokens): the headless layer never picks colours itself.
pub type Paint = Rc<dyn Fn() -> Color>;

/// A reactive prop closure over a shared paint.
pub fn wrap(p: &Paint) -> impl Fn() -> Color + 'static {
    let p = p.clone();
    move || p()
}

/// A [`Paint`] that is always `c`.
pub fn paint(c: Color) -> Paint {
    Rc::new(move || c)
}

// ---- button ----

/// Context handed to the button render closure.
pub struct ButtonCtx {
    /// Hover, press and focus signals.
    pub ix: Ix,
    /// Whether the button is disabled.
    pub disabled: Flag,
}

/// A focusable, hoverable, pressable element: a click, Enter or Space calls `on_press` unless
/// `disabled`. `render` supplies the visuals from the pointer/focus signals.
pub fn button(disabled: impl IntoFlag, on_press: impl Fn() + 'static, render: impl FnOnce(ButtonCtx) -> El) -> El {
    let ix = Ix::new();
    let disabled = disabled.into_flag();
    let dis = disabled.clone();
    ix.attach(render(ButtonCtx { ix, disabled })).focusable().on_press(move |_| {
        if !dis() {
            on_press();
        }
    })
}

// ---- toggle (checkbox, switch) ----

/// Context handed to the checkbox/switch render closure.
pub struct ToggleCtx {
    /// `true` while the control is on.
    pub checked: Rc<dyn Fn() -> bool>,
    /// Hover, press and focus signals.
    pub ix: Ix,
    /// Whether the control is disabled.
    pub disabled: Flag,
}

/// A two-state control: a click, Enter or Space flips `model`.
pub fn toggle(model: impl Into<Model<bool>>, disabled: impl IntoFlag, render: impl FnOnce(ToggleCtx) -> El) -> El {
    let model: Model<bool> = model.into();
    let ix = Ix::new();
    let disabled = disabled.into_flag();
    let (dis, m) = (disabled.clone(), model.clone());
    let ctx = ToggleCtx { checked: Rc::new(model.reader()), ix, disabled };
    ix.attach(render(ctx)).focusable().on_press(move |_| {
        if !dis() {
            m.set(!m.get());
        }
    })
}

/// A checkbox: a [`toggle`] drawn as a box.
pub fn checkbox(model: impl Into<Model<bool>>, disabled: impl IntoFlag, render: impl FnOnce(ToggleCtx) -> El) -> El {
    toggle(model, disabled, render)
}

/// A switch: a [`toggle`] drawn as a sliding knob.
pub fn switch(model: impl Into<Model<bool>>, disabled: impl IntoFlag, render: impl FnOnce(ToggleCtx) -> El) -> El {
    toggle(model, disabled, render)
}

// ---- radio group ----

/// One option of a radio group.
#[derive(Debug, Clone, PartialEq)]
pub struct RadioOption {
    /// Value stored in the model when selected.
    pub value: String,
    /// Text shown for the option.
    pub label: String,
    /// Skipped by keyboard navigation and not clickable.
    pub disabled: bool,
}

impl RadioOption {
    /// An enabled option.
    pub fn new(value: &str, label: &str) -> RadioOption {
        RadioOption { value: value.to_owned(), label: label.to_owned(), disabled: false }
    }
}

/// Context handed to the radio option render closure.
pub struct RadioCtx {
    /// `true` while this option is the selected one.
    pub selected: Rc<dyn Fn() -> bool>,
    /// The group has focus and this is the selected option (the keyboard "current").
    pub focused: Rc<dyn Fn() -> bool>,
    /// `true` while the pointer is over the option.
    pub hover: Signal<bool>,
    /// The option is disabled.
    pub disabled: bool,
}

/// One value out of several. The group is the focus stop: arrows (and `hjkl`) move the selection
/// to the next enabled option; clicking an option selects it. `render_option` draws one option,
/// `render_group` lays the options out.
pub fn radio_group(
    model: impl Into<Model<String>>,
    options: Vec<RadioOption>,
    disabled: impl IntoFlag,
    render_option: impl Fn(&RadioOption, RadioCtx) -> El,
    render_group: impl FnOnce(Vec<El>) -> El,
) -> El {
    let model: Model<String> = model.into();
    let disabled = disabled.into_flag();
    let focused = create_signal(false);
    let vals: Rc<Vec<(String, bool)>> = Rc::new(options.iter().map(|o| (o.value.clone(), o.disabled)).collect());
    let els: Vec<El> = options
        .iter()
        .map(|o| {
            let (v, m, dis) = (o.value.clone(), model.clone(), disabled.clone());
            let (sv, sm, fv, fm) = (v.clone(), model.clone(), v.clone(), model.clone());
            let hover = create_signal(false);
            let ctx = RadioCtx {
                selected: Rc::new(move || sm.get() == sv),
                focused: Rc::new(move || focused.get() && fm.get() == fv),
                hover,
                disabled: o.disabled,
            };
            let odis = o.disabled;
            render_option(o, ctx).on_enter(move |_| hover.set(true)).on_leave(move |_| hover.set(false)).on_press(move |e| {
                if !odis && !dis() {
                    m.set(v.clone());
                    e.focus_current();
                }
            })
        })
        .collect();
    let (m, dis) = (model, disabled);
    let nav = Nav { orientation: super::nav::Orientation::Both, looping: true, ..Nav::default() };
    render_group(els)
        .focusable()
        .on_focus(move |_| focused.set(true))
        .on_blur(move |_| focused.set(false))
        .on_key(move |e| {
            let EventKind::Key(k) = e.kind else { return };
            if dis() {
                return;
            }
            let cur = untrack(|| m.get());
            let at = vals.iter().position(|(v, _)| *v == cur);
            if let Key::Char(' ') | Key::Enter = k.key {
                if at.is_none() {
                    if let Some(i) = Nav::first(vals.len(), &|i| vals[i].1) {
                        m.set(vals[i].0.clone());
                    }
                }
                e.stop_propagation();
                return;
            }
            if !nav.handles(k) {
                return;
            }
            if let Some(i) = nav.key(k, vals.len(), at, &|i| vals[i].1) {
                m.set(vals[i].0.clone());
            }
            e.prevent_default();
            e.stop_propagation();
        })
}

// ---- slider ----

/// Context handed to the slider render closure.
pub struct SliderCtx {
    /// The current value, in `min..=max`.
    pub value: Rc<dyn Fn() -> f32>,
    /// 0..=100.
    pub percent: Rc<dyn Fn() -> f32>,
    /// Hover, press and focus signals.
    pub ix: Ix,
    /// Whether the slider is disabled.
    pub disabled: Flag,
}

/// Range and steps of a [`slider`].
pub struct SliderOpts {
    /// Lowest value (default 0).
    pub min: f32,
    /// Highest value (default 100).
    pub max: f32,
    /// Increment of the arrow keys (default 1).
    pub step: f32,
    /// Increment of PageUp/PageDown; `None` means ten steps.
    pub large_step: Option<f32>,
}

impl Default for SliderOpts {
    fn default() -> Self {
        SliderOpts { min: 0.0, max: 100.0, step: 1.0, large_step: None }
    }
}

/// A numeric value in `min..=max`. Arrows (and `hjkl`) move by `step`, PageUp/PageDown by
/// `large_step` (default ten steps), Home/End jump to the ends; the element returned by `render`
/// is the focus stop and the track: pressing and dragging on it sets the value from the pointer.
pub fn slider(model: impl Into<Model<f32>>, opts: SliderOpts, disabled: impl IntoFlag, render: impl FnOnce(SliderCtx) -> El) -> El {
    let model: Model<f32> = model.into();
    let disabled = disabled.into_flag();
    let ix = Ix::new();
    let SliderOpts { min, max, step, large_step } = opts;
    let large = large_step.unwrap_or(step * 10.0);
    let snap = move |v: f32| -> f32 {
        let v = v.clamp(min, max);
        if step <= 0.0 {
            return v;
        }
        let snapped = min + ((v - min) / step).round() * step;
        snapped.clamp(min, max)
    };
    let reader = model.reader();
    let percent = {
        let r = model.reader();
        move || if max > min { (r() - min) / (max - min) * 100.0 } else { 0.0 }
    };
    let ctx = SliderCtx { value: Rc::new(reader), percent: Rc::new(percent), ix, disabled: disabled.clone() };
    let (km, kd) = (model.clone(), disabled.clone());
    let (dm, dd) = (model.clone(), disabled.clone());
    let (mm, md) = (model, disabled);
    let from_pointer = move |m: &Model<f32>, x: f32, rect: [f32; 4]| {
        if rect[2] <= 0.0 {
            return;
        }
        let t = ((x - rect[0]) / rect[2]).clamp(0.0, 1.0);
        m.set(snap(min + t * (max - min)));
    };
    ix.attach(render(ctx))
        .focusable()
        .on_mouse_down(move |e| {
            ix.press.set(true);
            if md() {
                return;
            }
            if let EventKind::MouseDown { x, button: Button::Left, .. } = e.kind {
                from_pointer(&mm, x, e.rect());
                e.capture_pointer();
            }
        })
        .on_drag(move |e| {
            if dd() {
                return;
            }
            if let EventKind::Drag { x, .. } = e.kind {
                from_pointer(&dm, x, e.rect());
            }
        })
        .on_key(move |e| {
            let EventKind::Key(k) = e.kind else { return };
            if kd() || k.mods.ctrl || k.mods.alt || k.mods.meta {
                return;
            }
            let cur = untrack(|| km.get());
            let to = match k.key {
                Key::Right | Key::Up => cur + step,
                Key::Left | Key::Down => cur - step,
                Key::Char(c) if matches!(c.to_ascii_lowercase(), 'l' | 'k') => cur + step,
                Key::Char(c) if matches!(c.to_ascii_lowercase(), 'h' | 'j') => cur - step,
                Key::PageUp => cur + large,
                Key::PageDown => cur - large,
                Key::Home => min,
                Key::End => max,
                _ => return,
            };
            km.set(to.clamp(min, max));
            e.prevent_default();
            e.stop_propagation();
        })
}

// ---- editor: input and textarea ----

/// Colours and size of the text inside an editor.
#[derive(Clone)]
pub struct EditorTheme {
    /// Colour of the text.
    pub text: Paint,
    /// Colour of the placeholder.
    pub placeholder: Paint,
    /// Colour of the caret.
    pub caret: Paint,
    /// Colour of the selection highlight.
    pub selection: Paint,
    /// Font size, in px.
    pub size: f32,
}

#[derive(Default)]
struct History {
    undo: Vec<(String, usize)>,
    redo: Vec<(String, usize)>,
    /// The last edit was typing a character (consecutive typing is one undo step).
    typing: bool,
}

/// Context handed to the input/textarea render closure.
pub struct EditorCtx {
    /// Hover, press and focus signals.
    pub ix: Ix,
    /// Whether the editor is disabled.
    pub disabled: Flag,
    /// `true` while the text is empty (the placeholder shows).
    pub empty: Rc<dyn Fn() -> bool>,
    /// Number of lines (multi-line editors), tracked.
    pub lines: Rc<dyn Fn() -> usize>,
}

/// Options of an input or textarea.
pub struct EditorOpts {
    /// The text.
    pub value: Model<String>,
    /// Text shown while the value is empty.
    pub placeholder: String,
    /// Whether the editor is disabled.
    pub disabled: Flag,
    /// Several lines (textarea) instead of one (input).
    pub multiline: bool,
    /// Maximum length in characters; `None` is unlimited.
    pub max_length: Option<usize>,
    /// Called with the value on Enter (single-line) or Ctrl+Enter (multi-line).
    pub on_submit: Option<Rc<dyn Fn(String)>>,
    /// Text colours and size.
    pub theme: EditorTheme,
    /// Custom key bindings; they take precedence over the built-in keys.
    pub key_bindings: Vec<crate::headless::editor::KeyBinding>,
    /// Imperative access to the editor once it is built (see [`EditorHandle`]).
    pub handle: Option<EditorHandle>,
}

/// Programmatic control of an `input` or `textarea` (`TextareaHandle`): read and replace the
/// text, move the caret, select, focus. Create one with `EditorHandle::new()`, pass it to the
/// component (`Textarea::handle`, `Input::handle`, `EditorOpts::handle`) and use it from event
/// handlers or effects. Clones share one editor. Before the component is built (and after it is
/// removed) reads return empty values and writes do nothing.
///
/// Changes made through the handle are not recorded in the undo history, and they respect the
/// editor's `max_length` (an over-long write is refused, returning `false`). Call it from event
/// handlers, effects and timers, which run inside the app's reactive root (from other code, wrap
/// the call in `App::in_root`).
#[derive(Clone, Default)]
pub struct EditorHandle {
    inner: Rc<RefCell<Option<HandleInner>>>,
}

#[derive(Clone)]
struct HandleInner {
    value: Model<String>,
    cursor: Signal<usize>,
    anchor: Signal<Option<usize>>,
    focus: Signal<bool>,
    max_length: Option<usize>,
    node: Rc<Cell<Option<NodeId>>>,
}

impl EditorHandle {
    /// A handle not yet attached to an editor.
    pub fn new() -> EditorHandle {
        EditorHandle::default()
    }

    fn with<R>(&self, f: impl FnOnce(&HandleInner) -> R) -> Option<R> {
        self.inner.borrow().as_ref().map(f)
    }

    fn doc(h: &HandleInner) -> Doc {
        let text = h.value.get_untracked_text();
        let len = text.chars().count();
        Doc { cursor: untrack(|| h.cursor.get()).min(len), anchor: untrack(|| h.anchor.get()).map(|a| a.min(len)), text }
    }

    fn put(h: &HandleInner, doc: Doc) -> bool {
        if h.max_length.is_some_and(|m| doc.len() > m) {
            return false;
        }
        batch(|| {
            if h.value.get_untracked_text() != doc.text {
                h.value.set(doc.text);
            }
            h.cursor.set(doc.cursor);
            h.anchor.set(doc.anchor);
        });
        true
    }

    /// The whole text (`plainText`).
    pub fn text(&self) -> String {
        self.with(|h| h.value.get_untracked_text()).unwrap_or_default()
    }

    /// Replace the whole text; the caret goes to the end (`setText`).
    pub fn set_text(&self, text: &str) -> bool {
        self.with(|h| Self::put(h, Doc::new(text))).unwrap_or(false)
    }

    /// Insert at the caret, replacing the selection if there is one (`insertText`).
    pub fn insert_text(&self, text: &str) -> bool {
        self.with(|h| {
            let mut doc = Self::doc(h);
            doc.insert(text);
            Self::put(h, doc)
        })
        .unwrap_or(false)
    }

    /// Remove all text (`clear`).
    pub fn clear(&self) -> bool {
        self.set_text("")
    }

    /// The text in characters `start..end` (`getTextRange`), clamped to the text.
    pub fn text_range(&self, start: usize, end: usize) -> String {
        self.text().chars().skip(start).take(end.saturating_sub(start)).collect()
    }

    /// Caret position as a character offset (`cursorOffset`).
    pub fn cursor(&self) -> usize {
        self.with(|h| Self::doc(h).cursor).unwrap_or(0)
    }

    /// Caret as `(row, column)`, both 0-based (`cursorRow`, `cursorCol`).
    pub fn cursor_row_col(&self) -> (usize, usize) {
        self.with(|h| {
            let d = Self::doc(h);
            d.line_col(d.cursor)
        })
        .unwrap_or((0, 0))
    }

    /// Move the caret to character `offset` (clamped) and drop the selection.
    pub fn set_cursor(&self, offset: usize) {
        self.with(|h| {
            let mut d = Self::doc(h);
            d.cursor = offset.min(d.len());
            d.anchor = None;
            Self::put(h, d)
        });
    }

    /// Caret to the end of the text (`gotoBufferEnd`).
    pub fn goto_buffer_end(&self) {
        self.set_cursor(usize::MAX);
    }

    /// Caret to the end of its line (`gotoLineEnd`).
    pub fn goto_line_end(&self) {
        let at = self.with(|h| {
            let d = Self::doc(h);
            let (row, _) = d.line_col(d.cursor);
            d.index_of(row, usize::MAX)
        });
        if let Some(i) = at {
            self.set_cursor(i);
        }
    }

    /// Select characters `start..end` (either order, clamped); the caret goes to `end`.
    pub fn select(&self, start: usize, end: usize) {
        self.with(|h| {
            let mut d = Self::doc(h);
            let n = d.len();
            (d.anchor, d.cursor) = (Some(start.min(n)), end.min(n));
            Self::put(h, d)
        });
    }

    /// Select all the text.
    pub fn select_all(&self) {
        self.select(0, usize::MAX);
    }

    /// The selected range `(start, end)` in characters, if any.
    pub fn selection(&self) -> Option<(usize, usize)> {
        self.with(|h| Self::doc(h).selection()).flatten()
    }

    /// The selected text (empty without a selection).
    pub fn selected_text(&self) -> String {
        self.with(|h| Self::doc(h).selected_text()).unwrap_or_default()
    }

    /// The editor has keyboard focus (tracked when read in an effect or binding).
    pub fn focused(&self) -> bool {
        self.with(|h| h.focus.get()).unwrap_or(false)
    }

    /// Give the editor keyboard focus at the next frame (`focus`).
    pub fn focus(&self) {
        if let Some(n) = self.with(|h| h.node.clone()) {
            crate::reactive::push_focus(crate::reactive::FocusOp::Focus(n));
        }
    }

    /// Take focus away if the editor has it (`blur`).
    pub fn blur(&self) {
        if self.with(|h| h.focus.get_untracked()) == Some(true) {
            crate::hooks::clear_focus();
        }
    }
}

impl EditorOpts {
    /// Options for `value` and `theme`: empty placeholder, enabled, single line, no limit, no submit handler or key bindings.
    pub fn new(value: impl Into<Model<String>>, theme: EditorTheme) -> EditorOpts {
        EditorOpts { value: value.into(), placeholder: String::new(), disabled: no(), multiline: false, max_length: None, on_submit: None, theme, key_bindings: Vec::new(), handle: None }
    }
}

/// What the text view needs from the document, recomputed when it changes.
#[derive(Clone, PartialEq, Default)]
struct View {
    lines: Vec<String>,
    /// Selection as ((line, col), (line, col)) in order, if any.
    sel: Option<((usize, usize), (usize, usize))>,
    cursor: (usize, usize),
    /// The caret is at the selection's start (otherwise its end).
    head_first: bool,
}

impl View {
    fn of(doc: &Doc) -> View {
        let sel = doc.selection().map(|(s, e)| (doc.line_col(s), doc.line_col(e)));
        View {
            lines: doc.text.split('\n').map(str::to_owned).collect(),
            sel,
            cursor: doc.line_col(doc.cursor),
            head_first: doc.selection().is_some_and(|(s, _)| s == doc.cursor),
        }
    }

    /// `(before, selected, after)` of line `i` in characters.
    fn parts(&self, i: usize) -> (String, String, String) {
        let Some(line) = self.lines.get(i) else { return Default::default() };
        let n = line.chars().count();
        let (s, e) = match self.sel {
            Some((a, b)) if i >= a.0 && i <= b.0 => (if i == a.0 { a.1 } else { 0 }, if i == b.0 { b.1 } else { n }),
            _ => {
                let c = if self.cursor.0 == i { self.cursor.1.min(n) } else { 0 };
                (c, c)
            }
        };
        let take = |from: usize, to: usize| line.chars().skip(from).take(to - from).collect::<String>();
        (take(0, s), take(s, e), take(e, n))
    }

    fn caret_before_sel(&self, i: usize) -> bool {
        self.cursor.0 == i && (self.sel.is_none() || self.head_first)
    }

    fn caret_after_sel(&self, i: usize) -> bool {
        self.cursor.0 == i && self.sel.is_some() && !self.head_first
    }
}

const CARET_MARGIN: f32 = 12.0;

/// Half period of the caret blink (the usual terminal / GUI default).
pub const CARET_BLINK: std::time::Duration = std::time::Duration::from_millis(530);

/// The editor behind `input` and `textarea`: caret, selection (Shift+movement), word movement,
/// kill-line, undo/redo, copy/cut (OSC 52) and paste. `render` receives the editor content
/// (the line rows) and wraps it in the field's box; the returned element is the focus stop.
pub fn editor(opts: EditorOpts, render: impl FnOnce(EditorCtx, El) -> El) -> El {
    let EditorOpts { value, placeholder, disabled, multiline, max_length, on_submit, theme, key_bindings, handle } = opts;
    let ix = Ix::new();
    let cursor = create_signal(value.get_untracked_len());
    let anchor: Signal<Option<usize>> = create_signal(None);
    let hist: Rc<RefCell<History>> = Rc::default();
    let view: ReadSignal<View> = {
        let v = value.reader();
        create_memo(move || {
            let text = v();
            let len = text.chars().count();
            let mut doc = Doc { text, cursor: cursor.get().min(len), anchor: anchor.get().map(|a| a.min(len)) };
            doc.cursor = doc.cursor.min(doc.len());
            View::of(&doc)
        })
    };
    // The caret blinks while the field has focus: a timer exists only then (an unfocused field
    // costs nothing), and any key or click shows the caret and restarts the cycle.
    let blink = create_signal(true);
    let node_cell: Rc<Cell<Option<NodeId>>> = Rc::new(Cell::new(None));
    if let Some(h) = &handle {
        *h.inner.borrow_mut() = Some(HandleInner { value: value.clone(), cursor, anchor, focus: ix.focus, max_length, node: node_cell.clone() });
        let inner = h.inner.clone();
        crate::reactive::on_cleanup(move || *inner.borrow_mut() = None);
    }
    let blink_timer: Rc<Cell<Option<crate::timers::TimerId>>> = Rc::new(Cell::new(None));
    let restart_blink = {
        let timer = blink_timer.clone();
        move |on: bool| {
            if let Some(t) = timer.take() {
                crate::timers::clear_timer(t);
            }
            blink.set(true);
            if on {
                timer.set(Some(crate::timers::set_interval(CARET_BLINK, move || blink.set(!blink.get_untracked()))));
            }
        }
    };
    {
        let timer = blink_timer.clone();
        crate::reactive::on_cleanup(move || {
            if let Some(t) = timer.take() {
                crate::timers::clear_timer(t);
            }
        });
    }
    let rows_by_line: Rc<RefCell<Vec<Option<NodeId>>>> = Rc::default();
    let caret_a: Rc<Cell<Option<NodeId>>> = Rc::new(Cell::new(None));
    let caret_b: Rc<Cell<Option<NodeId>>> = Rc::new(Cell::new(None));
    let caret_h = (theme.size * 1.2).ceil().max(1.0);
    let line_row = {
        let (theme, ca, cb, by_line) = (theme.clone(), caret_a.clone(), caret_b.clone(), rows_by_line.clone());
        move |i: usize| -> El {
            let caret = |cell: Rc<Cell<Option<NodeId>>>, show: fn(&View, usize) -> bool, theme: &EditorTheme| {
                let c = theme.caret.clone();
                boxed()
                    // Only the caret's own line spends width on it, so the other lines stay put.
                    .width(move || px(if ix.focus.get() && view.with(|v| show(v, i)) { 1.5 } else { 0.0 }))
                    .height(px(caret_h))
                    .shrink(0.0)
                    .bg(move || if ix.focus.get() && blink.get() && view.with(|v| show(v, i)) { c() } else { Color::TRANSPARENT })
                    .on_mount(move |id| cell.set(Some(id)))
            };
            let sel = theme.selection.clone();
            let by_line = by_line.clone();
            boxed().row().align(Align::Center).shrink(0.0).on_mount(move |id| {
                let mut rows = by_line.borrow_mut();
                if rows.len() <= i {
                    rows.resize(i + 1, None);
                }
                rows[i] = Some(id);
            }).children((
                text(move || view.with(|v| v.parts(i).0)).size(theme.size).color(wrap(&theme.text)).nowrap(true),
                caret(ca.clone(), View::caret_before_sel, &theme),
                boxed()
                    .bg(move || if view.with(|v| !v.parts(i).1.is_empty()) { sel() } else { Color::TRANSPARENT })
                    .child(text(move || view.with(|v| v.parts(i).1)).size(theme.size).color(wrap(&theme.text)).nowrap(true)),
                caret(cb.clone(), View::caret_after_sel, &theme),
                text(move || view.with(|v| v.parts(i).2)).size(theme.size).color(wrap(&theme.text)).nowrap(true),
            ))
        }
    };
    let line_count = move || view.with(|v| v.lines.len());
    let rows = if multiline {
        boxed().column().shrink(0.0).child(each(move || (0..line_count()).collect::<Vec<_>>(), |i| *i, line_row).column())
    } else {
        boxed().row().align(Align::Center).shrink(0.0).child(line_row(0))
    };
    // The placeholder shows while the field is empty and unfocused (like the TypeScript input).
    let ph = text(placeholder).size(theme.size).color(wrap(&theme.placeholder)).nowrap(true).hidden({
        let v = value.reader();
        move || !v().is_empty() || ix.focus.get()
    });
    let content = boxed().row().shrink(0.0).children((rows, ph));
    let ctx = EditorCtx {
        ix,
        disabled: disabled.clone(),
        empty: { let v = value.reader(); Rc::new(move || v().is_empty()) },
        lines: Rc::new(line_count),
    };
    let apply = {
        let (value, hist) = (value.clone(), hist.clone());
        move |mut doc: Doc, record: bool| {
            if let Some(max) = max_length {
                if doc.len() > max {
                    return false;
                }
            }
            let _ = record;
            batch(|| {
                if value.get_untracked_text() != doc.text {
                    value.set(std::mem::take(&mut doc.text));
                }
                cursor.set(doc.cursor);
                anchor.set(doc.anchor);
            });
            let _ = &hist;
            true
        }
    };
    let snapshot = {
        let value = value.clone();
        move || Doc { text: value.get_untracked_text(), cursor: cursor.get_untracked().min(value.get_untracked_len()), anchor: anchor.get_untracked() }
    };
    let push_history = {
        let hist = hist.clone();
        move |before: &Doc, typing: bool| {
            let mut h = hist.borrow_mut();
            if !(typing && h.typing) {
                h.undo.push((before.text.clone(), before.cursor));
                if h.undo.len() > 200 {
                    h.undo.remove(0);
                }
            }
            h.redo.clear();
            h.typing = typing;
        }
    };
    let (key_value, key_dis, key_hist) = (value.clone(), disabled.clone(), hist.clone());
    let (paste_dis, paste_apply, paste_snap, paste_push) = (disabled.clone(), apply.clone(), snapshot.clone(), push_history.clone());
    let (key_apply, key_snap, key_push) = (apply, snapshot, push_history);
    let (ra, rb) = (caret_a, caret_b);
    let (key_blink, focus_blink, blur_blink) = (restart_blink.clone(), restart_blink.clone(), restart_blink.clone());
    // Mouse: press places the caret (and anchors a selection), dragging extends it.
    let at = {
        let (rows, value) = (rows_by_line, value.clone());
        move |e: &mut crate::events::Event, x: f32, y: f32| -> Option<usize> {
            let ids: Vec<NodeId> = rows.borrow().iter().flatten().copied().collect();
            let mut line = None;
            for (n, id) in ids.iter().enumerate() {
                let r = e.node_rect(*id)?;
                line = Some(n);
                if y < r[1] + r[3] {
                    break;
                }
            }
            let line = line?;
            let col = e.char_index(ids[line], x)?;
            Some(Doc::new(&value.get_untracked_text()).index_of(line, col))
        }
    };
    let (down_at, drag_at, down_dis, down_blink) = (at.clone(), at, disabled.clone(), restart_blink);
    ix.attach(render(ctx, content))
        .on_mount(move |id| node_cell.set(Some(id)))
        .focusable()
        .on_focus(move |_| focus_blink(true))
        .on_blur(move |_| blur_blink(false))
        .on_mouse_down(move |e| {
            let EventKind::MouseDown { x, y, button: Button::Left } = e.kind else { return };
            if down_dis() {
                return;
            }
            if let Some(i) = down_at(e, x, y) {
                batch(|| {
                    cursor.set(i);
                    anchor.set(Some(i));
                });
                down_blink(ix.focus.get_untracked());
                e.capture_pointer();
            }
        })
        .on_drag(move |e| {
            let EventKind::Drag { x, y } = e.kind else { return };
            if let Some(i) = drag_at(e, x, y) {
                cursor.set(i);
            }
        })
        .on_key(move |e| {
            let EventKind::Key(k) = e.kind else { return };
            if key_dis() {
                return;
            }
            key_blink(true);
            let bound = key_bindings.iter().find(|b| b.matches(k));
            if let Some(b) = bound.filter(|b| b.action == crate::headless::editor::KeyAction::Submit) {
                let _ = b;
                if let Some(f) = on_submit.as_ref() {
                    f(key_value.get_untracked_text());
                }
                e.stop_propagation();
                return;
            }
            let k = bound.and_then(|b| b.canonical(k)).unwrap_or(k);
            if let (Key::Enter, Some(f)) = (k.key, on_submit.as_ref()) {
                if !multiline || k.mods.ctrl {
                    f(key_value.get_untracked_text());
                    e.stop_propagation();
                    return;
                }
            }
            let mut doc = key_snap();
            let before = doc.clone();
            let out = doc.key(k, multiline);
            if !out.handled {
                return;
            }
            e.stop_propagation();
            e.prevent_default();
            if out.copy {
                crate::host::copy_to_clipboard(&before.selected_text());
            }
            if out.undo || out.redo {
                let mut h = key_hist.borrow_mut();
                h.typing = false;
                let (from, to) = if out.undo { (&mut h.undo, true) } else { (&mut h.redo, false) };
                let Some((t, c)) = from.pop() else { return };
                let cur = (before.text.clone(), before.cursor);
                if to {
                    h.redo.push(cur);
                } else {
                    h.undo.push(cur);
                }
                drop(h);
                key_apply(Doc { text: t, cursor: c, anchor: None }, false);
            } else {
                if out.edited {
                    let typing = matches!(k.key, Key::Char(_)) && !k.mods.ctrl;
                    if !key_apply(doc.clone(), true) {
                        return;
                    }
                    key_push(&before, typing);
                } else {
                    key_hist.borrow_mut().typing = false;
                    key_apply(doc.clone(), false);
                }
            }
            let target = if doc.selection().is_some() && !before_head_first(&doc) { rb.get() } else { ra.get() };
            if let Some(id) = target.or(ra.get()) {
                e.reveal(id, CARET_MARGIN);
            }
        })
        .on_paste(move |e| {
            let EventKind::Paste(t) = e.kind else { return };
            if paste_dis() {
                return;
            }
            let clean: String = t.chars().filter(|c| !c.is_control() || (multiline && *c == '\n')).collect();
            let mut doc = paste_snap();
            let before = doc.clone();
            doc.insert(&clean);
            if paste_apply(doc, true) {
                paste_push(&before, false);
            }
            e.stop_propagation();
        })
}

fn before_head_first(doc: &Doc) -> bool {
    doc.selection().is_some_and(|(s, _)| s == doc.cursor)
}

impl Model<String> {
    fn get_untracked_text(&self) -> String {
        untrack(|| self.get())
    }
    fn get_untracked_len(&self) -> usize {
        untrack(|| self.get()).chars().count()
    }
}

// ---- select ----

/// One option of a select.
#[derive(Debug, Clone, PartialEq)]
pub struct SelectOption {
    /// Value stored in the model when selected.
    pub value: String,
    /// Text shown for the option.
    pub label: String,
    /// Skipped by navigation and not selectable.
    pub disabled: bool,
}

impl SelectOption {
    /// An enabled option.
    pub fn new(value: &str, label: &str) -> SelectOption {
        SelectOption { value: value.to_owned(), label: label.to_owned(), disabled: false }
    }
}

/// Context handed to the select trigger render closure.
pub struct SelectCtx {
    /// `true` while the menu is open.
    pub open: Rc<dyn Fn() -> bool>,
    /// Hover, press and focus signals of the trigger.
    pub ix: Ix,
    /// Whether the select is disabled.
    pub disabled: Flag,
    /// Label of the selected option, or empty.
    pub label: Rc<dyn Fn() -> String>,
}

/// Context handed to the select option render closure.
pub struct OptionCtx {
    /// `true` while this option is the selected value.
    pub selected: Rc<dyn Fn() -> bool>,
    /// `true` while this option is the highlighted one.
    pub highlighted: Rc<dyn Fn() -> bool>,
    /// The option is disabled.
    pub disabled: bool,
}

/// A value out of a list shown in a floating menu below the trigger. On the trigger: Enter/Space
/// opens (and selects the highlighted option while open), Down/Up open or move the highlight,
/// Escape closes; a click outside the menu closes it.
pub fn select(
    model: impl Into<Model<String>>,
    options: Vec<SelectOption>,
    disabled: impl IntoFlag,
    render_trigger: impl FnOnce(SelectCtx) -> El,
    render_option: impl Fn(&SelectOption, OptionCtx) -> El + 'static,
    render_list: impl Fn(Vec<El>) -> El + 'static,
) -> El {
    let model: Model<String> = model.into();
    let disabled = disabled.into_flag();
    let open = create_signal(false);
    let hi: Signal<Option<usize>> = create_signal(None);
    let ix = Ix::new();
    let options = Rc::new(options);
    let anchor = Anchor::cell();
    let label = {
        let (m, o) = (model.clone(), options.clone());
        move || {
            let v = m.get();
            o.iter().find(|x| x.value == v).map(|x| x.label.clone()).unwrap_or_default()
        }
    };
    let ctx = SelectCtx { open: Rc::new(move || open.get()), ix, disabled: disabled.clone(), label: Rc::new(label) };
    let trigger = render_trigger(ctx);
    let off = {
        let o = options.clone();
        move |i: usize| o[i].disabled
    };
    let open_menu = {
        let (m, o, off) = (model.clone(), options.clone(), off.clone());
        move || {
            let cur = untrack(|| m.get());
            let at = o.iter().position(|x| x.value == cur).or_else(|| Nav::first(o.len(), &off));
            batch(|| {
                hi.set(at);
                open.set(true);
            });
        }
    };
    let (pm, po, pdis, popen) = (model.clone(), options.clone(), disabled.clone(), open_menu.clone());
    let (km, ko, kdis, kopen, koff) = (model.clone(), options.clone(), disabled.clone(), open_menu, off.clone());
    let nav = Nav::default();
    let trigger = ix
        .attach(trigger)
        .focusable()
        .on_mouse_down(move |_| ix.press.set(true))
        .on_press(move |_| {
            if pdis() {
                return;
            }
            if open.get_untracked() {
                open.set(false);
            } else {
                popen();
            }
            let _ = (&pm, &po);
        })
        .on_blur(move |_| ix.focus.set(false))
        .on_key(move |e| {
            let EventKind::Key(k) = e.kind else { return };
            if kdis() {
                return;
            }
            let is_open = untrack(|| open.get());
            match k.key {
                Key::Enter | Key::Char(' ') if is_open && !k.mods.ctrl => {
                    if let Some(i) = untrack(|| hi.get()) {
                        km.set(ko[i].value.clone());
                    }
                    open.set(false);
                    e.stop_propagation();
                    e.prevent_default();
                }
                Key::Down | Key::Up if !is_open => {
                    kopen();
                    e.stop_propagation();
                    e.prevent_default();
                }
                _ if is_open && nav.handles(k) => {
                    let to = nav.key(k, ko.len(), untrack(|| hi.get()), &koff);
                    if to.is_some() {
                        hi.set(to);
                    }
                    e.stop_propagation();
                    e.prevent_default();
                }
                _ => {}
            }
        });
    let (om, oo) = (model.clone(), options.clone());
    trigger.on_mount({
        let a = anchor.clone();
        move |id| a.set(Some(id))
    })
    .child(menu_layer(
        Anchor::Ref(anchor),
        Placement::Below,
        Alignment::Start,
        4.0,
        move || open.get(),
        move || open.set(false),
        move || {
            let rows: Vec<El> = oo
                .iter()
                .enumerate()
                .map(|(i, o)| {
                    let (v, m) = (o.value.clone(), om.clone());
                    let (sv, sm) = (o.value.clone(), om.clone());
                    let odis = o.disabled;
                    let ctx = OptionCtx {
                        selected: Rc::new(move || sm.get() == sv),
                        highlighted: Rc::new(move || hi.get() == Some(i)),
                        disabled: odis,
                    };
                    render_option(o, ctx)
                        .on_enter(move |_| {
                            if !odis {
                                hi.set(Some(i))
                            }
                        })
                        .on_press(move |_| {
                            if !odis {
                                m.set(v.clone());
                                open.set(false);
                            }
                        })
                })
                .collect();
            render_list(rows)
        },
    ))
}

// ---- combobox ----

/// One option of a combobox.
#[derive(Debug, Clone, PartialEq)]
pub struct ComboOption {
    /// Value stored in the model when picked.
    pub value: String,
    /// Text shown and matched against the query.
    pub label: String,
    /// Skipped by navigation and not pickable.
    pub disabled: bool,
}

impl ComboOption {
    /// An enabled option.
    pub fn new(value: &str, label: &str) -> ComboOption {
        ComboOption { value: value.to_owned(), label: label.to_owned(), disabled: false }
    }
}

/// Context handed to the combobox render closure.
pub struct ComboCtx {
    /// `true` while the option list is open.
    pub open: Rc<dyn Fn() -> bool>,
    /// The text typed so far.
    pub query: Rc<dyn Fn() -> String>,
    /// Hover, press and focus signals.
    pub ix: Ix,
    /// Whether the combobox is disabled.
    pub disabled: Flag,
}

/// The default combobox filter: an empty query or a label containing it, ignoring case.
pub fn default_filter(o: &ComboOption, q: &str) -> bool {
    q.is_empty() || o.label.to_lowercase().contains(&q.to_lowercase())
}

/// A text field that filters a list of options (`filter`, default: label contains the query,
/// case-insensitive). Typing opens the list and highlights the first enabled match; Down/Up move
/// the highlight, Enter picks it (or opens the list), Escape closes. Picking sets `model` and the
/// query to the label.
pub fn combobox(
    model: impl Into<Model<String>>,
    options: Vec<ComboOption>,
    filter: fn(&ComboOption, &str) -> bool,
    disabled: impl IntoFlag,
    render_field: impl FnOnce(ComboCtx) -> El,
    render_option: impl Fn(&ComboOption, OptionCtx) -> El + 'static,
    render_list: impl Fn(El) -> El + 'static,
) -> El {
    let model: Model<String> = model.into();
    let disabled = disabled.into_flag();
    let open = create_signal(false);
    let query = create_signal(String::new());
    let hi: Signal<Option<usize>> = create_signal(None);
    let ix = Ix::new();
    let options = Rc::new(options);
    let anchor = Anchor::cell();
    let filtered = {
        let o = options.clone();
        move || -> Vec<ComboOption> { o.iter().filter(|x| filter(x, &query.get_clone())).cloned().collect() }
    };
    let list = create_memo(filtered);
    let ctx = ComboCtx { open: Rc::new(move || open.get()), query: Rc::new(move || query.get_clone()), ix, disabled: disabled.clone() };
    let field = render_field(ctx);
    let (kdis, km, ko) = (disabled.clone(), model.clone(), options.clone());
    let nav = Nav::default();
    let first_enabled = move |l: &[ComboOption]| Nav::first(l.len(), &|i| l[i].disabled);
    let field = ix
        .attach(field)
        .focusable()
        .on_press(move |_| {
            if !untrack(|| open.get()) {
                open.set(true);
            }
        })
        .on_key(move |e| {
            let EventKind::Key(k) = e.kind else { return };
            if kdis() {
                return;
            }
            let is_open = untrack(|| open.get());
            let l = untrack(|| list.get_clone());
            let mut q = untrack(|| query.get_clone());
            match k.key {
                Key::Char(c) if !k.mods.ctrl && !k.mods.alt && !k.mods.meta => q.push(c),
                Key::Backspace => {
                    if q.pop().is_none() {
                        e.stop_propagation();
                        return;
                    }
                }
                Key::Escape if is_open => {
                    open.set(false);
                    e.stop_propagation();
                    return;
                }
                Key::Enter => {
                    if is_open {
                        if let Some(o) = untrack(|| hi.get()).and_then(|i| l.get(i)) {
                            batch(|| {
                                km.set(o.value.clone());
                                query.set(o.label.clone());
                                open.set(false);
                            });
                        }
                    } else {
                        batch(|| {
                            open.set(true);
                            hi.set(first_enabled(&l));
                        });
                    }
                    e.stop_propagation();
                    return;
                }
                Key::Down if !is_open => {
                    batch(|| {
                        open.set(true);
                        hi.set(first_enabled(&l));
                    });
                    e.stop_propagation();
                    return;
                }
                _ if is_open && nav.handles(k) && !matches!(k.key, Key::Char(_)) => {
                    let to = nav.key(k, l.len(), untrack(|| hi.get()), &|i| l[i].disabled);
                    if to.is_some() {
                        hi.set(to);
                    }
                    e.stop_propagation();
                    e.prevent_default();
                    return;
                }
                _ => return,
            }
            let next = ko.iter().filter(|x| filter(x, &q)).cloned().collect::<Vec<_>>();
            batch(|| {
                hi.set(first_enabled(&next));
                query.set(q);
                open.set(true);
            });
            e.stop_propagation();
            e.prevent_default();
        });
    let (om, anchor_set) = (model.clone(), anchor.clone());
    let render_option = Rc::new(render_option);
    field
        .on_mount(move |id| anchor_set.set(Some(id)))
        .child(menu_layer(
            Anchor::Ref(anchor),
            Placement::Below,
            Alignment::Start,
            4.0,
            move || open.get(),
            move || open.set(false),
            {
                let (om, render_option) = (om.clone(), render_option.clone());
                move || {
                    let (om, render_option) = (om.clone(), render_option.clone());
                    // Rows are keyed by value and follow the filtered list as the query changes.
                    let rows = each(move || list.get_clone(), |o| o.value.clone(), move |o| {
                        let (v, label, m) = (o.value.clone(), o.label.clone(), om.clone());
                        let (sv, sm, hv) = (o.value.clone(), om.clone(), o.value.clone());
                        let odis = o.disabled;
                        let ctx = OptionCtx {
                            selected: Rc::new(move || sm.get() == sv),
                            highlighted: Rc::new(move || list.with(|l| hi.get().and_then(|i| l.get(i)).is_some_and(|x| x.value == hv))),
                            disabled: odis,
                        };
                        let ev = o.value.clone();
                        render_option(&o, ctx)
                            .on_enter(move |_| {
                                if !odis {
                                    let at = list.with_untracked(|l| l.iter().position(|x| x.value == ev));
                                    hi.set(at);
                                }
                            })
                            .on_press(move |_| {
                                if !odis {
                                    batch(|| {
                                        m.set(v.clone());
                                        query.set(label.clone());
                                        open.set(false);
                                    });
                                }
                            })
                    })
                    .column();
                    render_list(rows)
                }
            },
        ))
}

#[allow(dead_code)]
fn unused(_: &dyn Fn(&crate::events::EventKind) -> bool) {
    let _ = is_activate;
}
