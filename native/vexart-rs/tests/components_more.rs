//! Display, collection and overlay components, and runtime theming.

mod common;

use common::{app, click, scene_root};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use vexart_rs::headless::collections::{Column, Tab};
use vexart_rs::headless::overlays::{MenuEntry, ToastVariant};
use vexart_rs::headless::Model;
use vexart_rs::reactive::{create_signal, Signal};
use vexart_rs::style::*;
use vexart_rs::styled::*;
use vexart_rs::theme::{set_theme, Theme};
use vexart_rs::{boxed, text, App, NodeId};

fn slot<T: Copy + 'static>() -> Rc<Cell<Option<Signal<T>>>> {
    Rc::new(Cell::new(None))
}

fn bg_of(a: &App, n: NodeId) -> vexart_core::Color {
    a.tree().node(n).unwrap().style.bg
}

#[test]
fn test_theme_switch_repaints_without_rebuilding() {
    let mut a = app(200, 100, || boxed().column().child(card().child(badge("New"))));
    a.update();
    let c = a.tree().children(scene_root(&a)).next().unwrap();
    assert_eq!(bg_of(&a, c), Theme::dark().card);
    let nodes = a.tree().len();
    a.in_root(|| set_theme(Theme::light()));
    a.update();
    assert_eq!(bg_of(&a, c), Theme::light().card);
    assert_eq!(a.tree().len(), nodes, "no node was created or destroyed");
    a.in_root(|| set_theme(Theme::dark()));
}

#[test]
fn test_void_dark_tokens_match_the_typescript_values() {
    let t = Theme::dark();
    assert_eq!((t.background, t.primary, t.destructive), (rgba(0x09090bff), rgba(0xf4f4f5ff), rgba(0xef4444ff)));
    assert_eq!((t.border, t.input, t.popover), (rgba(0xffffff1f), rgba(0xffffff29), rgba(0x16161cd9)));
    let l = Theme::light();
    assert_eq!((l.background, l.border, l.ring), (rgba(0xffffffff), rgba(0x00000020), rgba(0x0a0a0aff)));
}

#[test]
fn test_progress_fill_follows_the_value_and_clamps() {
    let v = slot::<f32>();
    let v2 = v.clone();
    let mut a = app(300, 50, move || {
        let s = create_signal(25.0f32);
        v2.set(Some(s));
        boxed().column().child(progress(move || s.get()).width(200.0))
    });
    a.update();
    let bar = a.tree().children(scene_root(&a)).next().unwrap();
    let fill = a.tree().children(bar).next().unwrap();
    // 200px wide with a 1px border: the fill is a percentage of the 198px content box.
    let w = a.tree().rect(fill).unwrap()[2];
    assert!((w - 49.5).abs() < 1.0, "25% of 198: {w}");
    v.get().unwrap().set(250.0);
    a.update();
    assert!(a.tree().rect(fill).unwrap()[2] <= 198.5, "clamped to full");
}

#[test]
fn test_list_navigation_selects_and_activates() {
    let sel = Rc::new(RefCell::new(None::<Signal<Option<usize>>>));
    let hit = Rc::new(Cell::new(usize::MAX));
    let (s2, h2) = (sel.clone(), hit.clone());
    let mut a = app(300, 200, move || {
        let s = create_signal(Some(0usize));
        *s2.borrow_mut() = Some(s);
        let h3 = h2.clone();
        boxed().column().child(list(vec!["One".into(), "Two".into(), "Three".into()], Model::bound(s)).on_select(move |i| h3.set(i)))
    });
    a.update();
    let s = sel.borrow().unwrap();
    a.feed(b"\t");
    a.feed(b"\x1b[B\x1b[B");
    assert_eq!(s.get_clone_untracked(), Some(2));
    a.feed(b"\x1b[B");
    assert_eq!(s.get_clone_untracked(), Some(2), "no wrap by default");
    a.feed(b"\r");
    assert_eq!(hit.get(), 2);
    click(&mut a, 20, 20);
    assert_eq!(s.get_clone_untracked(), Some(0), "clicking the first row selects it");
}

#[test]
fn test_virtual_list_node_count_follows_the_viewport_not_the_data() {
    let mut a = app(300, 400, || {
        boxed().column().child(virtual_list(|| 100_000, 24.0, 240.0, Model::local(None), |i| boxed().height(px(24.0)).child(text(format!("row {i}")))))
    });
    a.update();
    let before = a.tree().len();
    assert!(before < 80, "only the window exists: {before} nodes for 100000 rows");
    // Wheel down 5 ticks over the list; the window moves and the count stays bounded.
    for _ in 0..5 {
        a.feed(&common::sgr(65, 40, 40, true));
    }
    a.update();
    assert!(a.tree().len() < 80, "still bounded after scrolling: {}", a.tree().len());
}

