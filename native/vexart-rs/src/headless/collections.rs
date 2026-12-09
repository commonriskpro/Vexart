//! Collections: list, virtual list, table, tabs and scroll view.

use super::nav::{Nav, Orientation};
use super::{Flag, IntoFlag, Ix, Model};
use crate::dynamic::each;
use crate::events::{EventKind, Key};
use crate::reactive::{create_memo, create_signal, untrack, Signal};
use crate::style::*;
use crate::tree::NodeId;
use crate::ui::{boxed, El};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Per-item state handed to a list item render closure.
pub struct ItemCtx {
    /// `true` while the item is the selected one.
    pub selected: Rc<dyn Fn() -> bool>,
    /// `true` while the pointer is over the item.
    pub hover: Signal<bool>,
    /// The collection has keyboard focus.
    pub focused: Rc<dyn Fn() -> bool>,
}

fn item_ctx(index: usize, selected: &Model<Option<usize>>, focus: Signal<bool>) -> (ItemCtx, Signal<bool>) {
    let hover = create_signal(false);
    let r = selected.reader();
    (ItemCtx { selected: Rc::new(move || r() == Some(index)), hover, focused: Rc::new(move || focus.get()) }, hover)
}

// ---- list ----

/// A keyboard-navigable list of `count` items. Up/Down (and `jk`), Home/End and Page keys move
/// `selected`, which scrolls into view; Enter calls `on_select`; a click selects and activates.
/// `render_item(i, ctx)` draws item `i`.
pub fn list(
    count: usize,
    selected: Model<Option<usize>>,
    disabled: impl IntoFlag,
    on_select: impl Fn(usize) + 'static,
    render_item: impl Fn(usize, ItemCtx) -> El,
    render_list: impl FnOnce(Vec<El>) -> El,
) -> El {
    let disabled = disabled.into_flag();
    let focus = create_signal(false);
    let ids: Rc<RefCell<Vec<Option<NodeId>>>> = Rc::new(RefCell::new(vec![None; count]));
    let on_select = Rc::new(on_select);
    let rows: Vec<El> = (0..count)
        .map(|i| {
            let (ctx, hover) = item_ctx(i, &selected, focus);
            let (m, d, os, ids) = (selected.clone(), disabled.clone(), on_select.clone(), ids.clone());
            render_item(i, ctx)
                .on_enter(move |_| hover.set(true))
                .on_leave(move |_| hover.set(false))
                .on_mount(move |id| ids.borrow_mut()[i] = Some(id))
                .on_press(move |e| {
                    if !d() {
                        m.set(Some(i));
                        os(i);
                        e.focus_current();
                    }
                })
        })
        .collect();
    let nav = Nav::default();
    let (m, d) = (selected, disabled);
    render_list(rows)
        .focusable()
        .on_focus(move |_| focus.set(true))
        .on_blur(move |_| focus.set(false))
        .on_key(move |e| {
            let EventKind::Key(k) = e.kind else { return };
            if d() {
                return;
            }
            let cur = untrack(|| m.get());
            if k.key == Key::Enter {
                if let Some(i) = cur {
                    on_select(i);
                    e.stop_propagation();
                }
                return;
            }
            if !nav.handles(k) {
                return;
            }
            if let Some(i) = nav.key(k, count, cur, &|_| false) {
                m.set(Some(i));
                if let Some(id) = ids.borrow().get(i).copied().flatten() {
                    e.reveal(id, 0.0);
                }
            }
            e.prevent_default();
            e.stop_propagation();
        })
}

// ---- virtual list ----

/// Geometry of a [`virtual_list`].
pub struct VirtualOpts {
    /// Height of every row, in px.
    pub item_height: f32,
    /// Viewport height in pixels.
    pub height: f32,
    /// Rows rendered beyond the viewport on each side.
    pub overscan: usize,
}

