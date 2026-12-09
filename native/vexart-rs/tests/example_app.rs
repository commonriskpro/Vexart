//! The `app` example's view, driven headlessly: navigation by clicking the sidebar, the form's
//! validation, the virtual-list table with its detail route and the settings theme switch.

mod common;
#[path = "../examples/app_view/mod.rs"]
mod app_view;

use common::*;
use std::cell::RefCell;
use std::rc::Rc;
use vexart_rs::framework::Router;
use vexart_rs::theme::{self, Theme};
use vexart_rs::{App, NodeId};

fn all_text(app: &App) -> Vec<(String, [f32; 4])> {
    fn walk(app: &App, id: NodeId, out: &mut Vec<(String, [f32; 4])>) {
        let n = app.tree().node(id).unwrap();
        if !n.text.is_empty() {
            out.push((n.text.clone(), app.tree().abs_rect(id).unwrap_or([0.0; 4])));
        }
        for c in app.tree().children(id) {
            walk(app, c, out);
        }
    }
    let mut out = Vec::new();
    walk(app, app.frame_root(), &mut out);
    out
}

fn start(rows: usize) -> (App, Router) {
    let slot: Rc<RefCell<Option<Router>>> = Rc::default();
    let s2 = slot.clone();
    let mut app = app(1000, 600, move || {
        let (el, r) = app_view::view(rows);
        *s2.borrow_mut() = Some(r);
        el
    });
    app.build_only();
    let r = slot.borrow().clone().unwrap();
    (app, r)
}

fn click_text(app: &mut App, label: &str) {
    let (_, r) = all_text(app).into_iter().find(|(t, _)| t == label).unwrap_or_else(|| panic!("no text {label}"));
    click(app, (r[0] + r[2] / 2.0) as u32, (r[1] + r[3] / 2.0) as u32);
    app.frame().unwrap();
}

fn has(app: &App, label: &str) -> bool {
    all_text(app).iter().any(|(t, _)| t == label)
}

#[test]
fn test_sidebar_navigation_by_click() {
    let (mut app, r) = start(100);
    assert!(has(&app, "Welcome"));
    click_text(&mut app, "Data table");
    assert_eq!(r.path_untracked(), "/data");
    assert!(has(&app, "Data") && has(&app, "Record 0"));
    click_text(&mut app, "Settings");
    assert_eq!(r.path_untracked(), "/settings");
    assert!(!has(&app, "Record 0"), "the data page was torn down");
    assert!(has(&app, "Vexart app"), "the sidebar layout persisted");
}

#[test]
fn test_virtual_list_row_opens_the_detail_route_and_back_returns() {
    let (mut app, r) = start(10_000);
    click_text(&mut app, "Data table");
    let nodes = app.tree().len();
    assert!(nodes < 200, "only the visible window of 10k rows exists ({nodes} nodes)");
    click_text(&mut app, "Record 3");
    assert_eq!(r.path_untracked(), "/data/3");
    assert!(has(&app, "Record 3") && has(&app, "Back"));
    click_text(&mut app, "Back");
    assert_eq!(r.path_untracked(), "/data");
}

#[test]
fn test_form_validates_and_submits() {
    let (mut app, r) = start(10);
    app.in_root(|| r.push("/form"));
    app.frame().unwrap();
    // Focus moved into the first field; submit empty: both errors show.
    click_text(&mut app, "Save");
    assert!(has(&app, "Name is required") && has(&app, "Enter a valid email"));
    app.feed(b"\t"); // focus is on Save; go on to nothing special, then type into the name field
    click(&mut app, 400, 112);
    app.feed(b"Ada");
    click(&mut app, 400, 198);
    app.feed(b"ada@x.org");
    app.frame().unwrap();
    click_text(&mut app, "Save");
    assert!(has(&app, "Saved Ada <ada@x.org>"), "{:?}", all_text(&app).iter().map(|t| t.0.clone()).collect::<Vec<_>>());
}

#[test]
fn test_settings_switches_the_theme() {
    let (mut app, r) = start(10);
    app.in_root(|| r.push("/settings"));
    app.frame().unwrap();
    assert_eq!(app.in_root(theme::now), Theme::dark());
    click_text(&mut app, "Light");
    app.frame().unwrap();
    assert_eq!(app.in_root(theme::now), Theme::light());
}
