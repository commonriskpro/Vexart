//! Two small widgets built only with the public authoring API (builders, signals, handlers):
//! if these work, application code can build its own.

use crate::events::{EventKind, Key};
use crate::tree::NodeId;
use std::cell::Cell;
use std::rc::Rc;
use crate::reactive::{batch, create_signal, IntoReactive, Signal};
use crate::style::*;
use crate::ui::{boxed, text, El};
use vexart_core::Color;

const FG: Color = Color::from_rgba_u32(0xe5e5e5ff);
const MUTED: Color = Color::from_rgba_u32(0x737373ff);

/// A focusable, hoverable, pressable label. `on_press` runs on a click and on Enter/Space
/// while the button has focus.
pub fn button(label: impl IntoReactive<String>, on_press: impl Fn() + 'static) -> El {
    boxed()
        .row()
        .align(Align::Center)
        .justify(Justify::Center)
        .padding_xy(14.0, 7.0)
        .radius(6.0)
        .bg(rgba(0x262626ff))
        .border(Border { width: 1.0, color: rgba(0x404040ff) })
        .hover_bg(rgba(0x333333ff))
        .active_bg(rgba(0x1a1a1aff))
        .focus_ring(rgba(0x60a5faff), 2.0, 1.0)
        .focusable()
        .on_press(move |_| on_press())
        .child(text(label).color(FG))
}

/// Pixels kept between the caret and the field's edge when it scrolls to follow typing.
const CARET_MARGIN: f32 = 12.0;

fn byte_at(s: &str, chars: usize) -> usize {
    s.char_indices().nth(chars).map_or(s.len(), |(i, _)| i)
}

/// A single-line text field editing `value`. Cursor (kept in characters), insert, backspace,
/// delete, left/right/home/end (also Ctrl+A/E), Ctrl+U/K, and paste (newlines dropped). The
/// caret is a 1-pixel box between two text nodes in a row, so layout positions it; there is no
/// text measurement in the widget. The row scrolls horizontally and follows the caret, so a value
/// longer than the field stays editable at its end. The focus ring wraps the whole padded field.
/// Enter, Tab and unhandled keys bubble to the parents.
pub fn text_input(value: Signal<String>, placeholder: &str) -> El {
    let cursor = create_signal(0usize);
    let focused = create_signal(false);
    let caret: Rc<Cell<Option<NodeId>>> = Rc::new(Cell::new(None));
    let (caret_key, caret_paste, caret_mount) = (caret.clone(), caret.clone(), caret);
    let placeholder = placeholder.to_owned();
    let before = move || {
        let v = value.get_clone();
        v[..byte_at(&v, cursor.get())].to_owned()
    };
    let after = move || {
        let v = value.get_clone();
        v[byte_at(&v, cursor.get())..].to_owned()
    };
    let edit = move |key: Key, ctrl: bool| -> bool {
        let v = value.get_clone_untracked();
        let len = v.chars().count();
        let at = cursor.get_untracked().min(len);
        let (new_value, new_cursor): (Option<String>, usize) = match key {
            Key::Char(c) if !ctrl => {
                let mut s = v.clone();
                s.insert(byte_at(&v, at), c);
                (Some(s), at + 1)
            }
            Key::Backspace if at > 0 => {
                let mut s = v.clone();
                s.remove(byte_at(&v, at - 1));
                (Some(s), at - 1)
            }
            Key::Delete if at < len => {
                let mut s = v.clone();
                s.remove(byte_at(&v, at));
                (Some(s), at)
            }
            Key::Char('u') if ctrl => (Some(v[byte_at(&v, at)..].to_owned()), 0),
            Key::Char('k') if ctrl => (Some(v[..byte_at(&v, at)].to_owned()), at),
            Key::Left if at > 0 => (None, at - 1),
            Key::Right if at < len => (None, at + 1),
            Key::Home => (None, 0),
            Key::End => (None, len),
            Key::Char('a') if ctrl => (None, 0),
            Key::Char('e') if ctrl => (None, len),
            // Editing keys with nothing to do are still ours; navigation at an edge too.
            Key::Backspace | Key::Delete | Key::Left | Key::Right => (None, at),
            _ => return false,
        };
        batch(|| {
            if let Some(s) = new_value {
                value.set(s);
            }
            cursor.set(new_cursor);
        });
        true
    };
    boxed()
        .row()
        .align(Align::Center)
        .padding_xy(10.0, 6.0)
        .radius(6.0)
        .bg(rgba(0x171717ff))
        .border(Border { width: 1.0, color: rgba(0x404040ff) })
        .hover_border(rgba(0x525252ff))
        .focus_ring(rgba(0x60a5faff), 2.0, 1.0)
        .scroll_x()
        .scrollbar(Color::TRANSPARENT)
        .focusable()
        .on_focus(move |_| focused.set(true))
        .on_blur(move |_| focused.set(false))
        .on_key(move |e| {
            if let EventKind::Key(k) = e.kind {
                if !k.mods.alt && !k.mods.meta && edit(k.key, k.mods.ctrl) {
                    e.prevent_default();
                    e.stop_propagation();
                    if let Some(id) = caret_key.get() {
                        e.reveal(id, CARET_MARGIN);
                    }
                }
            }
        })
        .on_paste(move |e| {
            if let EventKind::Paste(t) = e.kind {
                let clean: String = t.chars().filter(|c| !c.is_control()).collect();
                let v = value.get_clone_untracked();
                let at = cursor.get_untracked().min(v.chars().count());
                let mut s = v.clone();
                s.insert_str(byte_at(&v, at), &clean);
                batch(|| {
                    value.set(s);
                    cursor.set(at + clean.chars().count());
                });
                e.stop_propagation();
                if let Some(id) = caret_paste.get() {
                    e.reveal(id, CARET_MARGIN);
                }
            }
        })
        .children((
            text(before).color(FG).nowrap(true),
            boxed()
                .width(px(1.5))
                .height(px(17.0))
                .bg(move || if focused.get() { FG } else { Color::TRANSPARENT })
                .on_mount(move |id| caret_mount.set(Some(id))),
            text(after).color(FG).nowrap(true),
            text(placeholder).color(MUTED).nowrap(true).hidden(move || !value.get_clone().is_empty()),
        ))
}