/// A list of `count` fixed-height rows of which only the visible window (plus `overscan`) exists
/// as nodes: scrolling creates and destroys rows at the window's edges, so the cost follows the
/// viewport, not `count`. The wheel scrolls by pixels, the keys (as in `list`) move `selected` and
/// keep it in view. `render_item(i, ctx)` is called once per row creation.
pub fn virtual_list(
    count: impl Fn() -> usize + 'static,
    opts: VirtualOpts,
    selected: Model<Option<usize>>,
    on_select: impl Fn(usize) + 'static,
    render_item: impl Fn(usize, ItemCtx) -> El + 'static,
) -> El {
    let VirtualOpts { item_height: ih, height, overscan } = opts;
    let count = Rc::new(count);
    let offset = create_signal(0.0f32);
    let focus = create_signal(false);
    let max_offset = {
        let c = count.clone();
        move || (c() as f32 * ih - height).max(0.0)
    };
    let range = {
        let c = count.clone();
        let max = max_offset.clone();
        create_memo(move || {
            let n = c();
            let off = offset.get().clamp(0.0, max());
            let start = ((off / ih).floor() as usize).saturating_sub(overscan);
            let end = (((off + height) / ih).ceil() as usize + overscan).min(n);
            (start.min(end), end)
        })
    };
    let render_item = Rc::new(render_item);
    let sel = selected.clone();
    let os = Rc::new(on_select);
    let row_os = os.clone();
    let rows = each(move || {
        let (s, e) = range.get();
        (s..e).collect::<Vec<_>>()
    }, |i| *i, move |i| {
        let (ctx, hover) = item_ctx(i, &sel, focus);
        let (m, os) = (sel.clone(), row_os.clone());
        render_item(i, ctx).height(px(ih)).shrink(0.0).on_enter(move |_| hover.set(true)).on_leave(move |_| hover.set(false)).on_press(move |e| {
            // Like the TypeScript row press: select the row, report it, take focus.
            m.set(Some(i));
            os(i);
            e.focus_current();
        })
    })
    .column()
    .shrink(0.0);
    let rows = rows.margins({
        let max = max_offset.clone();
        move || [range.get().0 as f32 * ih - offset.get().clamp(0.0, max()), 0.0, 0.0, 0.0]
    });
    let m = selected;
    let nav = Nav::default();
    let (kc, km, kos, kmax) = (count.clone(), m.clone(), os.clone(), max_offset.clone());
    boxed()
        .column()
        .height(px(height))
        .clip()
        .focusable()
        .on_focus(move |_| focus.set(true))
        .on_blur(move |_| focus.set(false))
        .on_scroll(move |e| {
            if let EventKind::Scroll { dy, .. } = e.kind {
                let max = kmax();
                if (dy > 0.0 && offset.get_untracked() < max) || (dy < 0.0 && offset.get_untracked() > 0.0) {
                    offset.set((offset.get_untracked() + dy).clamp(0.0, max));
                    e.prevent_default();
                    e.stop_propagation();
                }
            }
        })
        .on_key(move |e| {
            let EventKind::Key(k) = e.kind else { return };
            let n = kc();
            if k.key == Key::Enter {
                if let Some(i) = untrack(|| km.get()) {
                    kos(i);
                    e.stop_propagation();
                }
                return;
            }
            if !nav.handles(k) {
                return;
            }
            let page = Nav { page: (height / ih).floor().max(1.0) as usize, ..nav };
            if let Some(i) = page.key(k, n, untrack(|| km.get()), &|_| false) {
                km.set(Some(i));
                // Keep the row in view: the window follows by pixels.
                let top = i as f32 * ih;
                let cur = offset.get_untracked();
                if top < cur {
                    offset.set(top);
                } else if top + ih > cur + height {
                    offset.set((top + ih - height).max(0.0));
                }
            }
            e.prevent_default();
            e.stop_propagation();
        })
        .on_press(move |_| {})
        .child(rows)
}

