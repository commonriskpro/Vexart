//! Styled overlays: dialog, dropdown menu, popover, tooltip and toasts.

use super::builders;
use crate::headless::overlays::{self as h, DialogOpts, MenuEntry, ToastData, ToastVariant, Toaster, ToasterOpts};
use crate::headless::Model;
use crate::portal::{Alignment, Placement};
use crate::reactive::IntoReactive;
use crate::style::*;
use crate::theme::{self, font, radius, space, tok, weight};
use crate::ui::{boxed, text, El, IntoChildren};
use std::rc::Rc;
use std::time::Duration;
use vexart_core::Color;

const TRANSPARENT: Color = rgba(0x00000000);

fn glass_panel(el: El, r: f32, pad: f32) -> El {
    el.column().gradient(Some(theme::GRADIENT_GLASS)).bg(tok(|t| t.popover)).radius(r).border(Border { width: 1.0, color: theme::BORDER_GLASS_RIM }).padding(pad)
}

// ---- dialog ----

/// Modal dialog; build it with `dialog`.
pub struct Dialog {
    open: Model<bool>,
    width: f32,
    max_width: f32,
    content: Rc<dyn Fn() -> El>,
}

/// A modal dialog over a blurred dark backdrop; `content` builds its children (use
/// `dialog_title`, `dialog_description`, `dialog_footer`) each time it opens.
pub fn dialog(open: impl Into<Model<bool>>, content: impl Fn() -> El + 'static) -> Dialog {
    Dialog { open: open.into(), width: 320.0, max_width: 480.0, content: Rc::new(content) }
}

impl Dialog {
    /// Panel width in pixels (default 320).
    pub fn width(mut self, w: f32) -> Self {
        self.width = w;
        self
    }
    /// Maximum width in pixels.
    pub fn max_width(mut self, w: f32) -> Self {
        self.max_width = w;
        self
    }

    /// Builds the element tree.
    pub fn build(self) -> El {
        let Dialog { open, width, max_width, content } = self;
        h::dialog(
            open,
            DialogOpts { backdrop: Rc::new(|| rgba(0x000000b8)), blur: 12.0, close_on_backdrop: true, close_on_escape: true },
            move || {
                let c = content.clone();
                glass_panel(boxed(), radius::XL, space::S6)
                    .width(px(width))
                    .max_width(max_width)
                    .gap(space::S4)
                    .shadows(&theme::SHADOW_XL)
                    .glow(Some(theme::GLOW_AMBIENT))
                    .child(c())
            },
        )
    }
}

/// The title text of a dialog.
pub fn dialog_title(t: impl IntoReactive<String>) -> El {
    text(t).size(font::LG).weight(weight::SEMIBOLD).color(tok(|t| t.card_foreground))
}

/// The muted description under a dialog title.
pub fn dialog_description(t: impl IntoReactive<String>) -> El {
    text(t).size(font::SM).color(tok(|t| t.muted_foreground))
}

/// The right-aligned action row at the bottom of a dialog.
pub fn dialog_footer(children: impl IntoChildren) -> El {
    boxed().row().justify(Justify::End).gap(space::S2).padding_xy(0.0, 0.0).margins([space::S2, 0.0, 0.0, 0.0]).children(children)
}

// ---- dropdown menu ----

/// Dropdown menu; build it with `dropdown_menu`.
pub struct DropdownMenu {
    trigger: El,
    entries: Vec<MenuEntry>,
    min_width: f32,
}

/// A menu opened from `trigger` (typically a button): Enter/Space/Down open it, Up/Down move the
/// highlight, Enter activates, Escape closes.
pub fn dropdown_menu(trigger: impl Into<El>, entries: Vec<MenuEntry>) -> DropdownMenu {
    DropdownMenu { trigger: trigger.into(), entries, min_width: 128.0 }
}

impl DropdownMenu {
    /// Minimum width of the menu in pixels (default 128).
    pub fn min_width(mut self, w: f32) -> Self {
        self.min_width = w;
        self
    }

