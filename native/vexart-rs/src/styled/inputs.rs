//! Styled inputs: button, checkbox, switch, radio group, slider, input, textarea, select and
//! combobox, with the exact sizes, radii and colours of the TypeScript `Void*` components.

use super::builders;
use crate::headless::inputs::{self as h, paint, ComboOption, EditorOpts, EditorTheme, Paint, RadioOption, SelectOption, SliderOpts};
use crate::headless::{no, Flag, IntoFlag, Model};
use crate::reactive::{IntoReactive, Reactive};
use crate::style::*;
use crate::theme::{self, font, radius, space, tok, weight};
use crate::ui::{boxed, text, El};
use std::rc::Rc;
use vexart_core::Color;

const TRANSPARENT: Color = rgba(0x00000000);

fn t_paint(f: fn(&theme::Theme) -> Color) -> Paint {
    Rc::new(tok(f))
}

// ---- button ----

/// Button colour style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Variant {
    /// Default look.
    #[default]
    Default,
    /// Secondary (muted) look.
    Secondary,
    /// Transparent with a border.
    Outline,
    /// Transparent, highlighted on hover.
    Ghost,
    /// Danger look.
    Destructive,
    /// Looks like a link, no fill.
    Link,
}

/// Button size preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Size {
    /// Extra small (24 px high).
    Xs,
    /// Small.
    Sm,
    /// Default look.
    #[default]
    Default,
    /// Large.
    Lg,
    /// Square 36 px for an icon.
    Icon,
    /// Square 32 px for an icon.
    IconSm,
    /// Square 40 px for an icon.
    IconLg,
}

struct SizeSpec {
    height: f32,
    width: Option<f32>,
    px: f32,
    py: f32,
    font: f32,
    gap: f32,
}

fn size_spec(s: Size) -> SizeSpec {
    let sp = |height, width, px, py, font, gap| SizeSpec { height, width, px, py, font, gap };
    match s {
        Size::Xs => sp(24.0, None, space::S2, 0.0, font::XS, space::S1),
        Size::Sm => sp(32.0, None, space::S3, 0.0, font::SM, space::S1_5),
        Size::Default => sp(36.0, None, space::S4, space::S2, font::SM, space::S2),
        Size::Lg => sp(40.0, None, space::S6, 0.0, font::BASE, space::S2),
        Size::Icon => sp(36.0, Some(36.0), 0.0, 0.0, font::SM, 0.0),
        Size::IconSm => sp(32.0, Some(32.0), 0.0, 0.0, font::SM, 0.0),
        Size::IconLg => sp(40.0, Some(40.0), 0.0, 0.0, font::BASE, 0.0),
    }
}

/// Button; build it with `button`.
pub struct Button {
    label: Reactive<String>,
    variant: Variant,
    size: Size,
    disabled: Flag,
    on_press: Rc<dyn Fn()>,
    content: Option<El>,
}

/// A button with a text label.
pub fn button(label: impl IntoReactive<String>) -> Button {
    Button { label: label.into_reactive(), variant: Variant::Default, size: Size::Default, disabled: no(), on_press: Rc::new(|| {}), content: None }
}

impl Button {
    /// Sets the visual variant.
    pub fn variant(mut self, v: Variant) -> Self {
        self.variant = v;
        self
    }
    /// Sets the size preset.
    pub fn size(mut self, s: Size) -> Self {
        self.size = s;
        self
    }
    /// Ignores presses and dims the button while the flag is true.
    pub fn disabled(mut self, d: impl IntoFlag) -> Self {
        self.disabled = d.into_flag();
        self
    }
    /// Called when the button is pressed.
    pub fn on_press(mut self, f: impl Fn() + 'static) -> Self {
        self.on_press = Rc::new(f);
        self
    }
    /// Arbitrary content (an icon and a label) instead of the text label.
    pub fn content(mut self, el: El) -> Self {
        self.content = Some(el);
        self
    }