// ---- table ----

/// A table column.
#[derive(Debug, Clone, PartialEq)]
pub struct Column {
    /// Key identifying the column.
    pub key: String,
    /// Header text.
    pub header: String,
    /// `None` grows to share the free width.
    pub width: Option<f32>,
    /// Horizontal text alignment of the cells.
    pub align: TextAlign,
}

impl Column {
    /// A growing, left-aligned column.
    pub fn new(key: &str, header: &str) -> Column {
        Column { key: key.to_owned(), header: header.to_owned(), width: None, align: TextAlign::Left }
    }

    /// Give the column a fixed width of `w` px.
    pub fn width(mut self, w: f32) -> Column {
        self.width = Some(w);
        self
    }

    fn dim(&self) -> Dim {
        self.width.map_or(Dim::Auto, px)
    }
}

/// Per-row state handed to the table render closures.
pub struct RowCtx {
    /// `true` while the row is the selected one.
    pub selected: Rc<dyn Fn() -> bool>,
    /// `true` while the table has keyboard focus.
    pub focused: Rc<dyn Fn() -> bool>,
    /// Index of the row in the data rows.
    pub index: usize,
}

/// A table: header row plus data rows (`rows[r][c]` follows `columns`). Rows are selectable by
/// click and by Up/Down/Home/End (the table is the focus stop); `on_select` runs on a click or
/// Enter. Visuals come from `render_header`, `render_cell`, `render_row` and `render_table`.
#[allow(clippy::too_many_arguments)]
pub fn table(
    columns: Vec<Column>,
    rows: Vec<Vec<String>>,
    selected: Model<Option<usize>>,
    disabled: impl IntoFlag,
    on_select: impl Fn(usize) + 'static,
    render_header: impl Fn(&Column) -> El,
    render_cell: impl Fn(&str, &Column, &RowCtx) -> El,
    render_row: impl Fn(Vec<El>, &RowCtx) -> El,
    render_table: impl FnOnce(Vec<El>) -> El,
) -> El {
    let disabled = disabled.into_flag();
    let focus = create_signal(false);
    let n = rows.len();
    let on_select = Rc::new(on_select);
    let mut out: Vec<El> = Vec::with_capacity(n + 1);
    let head: Vec<El> = columns.iter().map(|c| boxed().width(c.dim()).grow(if c.width.is_none() { 1.0 } else { 0.0 }).shrink(if c.width.is_none() { 1.0 } else { 0.0 }).child(render_header(c))).collect();
    out.push(boxed().row().width(grow()).children(head));
    for (r, row) in rows.iter().enumerate() {
        let sel = selected.reader();
        let ctx = RowCtx { selected: Rc::new(move || sel() == Some(r)), focused: Rc::new(move || focus.get()), index: r };
        let cells: Vec<El> = columns
            .iter()
            .enumerate()
            .map(|(c, col)| {
                let v = row.get(c).map(String::as_str).unwrap_or("");
                boxed().width(col.dim()).grow(if col.width.is_none() { 1.0 } else { 0.0 }).shrink(if col.width.is_none() { 1.0 } else { 0.0 }).child(render_cell(v, col, &ctx))
            })
            .collect();
        let (m, d, os) = (selected.clone(), disabled.clone(), on_select.clone());
        out.push(render_row(cells, &ctx).on_press(move |e| {
            if !d() {
                m.set(Some(r));
                os(r);
                e.focus_current();
            }
        }));
    }
    let nav = Nav::default();
    let (m, d) = (selected, disabled);
    render_table(out)
        .focusable()
        .on_focus(move |_| focus.set(true))
        .on_blur(move |_| focus.set(false))
        .on_key(move |e| {
            let EventKind::Key(k) = e.kind else { return };
            if d() {
                return;
            }
            let cur = untrack(|| m.get());
            if k.key == Key::Enter {
                if let Some(i) = cur {
                    on_select(i);
                    e.stop_propagation();
                }
                return;
            }
            if !nav.handles(k) {
                return;
            }
            if let Some(i) = nav.key(k, n, cur, &|_| false) {
                m.set(Some(i));
            }
            e.prevent_default();
            e.stop_propagation();
        })
}