    /// Builds the element tree.
    pub fn build(self) -> El {
        let DropdownMenu { trigger, entries, min_width } = self;
        let ts = theme::theme();
        h::dropdown_menu(
            entries,
            false,
            move |_| trigger,
            move |entry, ctx| {
                let MenuEntry::Item { label, shortcut, disabled, destructive, .. } = entry else { return boxed() };
                let (label, shortcut, d, destr) = (label.clone(), shortcut.clone(), *disabled, *destructive);
                let hi = ctx.highlighted.clone();
                let fg = move |t: &theme::Theme| if d { t.muted_foreground } else if destr { t.destructive } else { t.foreground };
                let mut row = boxed()
                    .row()
                    .align(Align::Center)
                    .gap(space::S2)
                    .padding_xy(space::S2, space::S1_5)
                    .radius(radius::SM)
                    .bg(move || if hi() { if destr { rgba(0xdc262618) } else { ts.get().accent } } else { TRANSPARENT })
                    .child(boxed().grow(1.0).child(text(label).size(font::SM).color(move || fg(&ts.get()))));
                if let Some(s) = shortcut {
                    row = row.child(text(s).size(font::XS).color(tok(|t| t.muted_foreground)));
                }
                row
            },
            move |other| match other {
                MenuEntry::Separator => boxed().padding_xy(0.0, space::S0_5).child(boxed().height(px(1.0)).width(pct(100.0)).bg(tok(|t| t.border))),
                MenuEntry::Label(l) => boxed()
                    .padding_xy(space::S2, space::S1_5)
                    .child(text(l.clone()).size(font::XS).weight(500).color(tok(|t| t.muted_foreground))),
                MenuEntry::Item { .. } => boxed(),
            },
            move |rows| glass_panel(boxed(), radius::LG, space::S0_5).min_width(min_width).max_height(320.0).shadows(&theme::SHADOW_LG).children(rows),
        )
    }
}

// ---- popover ----

/// Floating panel anchored to a trigger; build it with `popover`.
pub struct Popover {
    open: Model<bool>,
    trigger: El,
    content: Rc<dyn Fn() -> El>,
    placement: Placement,
    width: Option<f32>,
    opts: h::LayerOpts,
}

/// A trigger (pressing it toggles the popover) with a floating panel.
pub fn popover(open: impl Into<Model<bool>>, trigger: impl Into<El>, content: impl Fn() -> El + 'static) -> Popover {
    Popover { open: open.into(), trigger: trigger.into(), content: Rc::new(content), placement: Placement::Below, width: None, opts: h::LayerOpts::default() }
}

impl Popover {
    /// Where the panel appears relative to the trigger.
    pub fn placement(mut self, p: Placement) -> Self {
        self.placement = p;
        self
    }
    /// Fixed panel width in pixels (content width by default).
    pub fn width(mut self, w: f32) -> Self {
        self.width = Some(w);
        self
    }
    /// Confine keyboard focus to the panel while it is open (a form in a popover): focus moves
    /// into it, Tab cycles inside it and focus returns to the trigger on close.
    pub fn trap_focus(mut self) -> Self {
        self.opts.trap_focus = true;
        self
    }
    /// Whether a press outside the panel closes it (default `true`).
    pub fn close_on_outside(mut self, on: bool) -> Self {
        self.opts.close_on_outside = on;
        self
    }
    /// Whether Escape closes the panel while it is the top overlay (default `true`).
    pub fn close_on_escape(mut self, on: bool) -> Self {
        self.opts.close_on_escape = on;
        self
    }

    /// Builds the element tree.
    pub fn build(self) -> El {
        let Popover { open, trigger, content, placement, width, opts } = self;
        h::popover_with(
            open,
            placement,
            Alignment::Start,
            4.0,
            opts,
            move |ctx| {
                let toggle = ctx.toggle.clone();
                trigger.on_press(move |_| toggle())
            },
            move || {
                let el = glass_panel(boxed(), radius::LG, space::S3).shadows(&theme::SHADOW_LG).child(content());
                match width {
                    Some(w) => el.width(px(w)),
                    None => el,
                }
            },
        )
    }
}