    /// Builds the element tree.
    pub fn build(self) -> El {
        let Button { label, variant: v, size, disabled, on_press, content } = self;
        let ss = size_spec(size);
        let link = v == Variant::Link;
        let on = on_press.clone();
        h::button(disabled.clone(), move || on(), move |ctx| {
            let (hover, press, focus) = (ctx.ix.hover, ctx.ix.press, ctx.ix.focus);
            let ts = theme::theme();
            let colors = move |t: &theme::Theme| -> (Color, Color, Option<Color>, f32, Color, Color, Color) {
                // (bg, fg, border, border width, hover bg, active bg, focus border)
                match v {
                    Variant::Default => (t.primary, t.primary_foreground, None, 0.0, t.foreground, t.muted_foreground, t.ring),
                    Variant::Secondary => (t.secondary, t.secondary_foreground, None, 0.0, t.accent, t.muted, t.ring),
                    Variant::Outline => (t.transparent, t.foreground, Some(t.input), 1.0, t.accent, t.muted, t.ring),
                    Variant::Ghost => (t.transparent, t.foreground, None, 0.0, t.accent, t.muted, t.ring),
                    Variant::Destructive => (t.destructive, t.destructive_foreground, None, 0.0, rgba(0xc72222ff), rgba(0xb01e1eff), t.destructive),
                    Variant::Link => (t.transparent, t.primary, None, 0.0, t.transparent, t.transparent, t.ring),
                }
            };
            let gradient = match v {
                Variant::Default => Some(theme::GRADIENT_PRIMARY_BUTTON),
                Variant::Secondary => Some(theme::GRADIENT_SECONDARY_BUTTON),
                Variant::Destructive => Some(theme::GRADIENT_DESTRUCTIVE_BUTTON),
                _ => None,
            };
            let has_shadow = matches!(v, Variant::Default | Variant::Secondary | Variant::Outline | Variant::Destructive);
            let dis = disabled.clone();
            let body = content.unwrap_or_else(|| {
                text(label)
                    .size(ss.font)
                    .weight(if link { weight::NORMAL } else { weight::MEDIUM })
                    .color(move || colors(&ts.get()).1)
            });
            let mut el = boxed()
                .row()
                .align(Align::Center)
                .justify(if ss.width.is_some() { Justify::Center } else { Justify::Start })
                .gap(ss.gap)
                .height(px(ss.height))
                .padding_xy(ss.px, ss.py)
                .radius(radius::MD)
                .border_reserve(2.0)
                .bg(move || {
                    let c = colors(&ts.get());
                    if press.get() {
                        c.5
                    } else if hover.get() {
                        c.4
                    } else {
                        c.0
                    }
                })
                .border(move || {
                    let c = colors(&ts.get());
                    if focus.get() {
                        Border { width: 2.0, color: c.6 }
                    } else {
                        Border { width: c.3, color: c.2.unwrap_or(TRANSPARENT) }
                    }
                })
                .shadow(move || (has_shadow && !press.get()).then_some(theme::SHADOW_XS[0]))
                .glow(move || (focus.get() && !link).then_some(theme::GLOW_RING))
                .opacity(move || {
                    if dis() {
                        0.5
                    } else if press.get() {
                        if link { 0.75 } else { 0.9 }
                    } else {
                        1.0
                    }
                })
                .child(body);
            if let Some(w) = ss.width {
                el = el.width(px(w));
            }
            if let Some(g) = gradient {
                el = el.gradient(move || (!press.get() && !hover.get()).then_some(g));
            }
            el
        })
    }
}

// ---- checkbox / switch ----

/// Checkbox; build it with `checkbox`.
pub struct Checkbox {
    model: Model<bool>,
    label: Option<String>,
    disabled: Flag,
}

/// A checkbox bound to `checked`.
pub fn checkbox(checked: impl Into<Model<bool>>) -> Checkbox {
    Checkbox { model: checked.into(), label: None, disabled: no() }
}