// ---- tabs ----

/// Per-tab state handed to the tab render closure.
pub struct TabCtx {
    /// `true` while this tab is the active one.
    pub active: Rc<dyn Fn() -> bool>,
    /// `true` while the pointer is over the tab.
    pub hover: Signal<bool>,
    /// `true` while the tab bar has keyboard focus.
    pub focused: Rc<dyn Fn() -> bool>,
}

/// One tab: a label and a lazily built content panel.
pub struct Tab {
    /// Text of the tab button.
    pub label: String,
    /// Builds the panel content each time the tab becomes active.
    pub content: Rc<dyn Fn() -> El>,
}

impl Tab {
    /// A tab labelled `label` whose panel is built by `content`.
    pub fn new(label: &str, content: impl Fn() -> El + 'static) -> Tab {
        Tab { label: label.to_owned(), content: Rc::new(content) }
    }
}

/// Tabs: the tab bar is the focus stop, Left/Right (and `hl`) switch the active tab, a click
/// activates one. Only the active tab's content exists in the tree (rebuilt when it becomes
/// active). `render_container(bar, panel)` lays the two out.
pub fn tabs(
    tabs: Vec<Tab>,
    active: impl Into<Model<usize>>,
    render_tab: impl Fn(&Tab, TabCtx) -> El,
    render_bar: impl FnOnce(Vec<El>) -> El,
    render_panel: impl FnOnce(El) -> El,
    render_container: impl FnOnce(El, El) -> El,
) -> El {
    let active: Model<usize> = active.into();
    let focus = create_signal(false);
    let n = tabs.len();
    let els: Vec<El> = tabs
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let hover = create_signal(false);
            let (a, f) = (active.reader(), focus);
            let ctx = TabCtx { active: Rc::new(move || a() == i), hover, focused: Rc::new(move || f.get()) };
            let m = active.clone();
            render_tab(t, ctx).on_enter(move |_| hover.set(true)).on_leave(move |_| hover.set(false)).on_press(move |e| {
                m.set(i);
                e.focus_current();
            })
        })
        .collect();
    let nav = Nav { orientation: Orientation::Horizontal, ..Nav::default() };
    let km = active.clone();
    let bar = render_bar(els)
        .focusable()
        .on_focus(move |_| focus.set(true))
        .on_blur(move |_| focus.set(false))
        .on_key(move |e| {
            let EventKind::Key(k) = e.kind else { return };
            if !nav.handles(k) || matches!(k.key, Key::PageUp | Key::PageDown) {
                return;
            }
            if let Some(i) = nav.key(k, n, Some(untrack(|| km.get())), &|_| false) {
                km.set(i);
            }
            e.prevent_default();
            e.stop_propagation();
        });
    let contents: Rc<Vec<Rc<dyn Fn() -> El>>> = Rc::new(tabs.iter().map(|t| t.content.clone()).collect());
    let r = active.reader();
    let panel = each(move || vec![r()], |i| *i, move |i| contents.get(i).map_or_else(boxed, |c| c())).column();
    render_container(bar, render_panel(panel))
}

// ---- scroll view ----

/// A vertically scrolling container that takes the keyboard (arrows, Page keys, Home/End scroll
/// it, as for every scroll box in this crate) and optionally draws a scrollbar.
pub fn scroll_view(scrollbar: Option<vexart_core::Color>, content: El) -> El {
    let el = content.scroll_y().focusable();
    match scrollbar {
        Some(c) => el.scrollbar(c),
        None => el,
    }
}

#[allow(dead_code)]
fn unused(_: Flag, _: Ix, _: &Cell<u8>) {}
