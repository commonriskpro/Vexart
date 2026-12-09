//! Styled collections: list, virtual list, table, tabs and scroll view.

use super::builders;
use crate::headless::collections::{self as h, Column, Tab, VirtualOpts};
use crate::headless::{no, Flag, IntoFlag, Model};
use crate::style::*;
use crate::theme::{self, font, radius, space, tok, weight};
use crate::ui::{boxed, text, El};
use std::rc::Rc;
use vexart_core::Color;

const TRANSPARENT: Color = rgba(0x00000000);

fn framed(el: El) -> El {
    let ts = theme::theme();
    el.bg(tok(|t| t.card)).radius(radius::MD).border(move || Border { width: 1.0, color: ts.get().border })
}

// ---- list ----

/// Selectable list of text rows; build it with `list`.
pub struct List {
    items: Vec<String>,
    selected: Model<Option<usize>>,
    disabled: Flag,
    on_select: Rc<dyn Fn(usize)>,
    width: Option<Dim>,
    height: Option<Dim>,
}

/// A list of text rows; the selected index lives in `selected`.
pub fn list(items: Vec<String>, selected: Model<Option<usize>>) -> List {
    List { items, selected, disabled: no(), on_select: Rc::new(|_| {}), width: None, height: None }
}

impl List {
    /// Called with the row index when a row is chosen.
    pub fn on_select(mut self, f: impl Fn(usize) + 'static) -> Self {
        self.on_select = Rc::new(f);
        self
    }
    /// Ignores interaction while the flag is true.
    pub fn disabled(mut self, d: impl IntoFlag) -> Self {
        self.disabled = d.into_flag();
        self
    }
    /// Sets the list width and height.
    pub fn size(mut self, w: Dim, h: Dim) -> Self {
        self.width = Some(w);
        self.height = Some(h);
        self
    }

    /// Builds the element tree.
    pub fn build(self) -> El {
        let List { items, selected, disabled, on_select, width, height } = self;
        let n = items.len();
        let ts = theme::theme();
        let el = h::list(
            n,
            selected,
            disabled,
            move |i| on_select(i),
            move |i, ctx| {
                let (sel, sel2, hover, focus) = (ctx.selected.clone(), ctx.selected.clone(), ctx.hover, ctx.focused.clone());
                boxed()
                    .width(pct(100.0))
                    .padding_xy(space::S3, space::S2)
                    .bg(move || if sel() || hover.get() { ts.get().accent } else { TRANSPARENT })
                    .glow(move || (sel2() && focus()).then_some(theme::GLOW_RING))
                    .child(text(items[i].clone()).size(font::SM).color(tok(|t| t.foreground)))
            },
            |rows| framed(boxed().column().scroll_y()).children(rows),
        );
        let el = match width {
            Some(w) => el.width(w),
            None => el,
        };
        match height {
            Some(h) => el.height(h),
            None => el,
        }
    }
}

// ---- virtual list ----

/// A scrolling list that only builds the visible rows of `count` items, each `item_height` pixels high in a `height` pixel viewport.
pub fn virtual_list(
    count: impl Fn() -> usize + 'static,
    item_height: f32,
    height: f32,
    selected: Model<Option<usize>>,
    render_item: impl Fn(usize) -> El + 'static,
) -> El {
    let ts = theme::theme();
    let inner = h::virtual_list(count, VirtualOpts { item_height, height, overscan: 3 }, selected, |_| {}, move |i, ctx| {
        let (sel, hover) = (ctx.selected.clone(), ctx.hover);
        boxed().width(pct(100.0)).bg(move || if sel() || hover.get() { ts.get().accent } else { TRANSPARENT }).child(render_item(i))
    });
    framed(boxed().column().clip()).child(inner)
}

// ---- table ----

/// Table with a header row and selectable rows; build it with `table`.
pub struct Table {
    columns: Vec<Column>,
    rows: Vec<Vec<String>>,
    selected: Model<Option<usize>>,
    striped: bool,
    disabled: Flag,
    on_select: Rc<dyn Fn(usize)>,
}

/// A table with a header from `columns` and the string cells in `rows`; `selected` holds the chosen row.
pub fn table(columns: Vec<Column>, rows: Vec<Vec<String>>, selected: Model<Option<usize>>) -> Table {
    Table { columns, rows, selected, striped: true, disabled: no(), on_select: Rc::new(|_| {}) }
}

impl Table {
    /// Alternates row backgrounds (default true).
    pub fn striped(mut self, s: bool) -> Self {
        self.striped = s;
        self
    }
    /// Called with the row index when a row is chosen.
    pub fn on_select(mut self, f: impl Fn(usize) + 'static) -> Self {
        self.on_select = Rc::new(f);
        self
    }
    /// Ignores interaction while the flag is true.
    pub fn disabled(mut self, d: impl IntoFlag) -> Self {
        self.disabled = d.into_flag();
        self
    }

    /// Builds the element tree.
    pub fn build(self) -> El {
        let Table { columns, rows, selected, striped, disabled, on_select } = self;
        let ts = theme::theme();
        // All-fixed columns size the table to their sum (plus the 1px border each side).
        let total: Option<f32> = columns.iter().map(|c| c.width).sum();
        h::table(
            columns,
            rows,
            selected,
            disabled,
            move |i| on_select(i),
            |col| boxed().padding_xy(space::S2, space::S1).child(text(col.header.clone()).size(font::XS).weight(weight::SEMIBOLD).color(tok(|t| t.muted_foreground))),
            |v, _col, ctx| {
                let sel = ctx.selected.clone();
                boxed().padding_xy(space::S2, space::S1).child(text(v.to_owned()).size(font::SM).color(move || if sel() { ts.get().primary } else { ts.get().foreground }))
            },
            move |cells, ctx| {
                let sel = ctx.selected.clone();
                let odd = ctx.index % 2 == 1;
                boxed().row().width(grow()).border_bottom(1.0, TRANSPARENT).border({
                    move || Border { width: 1.0, color: ts.get().border }
                }).bg(move || {
                    let t = ts.get();
                    if sel() {
                        t.accent
                    } else if striped && odd {
                        t.secondary
                    } else {
                        t.card
                    }
                }).children(cells)
            },
            move |rows| {
                let el = boxed().column().radius(radius::MD).border(move || Border { width: 1.0, color: ts.get().border }).clip().children(rows);
                match total {
                    Some(t) => el.width(px(t + 2.0)).align_self(Align::Start),
                    None => el,
                }
            },
        )
    }
}

