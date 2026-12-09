//! Font registry (`registerFont`, `unregisterFont`, `clearFontRegistry`, `getFont`) and
//! `clearTextCache`, like `@vexart/engine`.
//!
//! In the TypeScript engine the registry is a frontend table too: it maps a numeric font id to a
//! descriptor (family, size, weight, style) that text nodes with that `fontId` use, and fonts
//! themselves are system fonts resolved by family name in the native engine; no font bytes are
//! registered natively. Here `El::font_id(id)` copies the descriptor into the text style when the
//! element is built (use a closure, `font_id(move || id.get())`, to follow a signal), and
//! [`clear_text_cache`] drops every node's cached text measurement so the next frame lays text
//! out again.

use crate::ui::El;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

/// What a font id stands for.
#[derive(Debug, Clone, PartialEq)]
pub struct FontDescriptor {
    /// A CSS-like family list, comma separated (`"JetBrains Mono, monospace"`).
    pub family: String,
    /// Font size in pixels.
    pub size: f32,
    /// CSS weight (100..=900); `None` is the family default.
    pub weight: Option<u16>,
    /// Whether the italic face is used.
    pub italic: bool,
}

impl FontDescriptor {
    /// A descriptor with the default weight and upright style.
    pub fn new(family: &str, size: f32) -> Self {
        Self { family: family.to_owned(), size, weight: None, italic: false }
    }
}

fn default_font() -> FontDescriptor {
    FontDescriptor::new("sans-serif", 14.0)
}

/// The font registry of one app, and whether its text cache must be dropped.
pub(crate) struct State {
    registry: RefCell<HashMap<u32, FontDescriptor>>,
    clear: Cell<bool>,
}

impl Default for State {
    fn default() -> State {
        State { registry: RefCell::new(HashMap::from([(0, default_font())])), clear: Cell::new(false) }
    }
}

static REGISTRY: crate::ctx::Field<RefCell<HashMap<u32, FontDescriptor>>> = crate::ctx::Field(|c| &c.fonts.registry);
static CLEAR: crate::ctx::Field<Cell<bool>> = crate::ctx::Field(|c| &c.fonts.clear);

/// Register (or replace) the descriptor of font `id`. Clears the text cache.
pub fn register_font(id: u32, desc: FontDescriptor) {
    REGISTRY.with(|r| r.borrow_mut().insert(id, desc));
    clear_text_cache();
}

/// Remove font `id`; `false` for id 0 (the default font) and for an unknown id.
pub fn unregister_font(id: u32) -> bool {
    if id == 0 {
        return false;
    }
    let removed = REGISTRY.with(|r| r.borrow_mut().remove(&id).is_some());
    if removed {
        clear_text_cache();
    }
    removed
}

/// Forget every registered font and restore the default (id 0: `sans-serif`, 14 px).
pub fn clear_font_registry() {
    REGISTRY.with(|r| {
        let mut r = r.borrow_mut();
        r.clear();
        r.insert(0, default_font());
    });
    clear_text_cache();
}

/// The descriptor of font `id`; the default font when it is not registered.
pub fn get_font(id: u32) -> FontDescriptor {
    REGISTRY.with(|r| {
        let r = r.borrow();
        r.get(&id).or_else(|| r.get(&0)).cloned()
    })
    .unwrap_or_else(default_font)
}

/// Drop every cached text measurement: the next frame measures all text again.
pub fn clear_text_cache() {
    CLEAR.with(|c| c.set(true));
}

/// Whether [`clear_text_cache`] was called since the last check (the app resets it).
pub(crate) fn take_clear() -> bool {
    CLEAR.with(|c| c.replace(false))
}

impl El {
    /// Style the text with the registered font `id` (family, size, and weight / italic when the
    /// descriptor sets them). Later `size`, `weight` and `italic` calls override it.
    pub fn font_id(self, id: u32) -> El {
        let d = get_font(id);
        let mut el = self.family(&d.family).size(d.size);
        if let Some(w) = d.weight {
            el = el.weight(w);
        }
        if d.italic {
            el = el.italic(true);
        }
        el
    }
}