// ---- tooltip ----

/// Hover label for a trigger; build it with `tooltip`.
pub struct Tooltip {
    trigger: El,
    label: String,
    placement: Placement,
    delay: Duration,
}

/// `trigger` with a small label shown after the pointer rests on it (500 ms, above by default).
pub fn tooltip(trigger: impl Into<El>, label: &str) -> Tooltip {
    Tooltip { trigger: trigger.into(), label: label.to_owned(), placement: Placement::Above, delay: Duration::from_millis(500) }
}

impl Tooltip {
    /// Where the panel appears relative to the trigger.
    pub fn placement(mut self, p: Placement) -> Self {
        self.placement = p;
        self
    }
    /// Hover time before the label shows (default 500 ms).
    pub fn delay(mut self, d: Duration) -> Self {
        self.delay = d;
        self
    }

    /// Builds the element tree.
    pub fn build(self) -> El {
        let Tooltip { trigger, label, placement, delay } = self;
        h::tooltip(trigger, delay, placement, 4.0, move || {
            glass_panel(boxed(), radius::MD, 0.0)
                .padding_xy(space::S2, space::S1_5)
                .shadows(&theme::SHADOW_MD)
                .child(text(label.clone()).size(font::XS).color(tok(|t| t.popover_foreground)))
        })
    }
}

// ---- toast ----

/// A toast stack with the Void look; mount `toaster.view()` once and call `toast`/`push`.
pub fn toaster() -> VoidToaster {
    VoidToaster { inner: Toaster::new(ToasterOpts { gap: space::S2, padding: space::S4, ..ToasterOpts::default() }) }
}

/// Toast stack with the Void look; create it with `toaster`.
#[derive(Clone)]
pub struct VoidToaster {
    /// The underlying headless toaster.
    pub inner: Toaster,
}

impl VoidToaster {
    /// Shows a plain toast and returns its id.
    pub fn toast(&self, message: &str) -> u32 {
        self.inner.toast(message)
    }

    /// Shows a toast with a variant and optional description and returns its id.
    pub fn push(&self, message: &str, variant: ToastVariant, description: Option<&str>) -> u32 {
        self.inner.push(message, variant, description, None)
    }

    /// Removes the toast with this id.
    pub fn dismiss(&self, id: u32) {
        self.inner.dismiss(id)
    }

    /// The toast stack element to mount once.
    pub fn view(&self) -> El {
        let ts = theme::theme();
        self.inner.view(move |t: &ToastData, _dismiss| {
            let variant = t.variant;
            let accent = move |th: &theme::Theme| match variant {
                ToastVariant::Default => th.foreground,
                ToastVariant::Success => rgba(0x22c55eff),
                ToastVariant::Error => th.destructive,
                ToastVariant::Warning => rgba(0xf59e0bff),
                ToastVariant::Info => rgba(0x3b82f6ff),
            };
            let mut el = boxed()
                .column()
                .gradient(Some(theme::GRADIENT_GLASS))
                .bg(tok(|t| t.card))
                .radius(radius::LG)
                .border(Border { width: 1.0, color: theme::BORDER_GLASS_RIM })
                .padding_xy(space::S4, space::S3)
                .gap(space::S1)
                .min_width(240.0)
                .max_width(360.0)
                .shadows(&theme::SHADOW_MD)
                .child(text(t.message.clone()).size(font::SM).weight(weight::MEDIUM).color(move || accent(&ts.get())));
            if let Some(d) = &t.description {
                el = el.child(text(d.clone()).size(font::XS).color(tok(|t| t.muted_foreground)));
            }
            el
        })
    }
}

builders!(Dialog, DropdownMenu, Popover, Tooltip);