impl Checkbox {
    /// Text shown next to the control.
    pub fn label(mut self, l: &str) -> Self {
        self.label = Some(l.to_owned());
        self
    }
    /// Ignores interaction while the flag is true.
    pub fn disabled(mut self, d: impl IntoFlag) -> Self {
        self.disabled = d.into_flag();
        self
    }
    /// Called with the new value whenever it changes.
    pub fn on_change(mut self, f: impl Fn(&bool) + 'static) -> Self {
        self.model = self.model.on_change(f);
        self
    }

    /// Builds the element tree.
    pub fn build(self) -> El {
        let Checkbox { model, label, disabled } = self;
        h::checkbox(model, disabled, move |ctx| {
            let (checked, focus, dis) = (ctx.checked.clone(), ctx.ix.focus, ctx.disabled.clone());
            let (c1, c2, c3) = (checked.clone(), checked.clone(), checked.clone());
            let dis2 = dis.clone();
            let ts = theme::theme();
            let mark = boxed()
                .width(px(16.0))
                .height(px(16.0))
                .radius(radius::SM)
                .align(Align::Center)
                .justify(Justify::Center)
                .bg(move || if c1() { ts.get().primary } else { ts.get().secondary })
                .border(move || {
                    let t = ts.get();
                    let color = if focus.get() { t.ring } else if c2() { t.primary } else { t.input };
                    Border { width: if c3() { 0.0 } else { 1.0 }, color }
                })
                .glow(move || focus.get().then_some(theme::GLOW_RING))
                .child(text("x").size(font::XS).color(tok(|t| t.primary_foreground)).hidden({
                    let c = checked.clone();
                    move || !c()
                }));
            let mut row = boxed().row().align(Align::Center).gap(space::S2).opacity(move || if dis() { 0.5 } else { 1.0 }).child(mark);
            if let Some(l) = label {
                row = row.child(text(l).size(font::SM).color(move || if dis2() { ts.get().muted_foreground } else { ts.get().foreground }));
            }
            row
        })
    }
}

/// On/off switch; build it with `switch`.
pub struct Switch {
    model: Model<bool>,
    label: Option<String>,
    disabled: Flag,
}

/// An on/off switch bound to `checked`.
pub fn switch(checked: impl Into<Model<bool>>) -> Switch {
    Switch { model: checked.into(), label: None, disabled: no() }
}

impl Switch {
    /// Text shown next to the control.
    pub fn label(mut self, l: &str) -> Self {
        self.label = Some(l.to_owned());
        self
    }
    /// Ignores interaction while the flag is true.
    pub fn disabled(mut self, d: impl IntoFlag) -> Self {
        self.disabled = d.into_flag();
        self
    }
    /// Called with the new value whenever it changes.
    pub fn on_change(mut self, f: impl Fn(&bool) + 'static) -> Self {
        self.model = self.model.on_change(f);
        self
    }

    /// Builds the element tree.
    pub fn build(self) -> El {
        const TRACK_W: f32 = 36.0;
        const TRACK_H: f32 = 20.0;
        const THUMB: f32 = 14.0;
        const OFFSET: f32 = 3.0;
        const TRAVEL: f32 = TRACK_W - THUMB - OFFSET * 2.0;
        let Switch { model, label, disabled } = self;
        h::switch(model, disabled, move |ctx| {
            let (checked, focus, dis) = (ctx.checked.clone(), ctx.ix.focus, ctx.disabled.clone());
            let (c1, c2) = (checked.clone(), checked);
            let (d1, d2) = (dis.clone(), dis);
            let ts = theme::theme();
            let track = boxed()
                .width(px(TRACK_W))
                .height(px(TRACK_H))
                .radius(TRACK_H / 2.0)
                .bg(move || {
                    let t = ts.get();
                    if d1() { t.muted } else if c1() { t.primary } else { t.accent }
                })
                .border(move || Border { width: if focus.get() { 2.0 } else { 1.0 }, color: if focus.get() { ts.get().ring } else { ts.get().input } })
                .child(
                    boxed()
                        .width(px(THUMB))
                        .height(px(THUMB))
                        .radius(THUMB / 2.0)
                        .bg(tok(|t| t.foreground))
                        .margins(move || [OFFSET, 0.0, 0.0, if c2() { OFFSET + TRAVEL } else { OFFSET }]),
                );
            let mut row = boxed().row().align(Align::Center).gap(space::S2).child(track);
            if let Some(l) = label {
                row = row.child(text(l).size(font::SM).color(move || if d2() { ts.get().muted_foreground } else { ts.get().foreground }));
            }
            row
        })
    }
}