// ---- tabs ----

/// Visual style of the tab strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TabsVariant {
    /// Pill-shaped active tab on a muted strip.
    #[default]
    Default,
    /// Underlined active tab on a flat strip.
    Line,
}

/// Tab strip bound to the active index; build it with `tabs`.
pub struct Tabs {
    tabs: Vec<Tab>,
    active: Model<usize>,
    variant: TabsVariant,
}

/// A tab strip over `tabs`, with the active index in `active`.
pub fn tabs(tabs: Vec<Tab>, active: impl Into<Model<usize>>) -> Tabs {
    Tabs { tabs, active: active.into(), variant: TabsVariant::Default }
}

impl Tabs {
    /// Sets the visual variant.
    pub fn variant(mut self, v: TabsVariant) -> Self {
        self.variant = v;
        self
    }

    /// Builds the element tree.
    pub fn build(self) -> El {
        let Tabs { tabs, active, variant } = self;
        let line = variant == TabsVariant::Line;
        let ts = theme::theme();
        h::tabs(
            tabs,
            active,
            move |tab, ctx| {
                let (a1, a2, a3, a4, a5) = (ctx.active.clone(), ctx.active.clone(), ctx.active.clone(), ctx.active.clone(), ctx.active.clone());
                let hover = ctx.hover;
                boxed()
                    .row()
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .height(px(36.0))
                    .padding_xy(space::S3, 0.0)
                    .radius(if line { 0.0 } else { radius::MD })
                    .bg(move || {
                        let t = ts.get();
                        match (line, a1(), hover.get()) {
                            (false, true, _) => t.background,
                            (true, true, _) => t.secondary,
                            (_, false, true) => t.accent,
                            _ => TRANSPARENT,
                        }
                    })
                    .border_sides(move || (line && a2()).then_some([0.0, 0.0, 2.0, 0.0]))
                    .border(move || Border { width: 0.0, color: if line && a3() { ts.get().foreground } else { TRANSPARENT } })
                    .child(
                        text(tab.label.clone())
                            .size(font::SM)
                            .weight(move || if a4() { weight::MEDIUM } else { weight::NORMAL })
                            .color(move || if a5() { ts.get().foreground } else { ts.get().muted_foreground }),
                    )
            },
            move |els| {
                let el = boxed()
                    .row()
                    .align_self(Align::Start)
                    .bg(move || if line { ts.get().card } else { ts.get().muted })
                    .radius(if line { radius::MD } else { radius::LG })
                    .padding(space::S0_5)
                    .gap(if line { space::S1 } else { 0.0 })
                    .children(els);
                if line {
                    el.border_sides(Some([0.0, 0.0, 1.0, 0.0])).border(move || Border { width: 1.0, color: ts.get().border })
                } else {
                    el
                }
            },
            |panel| boxed().column().width(pct(100.0)).padding_xy(0.0, 0.0).margins([space::S4, 0.0, 0.0, 0.0]).child(panel),
            |bar, panel| boxed().column().width(pct(100.0)).children((bar, panel)),
        )
    }
}

// ---- scroll view ----

/// Vertically scrolling container; build it with `scroll_view`.
pub struct ScrollView {
    children: Vec<El>,
    width: Option<Dim>,
    height: Option<Dim>,
    gap: f32,
    padding: f32,
}

/// An empty vertical scroll view.
pub fn scroll_view() -> ScrollView {
    ScrollView { children: Vec::new(), width: None, height: None, gap: 0.0, padding: 0.0 }
}

impl ScrollView {
    /// Sets the viewport width and height.
    pub fn size(mut self, w: Dim, h: Dim) -> Self {
        self.width = Some(w);
        self.height = Some(h);
        self
    }
    /// Space between children, in pixels.
    pub fn gap(mut self, g: f32) -> Self {
        self.gap = g;
        self
    }
    /// Inner padding on all sides, in pixels.
    pub fn padding(mut self, p: f32) -> Self {
        self.padding = p;
        self
    }
    /// Appends one child.
    pub fn child(mut self, c: impl Into<El>) -> Self {
        self.children.push(c.into());
        self
    }
    /// Appends several children.
    pub fn children(mut self, c: impl crate::ui::IntoChildren) -> Self {
        c.push_into(&mut self.children);
        self
    }

    /// Builds the element tree.
    pub fn build(self) -> El {
        let ts = theme::theme();
        let el = boxed()
            .column()
            .gap(self.gap)
            .padding(self.padding)
            .bg(tok(|t| t.secondary))
            .radius(radius::MD)
            .border(move || Border { width: 1.0, color: ts.get().input })
            .scrollbar(tok(|t| t.border))
            .scroll_y()
            .focusable()
            .children(self.children);
        let el = match self.width {
            Some(w) => el.width(w),
            None => el,
        };
        match self.height {
            Some(h) => el.height(h),
            None => el,
        }
    }
}

builders!(List, Table, Tabs, ScrollView);