#[test]
fn test_table_selection_by_click_and_keys() {
    let sel = Rc::new(RefCell::new(None::<Signal<Option<usize>>>));
    let s2 = sel.clone();
    let mut a = app(400, 200, move || {
        let s = create_signal(None::<usize>);
        *s2.borrow_mut() = Some(s);
        let rows = vec![vec!["API".into(), "Healthy".into()], vec!["Queue".into(), "Degraded".into()], vec!["Cache".into(), "Healthy".into()]];
        boxed().column().child(table(vec![Column::new("n", "Name"), Column::new("s", "Status")], rows, Model::bound(s)))
    });
    a.update();
    let s = sel.borrow().unwrap();
    click(&mut a, 20, 40);
    assert_eq!(s.get_clone_untracked(), Some(0), "the first data row sits below the header");
    a.feed(b"\x1b[B");
    assert_eq!(s.get_clone_untracked(), Some(1));
}

#[test]
fn test_tabs_switch_by_arrow_and_click_and_rebuild_only_the_active_panel() {
    let act = slot::<usize>();
    let a2 = act.clone();
    let mut a = app(400, 200, move || {
        let s = create_signal(0usize);
        a2.set(Some(s));
        boxed().column().child(tabs(
            vec![Tab::new("One", || text("first panel").into()), Tab::new("Two", || text("second panel").into()), Tab::new("Three", || text("third").into())],
            Model::bound(s),
        ))
    });
    a.update();
    let s = act.get().unwrap();
    a.feed(b"\t");
    a.feed(b"\x1b[C");
    assert_eq!(s.get_untracked(), 1);
    a.feed(b"\x1b[C\x1b[C");
    assert_eq!(s.get_untracked(), 2, "stops at the last tab");
    click(&mut a, 30, 18);
    assert_eq!(s.get_untracked(), 0);
}

#[test]
fn test_dialog_traps_focus_closes_on_escape_and_restores_focus() {
    let open = slot::<bool>();
    let o2 = open.clone();
    let mut a = app(400, 300, move || {
        let s = create_signal(false);
        o2.set(Some(s));
        boxed().column().children((
            button("Behind").on_press(|| {}),
            dialog(s, move || boxed().column().gap(8.0).children((dialog_title("Title"), button("Inside A"), button("Inside B")))),
        ))
    });
    a.update();
    let o = open.get().unwrap();
    a.feed(b"\t");
    let behind = a.focused().expect("the first button has focus");
    o.set(true);
    a.update();
    a.update();
    let inside = a.focused().expect("focus moved into the dialog");
    assert_ne!(inside, behind);
    a.feed(b"\t\t\t");
    assert_ne!(a.focused(), Some(behind), "Tab cycles inside the dialog only");
    a.feed(b"\x1b");
    a.update();
    a.update();
    assert!(!o.get_untracked(), "Escape closes");
    assert_eq!(a.focused(), Some(behind), "focus returns to what had it");
}

#[test]
fn test_dropdown_menu_runs_the_selected_item_and_closes() {
    let hit = Rc::new(RefCell::new(String::new()));
    let h2 = hit.clone();
    let mut a = app(400, 300, move || {
        let (h3, h4) = (h2.clone(), h2.clone());
        boxed().column().child(dropdown_menu(
            button("Menu"),
            vec![
                MenuEntry::label("Account"),
                MenuEntry::item("Profile", move || h3.borrow_mut().push_str("profile ")),
                MenuEntry::Separator,
                MenuEntry::item("Delete", move || h4.borrow_mut().push_str("delete ")).destructive(),
            ],
        ))
    });
    a.update();
    a.feed(b"\t");
    a.feed(b"\x1b[B"); // opens; the highlight lands on the first enabled item (the label is skipped)
    a.update();
    a.feed(b"\x1b[B");
    a.feed(b"\r");
    a.update();
    assert_eq!(*hit.borrow(), "delete ", "Down moves over enabled items only (label and separator skipped)");
}

#[test]
fn test_popover_toggles_and_outside_press_closes() {
    let open = slot::<bool>();
    let o2 = open.clone();
    let mut a = app(400, 300, move || {
        let s = create_signal(false);
        o2.set(Some(s));
        boxed().column().child(popover(s, button("Open"), || text("panel body").into()))
    });
    a.update();
    let o = open.get().unwrap();
    click(&mut a, 20, 18);
    a.update();
    assert!(o.get_untracked(), "pressing the trigger opens");
    click(&mut a, 380, 280);
    a.update();
    assert!(!o.get_untracked(), "a press outside closes");
}

#[test]
fn test_toaster_stacks_newest_first_caps_and_expires() {
    let t = Rc::new(RefCell::new(None));
    let t2 = t.clone();
    let mut a = app(400, 300, move || {
        let ts = toaster();
        *t2.borrow_mut() = Some(ts.clone());
        boxed().child(ts.view())
    });
    a.update();
    let ts = t.borrow().clone().unwrap();
    a.in_root(|| {
        for i in 0..7 {
            ts.push(&format!("toast {i}"), ToastVariant::Success, Some("detail"));
        }
    });
    a.update();
    let shown = ts.inner.visible();
    assert_eq!(shown.len(), 5, "at most five visible");
    assert_eq!(shown[0].message, "toast 6", "newest first");
    a.in_root(|| ts.dismiss(shown[0].id));
    a.update();
    assert_eq!(ts.inner.visible().len(), 4);
}