// ---- radio group ----

/// Group of radio options bound to a string value; build it with `radio_group`.
pub struct RadioGroup {
    model: Model<String>,
    options: Vec<RadioOption>,
    disabled: Flag,
    row: bool,
}

/// A group of radio buttons bound to `value`, one per option.
pub fn radio_group(value: impl Into<Model<String>>, options: Vec<RadioOption>) -> RadioGroup {
    RadioGroup { model: value.into(), options, disabled: no(), row: false }
}

impl RadioGroup {
    /// Ignores interaction while the flag is true.
    pub fn disabled(mut self, d: impl IntoFlag) -> Self {
        self.disabled = d.into_flag();
        self
    }
    /// Lay the options out in a row (gap 16) instead of a column (gap 8).
    pub fn row(mut self) -> Self {
        self.row = true;
        self
    }
    /// Called with the new value whenever it changes.
    pub fn on_change(mut self, f: impl Fn(&String) + 'static) -> Self {
        self.model = self.model.on_change(f);
        self
    }

    /// Builds the element tree.
    pub fn build(self) -> El {
        let RadioGroup { model, options, disabled, row } = self;
        let gd = disabled.clone();
        h::radio_group(
            model,
            options,
            disabled,
            move |opt, ctx| {
                let ts = theme::theme();
                let (s1, s2, s3) = (ctx.selected.clone(), ctx.selected.clone(), ctx.selected.clone());
                let (f, dis) = (ctx.focused.clone(), ctx.disabled || gd());
                let dot = boxed().width(px(8.0)).height(px(8.0)).radius(4.0).bg(move || if dis { ts.get().muted_foreground } else { ts.get().primary_foreground }).hidden({
                    let s = s3;
                    move || !s()
                });
                boxed().row().align(Align::Center).gap(space::S2).children((
                    boxed()
                        .width(px(16.0))
                        .height(px(16.0))
                        .radius(8.0)
                        .align(Align::Center)
                        .justify(Justify::Center)
                        .bg(move || if s1() { ts.get().primary } else { ts.get().secondary })
                        .border(move || {
                            let t = ts.get();
                            let color = if f() { t.ring } else if s2() { t.primary } else if dis { t.muted } else { t.input };
                            Border { width: if s2() { 0.0 } else { 1.0 }, color }
                        })
                        .child(dot),
                    text(opt.label.clone()).size(font::SM).color(move || if dis { ts.get().muted_foreground } else { ts.get().foreground }),
                ))
            },
            move |els| {
                let g = boxed().gap(if row { space::S4 } else { space::S2 }).children(els);
                if row { g.row() } else { g.column() }
            },
        )
    }
}

// ---- slider ----

/// Horizontal slider bound to an f32; build it with `slider`.
pub struct Slider {
    model: Model<f32>,
    opts: SliderOpts,
    disabled: Flag,
    width: f32,
    show_value: bool,
}

/// A slider bound to `value` (range 0 to 100 by default).
pub fn slider(value: impl Into<Model<f32>>) -> Slider {
    Slider { model: value.into(), opts: SliderOpts::default(), disabled: no(), width: 220.0, show_value: true }
}