/// How long the pointer must rest on an element before its tooltip appears (hover intent).
pub const TOOLTIP_DELAY: std::time::Duration = std::time::Duration::from_millis(400);

/// `el` with a tooltip: after the pointer has rested on it for `TOOLTIP_DELAY` a small label is
/// mounted in the overlay layer below it (flipping above near the frame's bottom edge); it goes
/// away when the pointer leaves. Built only from portals, `show`, timers and enter/leave
/// handlers, so applications can make their own variants.
pub fn tooltip(el: El, label: impl Into<String>) -> El {
    use crate::dynamic::show;
    use crate::portal::{Alignment, Anchor, Placement};
    use crate::timers::{clear_timer, set_timeout, TimerId};
    let label: String = label.into();
    let visible = create_signal(false);
    let pending: Rc<Cell<Option<TimerId>>> = Rc::new(Cell::new(None));
    let cell = Anchor::cell();
    let (enter_pending, leave_pending, mount_cell, tip_cell) = (pending.clone(), pending, cell.clone(), cell);
    el.on_enter(move |_| {
        if let Some(t) = enter_pending.take() {
            clear_timer(t);
        }
        let done = enter_pending.clone();
        enter_pending.set(Some(set_timeout(TOOLTIP_DELAY, move || {
            done.set(None);
            visible.set(true);
        })));
    })
    .on_leave(move |_| {
        if let Some(t) = leave_pending.take() {
            clear_timer(t);
        }
        visible.set(false);
    })
    .on_mount(move |id| mount_cell.set(Some(id)))
    .child(show(
        move || visible.get(),
        move || {
            boxed()
                .padding_xy(8.0, 4.0)
                .radius(4.0)
                .bg(rgba(0x171717f2))
                .border(Border { width: 1.0, color: rgba(0x404040ff) })
                .passthrough(true)
                .child(text(label.clone()).size(12.0).color(FG))
                .portal(Anchor::Ref(tip_cell.clone()), Placement::Below, Alignment::Center, 6.0)
        },
    ))
}