impl Slider {
    /// Sets the minimum and maximum value.
    pub fn range(mut self, min: f32, max: f32) -> Self {
        self.opts.min = min;
        self.opts.max = max;
        self
    }
    /// Increment of arrow-key and drag steps.
    pub fn step(mut self, s: f32) -> Self {
        self.opts.step = s;
        self
    }
    /// Increment of PageUp/PageDown steps.
    pub fn large_step(mut self, s: f32) -> Self {
        self.opts.large_step = Some(s);
        self
    }
    /// Track width in pixels (default 220).
    pub fn width(mut self, w: f32) -> Self {
        self.width = w;
        self
    }
    /// Shows the numeric value next to the slider (default true).
    pub fn show_value(mut self, v: bool) -> Self {
        self.show_value = v;
        self
    }
    /// Ignores interaction while the flag is true.
    pub fn disabled(mut self, d: impl IntoFlag) -> Self {
        self.disabled = d.into_flag();
        self
    }
    /// Called with the new value whenever it changes.
    pub fn on_change(mut self, f: impl Fn(&f32) + 'static) -> Self {
        self.model = self.model.on_change(f);
        self
    }

    /// Builds the element tree.
    pub fn build(self) -> El {
        let Slider { model, opts, disabled, width, show_value } = self;
        let wrap_model = model.clone();
        let _ = wrap_model;
        h::slider(model, opts, disabled, move |ctx| {
            let (pct_f, value, dis, focus) = (ctx.percent.clone(), ctx.value.clone(), ctx.disabled.clone(), ctx.ix.focus);
            let (d1, d2, d3, d4) = (dis.clone(), dis.clone(), dis.clone(), dis);
            let ts = theme::theme();
            // The thumb sits in the flow after the fill, like the TypeScript component.
            let track = boxed()
                .row()
                .align(Align::Center)
                .grow(1.0)
                .height(px(6.0))
                .radius(radius::FULL)
                .bg(move || if d1() { ts.get().muted } else { ts.get().secondary })
                .glow(move || focus.get().then_some(theme::GLOW_RING))
                .children((
                    boxed().width(move || pct(pct_f())).height(px(6.0)).radius(radius::FULL).bg(move || if d2() { ts.get().muted_foreground } else { ts.get().primary }),
                    boxed()
                        .width(px(16.0))
                        .height(px(16.0))
                        .shrink(0.0)
                        .radius(radius::FULL)
                        .bg(tok(|t| t.foreground))
                        .border(move || if focus.get() { Border { width: 2.0, color: ts.get().ring } } else { Border { width: 1.0, color: ts.get().primary } })
                        .shadows(&theme::SHADOW_SM)
                        .opacity(move || if d3() { 0.5 } else { 1.0 }),
                ));
            let mut row = boxed().row().align(Align::Center).gap(space::S2).width(px(width)).child(track);
            if show_value {
                row = row.child(boxed().width(px(32.0)).row().justify(Justify::End).child(
                    text(move || format!("{}", value())).size(font::XS).color(move || if d4() { ts.get().muted_foreground } else { ts.get().foreground }),
                ));
            }
            row
        })
    }
}

// ---- input / textarea ----

fn editor_theme(size: f32) -> EditorTheme {
    EditorTheme {
        text: t_paint(|t| t.foreground),
        placeholder: t_paint(|t| t.muted_foreground),
        caret: t_paint(|t| t.ring),
        selection: Rc::new(|| rgba(0xa1a1aa59)),
        size,
    }
}

/// Single-line text input; build it with `input`.
pub struct Input {
    value: Model<String>,
    placeholder: String,
    disabled: Flag,
    width: Dim,
    on_submit: Option<Rc<dyn Fn(String)>>,
    handle: Option<h::EditorHandle>,
}

/// A single-line text input bound to `value`.
pub fn input(value: impl Into<Model<String>>) -> Input {
    Input { value: value.into(), placeholder: String::new(), disabled: no(), width: pct(100.0), on_submit: None, handle: None }
}

impl Input {
    /// Programmatic access to the input (see [`h::EditorHandle`]).
    pub fn handle(mut self, handle: &h::EditorHandle) -> Self {
        self.handle = Some(handle.clone());
        self
    }
    /// Text shown while the field is empty.
    pub fn placeholder(mut self, p: &str) -> Self {
        self.placeholder = p.to_owned();
        self
    }
    /// Field width (100% by default).
    pub fn width(mut self, w: Dim) -> Self {
        self.width = w;
        self
    }
    /// Ignores interaction while the flag is true.
    pub fn disabled(mut self, d: impl IntoFlag) -> Self {
        self.disabled = d.into_flag();
        self
    }
    /// Called with the current text when Enter is pressed.
    pub fn on_submit(mut self, f: impl Fn(String) + 'static) -> Self {
        self.on_submit = Some(Rc::new(f));
        self
    }
    /// Called with the new value whenever it changes.
    pub fn on_change(mut self, f: impl Fn(&String) + 'static) -> Self {
        self.value = self.value.on_change(f);
        self
    }

    /// Builds the element tree.
    pub fn build(self) -> El {
        let Input { value, placeholder, disabled, width, on_submit, handle } = self;
        let mut o = EditorOpts::new(value, editor_theme(font::SM));
        o.placeholder = placeholder;
        o.disabled = disabled;
        o.on_submit = on_submit;
        o.handle = handle;
        // 12 * 1.2 rounded up = 15, plus 2 * 8 padding and the border.
        h::editor(o, move |ctx, content| {
            let (focus, dis) = (ctx.ix.focus, ctx.disabled.clone());
            let ts = theme::theme();
            boxed()
                .width(width)
                .height(px(33.0))
                .padding_xy(space::S3, 8.0)
                .radius(radius::MD)
                .clip()
                .bg(move || if dis() { ts.get().muted } else { ts.get().card })
                .border(move || Border { width: 1.0, color: if focus.get() { ts.get().ring } else { ts.get().input } })
                .child(content)
        })
    }
}

/// Multi-line text input; build it with `textarea`.
pub struct Textarea {
    value: Model<String>,
    placeholder: String,
    disabled: Flag,
    width: Dim,
    height: Dim,
    on_submit: Option<Rc<dyn Fn(String)>>,
    key_bindings: Vec<crate::headless::editor::KeyBinding>,
    handle: Option<h::EditorHandle>,
}

/// A multi-line text input bound to `value`.
pub fn textarea(value: impl Into<Model<String>>) -> Textarea {
    Textarea { value: value.into(), placeholder: String::new(), disabled: no(), width: pct(100.0), height: px(120.0), on_submit: None, key_bindings: Vec::new(), handle: None }
}

impl Textarea {
    /// Text shown while the field is empty.
    pub fn placeholder(mut self, p: &str) -> Self {
        self.placeholder = p.to_owned();
        self
    }
    /// Sets the width and height (100% by 120 px by default).
    pub fn size(mut self, w: Dim, h: Dim) -> Self {
        self.width = w;
        self.height = h;
        self
    }
    /// Ignores interaction while the flag is true.
    pub fn disabled(mut self, d: impl IntoFlag) -> Self {
        self.disabled = d.into_flag();
        self
    }
    /// Called on Ctrl+Enter.
    pub fn on_submit(mut self, f: impl Fn(String) + 'static) -> Self {
        self.on_submit = Some(Rc::new(f));
        self
    }
    /// Custom key bindings, which take precedence over the built-in keys (`keyBindings`).
    pub fn key_bindings(mut self, bindings: Vec<crate::headless::editor::KeyBinding>) -> Self {
        self.key_bindings = bindings;
        self
    }
    /// Called with the new value whenever it changes.
    pub fn on_change(mut self, f: impl Fn(&String) + 'static) -> Self {
        self.value = self.value.on_change(f);
        self
    }
    /// Programmatic access to the textarea (`TextareaHandle`).
    pub fn handle(mut self, handle: &h::EditorHandle) -> Self {
        self.handle = Some(handle.clone());
        self
    }

    /// Builds the element tree.
    pub fn build(self) -> El {
        let Textarea { value, placeholder, disabled, width, height, on_submit, key_bindings, handle } = self;
        // The TypeScript textarea draws 14 px text on 17 px lines whatever the theme says.
        let mut o = EditorOpts::new(value, editor_theme(14.0));
        o.placeholder = placeholder;
        o.disabled = disabled;
        o.multiline = true;
        o.on_submit = on_submit;
        o.key_bindings = key_bindings;
        o.handle = handle;
        h::editor(o, move |ctx, content| {
            let (focus, dis) = (ctx.ix.focus, ctx.disabled.clone());
            let ts = theme::theme();
            boxed()
                .width(width)
                .height(height)
                .padding(space::S3)
                .radius(radius::MD)
                .scroll_y()
                .scrollbar(Color::TRANSPARENT)
                .bg(move || if dis() { ts.get().muted } else { ts.get().card })
                .border(move || if focus.get() { Border { width: 2.0, color: ts.get().ring } } else { Border { width: 1.0, color: ts.get().input } })
                .child(content)
        })
    }
}

// ---- select / combobox ----

fn menu_panel(rows: El, width: Dim) -> El {
    boxed()
        .column()
        .width(if width == Dim::Grow { Dim::Auto } else { width })
        .gradient(Some(theme::GRADIENT_GLASS))
        .bg(tok(|t| t.popover))
        .radius(radius::MD)
        .border(Border { width: 1.0, color: theme::BORDER_GLASS_RIM })
        .padding(space::S0_5)
        .shadows(&theme::SHADOW_LG)
        .child(rows)
}

fn option_row(label: String, selected: Rc<dyn Fn() -> bool>, highlighted: Rc<dyn Fn() -> bool>, disabled: bool) -> El {
    let ts = theme::theme();
    boxed()
        .row()
        .align(Align::Center)
        .width(grow())
        .gap(space::S2)
        .padding_xy(space::S2, space::S1_5)
        .radius(radius::SM)
        .bg(move || if highlighted() { ts.get().accent } else { TRANSPARENT })
        .children((
            boxed().grow(1.0).child(text(label).size(font::SM).color(move || if disabled { ts.get().muted_foreground } else { ts.get().foreground })),
            text("x").size(font::XS).color(tok(|t| t.foreground)).hidden(move || !selected()),
        ))
}

fn field_box(width: Dim, focus: crate::reactive::Signal<bool>, dis: Flag, open: Rc<dyn Fn() -> bool>, body: El) -> El {
    let ts = theme::theme();
    boxed()
        .row()
        .align(Align::Center)
        .height(px(36.0))
        .width(width)
        .padding_xy(space::S3, 0.0)
        .gap(space::S2)
        .radius(radius::MD)
        .bg(move || if dis() { ts.get().muted } else { ts.get().card })
        .border(move || Border { width: 1.0, color: if focus.get() { ts.get().ring } else { ts.get().input } })
        .shadows(&theme::SHADOW_XS)
        .glow(move || focus.get().then_some(theme::GLOW_RING))
        .children((boxed().grow(1.0).child(body), text(move || (if open() { "^" } else { "v" }).to_owned()).size(font::XS).color(tok(|t| t.muted_foreground))))
}

/// Dropdown select bound to the chosen option value; build it with `select`.
pub struct Select {
    model: Model<String>,
    options: Vec<SelectOption>,
    placeholder: String,
    disabled: Flag,
    width: Dim,
}

/// A dropdown select bound to `value` over `options`.
pub fn select(value: impl Into<Model<String>>, options: Vec<SelectOption>) -> Select {
    Select { model: value.into(), options, placeholder: "Select…".to_owned(), disabled: no(), width: Dim::Grow }
}

impl Select {
    /// Text shown while the field is empty.
    pub fn placeholder(mut self, p: &str) -> Self {
        self.placeholder = p.to_owned();
        self
    }
    /// Width of the field and its menu: pixels (`180.0`), `pct(..)` or `grow()` (the default).
    pub fn width(mut self, w: impl Into<Dim>) -> Self {
        self.width = w.into();
        self
    }
    /// Ignores interaction while the flag is true.
    pub fn disabled(mut self, d: impl IntoFlag) -> Self {
        self.disabled = d.into_flag();
        self
    }
    /// Called with the new value whenever it changes.
    pub fn on_change(mut self, f: impl Fn(&String) + 'static) -> Self {
        self.model = self.model.on_change(f);
        self
    }

    /// Builds the element tree.
    pub fn build(self) -> El {
        let Select { model, options, placeholder, disabled, width } = self;
        h::select(
            model,
            options,
            disabled,
            move |ctx| {
                let ts = theme::theme();
                let (label, dis) = (ctx.label.clone(), ctx.disabled.clone());
                let (l2, d2, ph) = (label.clone(), dis.clone(), placeholder.clone());
                let body = text(move || {
                    let l = l2();
                    if l.is_empty() { ph.clone() } else { l }
                })
                .size(font::SM)
                .color(move || if d2() || label().is_empty() { ts.get().muted_foreground } else { ts.get().foreground });
                field_box(width, ctx.ix.focus, dis, ctx.open.clone(), body)
            },
            |o, ctx| option_row(o.label.clone(), ctx.selected, ctx.highlighted, ctx.disabled),
            move |rows| menu_panel(boxed().column().children(rows), width),
        )
    }
}

/// Filterable select bound to the chosen option value; build it with `combobox`.
pub struct Combobox {
    model: Model<String>,
    options: Vec<ComboOption>,
    placeholder: String,
    disabled: Flag,
    width: Dim,
    filter: fn(&ComboOption, &str) -> bool,
}

/// A filterable select bound to `value` over `options`.
pub fn combobox(value: impl Into<Model<String>>, options: Vec<ComboOption>) -> Combobox {
    Combobox { model: value.into(), options, placeholder: "Search…".to_owned(), disabled: no(), width: Dim::Grow, filter: h::default_filter }
}

impl Combobox {
    /// Text shown while the field is empty.
    pub fn placeholder(mut self, p: &str) -> Self {
        self.placeholder = p.to_owned();
        self
    }
    /// Width of the field and its menu: pixels (`180.0`), `pct(..)` or `grow()` (the default).
    pub fn width(mut self, w: impl Into<Dim>) -> Self {
        self.width = w.into();
        self
    }
    /// Ignores interaction while the flag is true.
    pub fn disabled(mut self, d: impl IntoFlag) -> Self {
        self.disabled = d.into_flag();
        self
    }
    /// Replaces the predicate matching an option against the typed text.
    pub fn filter(mut self, f: fn(&ComboOption, &str) -> bool) -> Self {
        self.filter = f;
        self
    }
    /// Called with the new value whenever it changes.
    pub fn on_change(mut self, f: impl Fn(&String) + 'static) -> Self {
        self.model = self.model.on_change(f);
        self
    }

    /// Builds the element tree.
    pub fn build(self) -> El {
        let Combobox { model, options, placeholder, disabled, width, filter } = self;
        h::combobox(
            model,
            options,
            filter,
            disabled,
            move |ctx| {
                let ts = theme::theme();
                let (q, dis) = (ctx.query.clone(), ctx.disabled.clone());
                let (q2, d2, ph) = (q.clone(), dis.clone(), placeholder.clone());
                let body = text(move || {
                    let v = q2();
                    if v.is_empty() { ph.clone() } else { v }
                })
                .size(font::SM)
                .color(move || if d2() || q().is_empty() { ts.get().muted_foreground } else { ts.get().foreground });
                field_box(width, ctx.ix.focus, dis, ctx.open.clone(), body)
            },
            |o, ctx| option_row(o.label.clone(), ctx.selected, ctx.highlighted, ctx.disabled),
            move |rows| menu_panel(rows, width),
        )
    }
}

builders!(Button, Checkbox, Switch, RadioGroup, Slider, Input, Textarea, Select, Combobox);

#[allow(dead_code)]
fn unused() -> Paint {
    paint(TRANSPARENT)
}
