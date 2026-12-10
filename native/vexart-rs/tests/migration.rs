//! The migration examples (`examples/migration/*.rs`, the "after" side of the TypeScript guide)
//! compile and behave: each is included as a module and driven headlessly with real input.

mod common;
#[path = "../examples/migration/a_counter.rs"]
mod a_counter;
#[path = "../examples/migration/b_form.rs"]
mod b_form;
#[path = "../examples/migration/c_list.rs"]
mod c_list;
#[path = "../examples/migration/d_dialog_toast.rs"]
mod d_dialog_toast;
#[path = "../examples/migration/e_router.rs"]
mod e_router;
#[path = "../examples/migration/f_theme.rs"]
mod f_theme;
#[path = "../examples/migration/g_async.rs"]
mod g_async;
#[path = "../examples/migration/harness.rs"]
mod harness;

use common::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use vexart_core::Color;
use vexart_rs::theme::{self, Theme};
use vexart_rs::{tasks, App, NodeId};

fn texts(a: &App) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack: Vec<NodeId> = a.tree().root().into_iter().collect();
    while let Some(id) = stack.pop() {
        let t = &a.tree().node(id).unwrap().text;
        if !t.is_empty() {
            out.push(t.clone());
        }
        stack.extend(a.tree().children(id));
    }
    out
}

fn has(a: &App, needle: &str) -> bool {
    texts(a).iter().any(|t| t == needle)
}

/// Deliver finished background tasks and run a frame.
fn settle(a: &mut App) {
    assert!(a.in_root(|| tasks::wait_idle(3000)), "background work finished");
    a.update();
}

#[test]
fn test_a_counter_counts_button_presses() {
    let mut a = app(400, 300, a_counter::view);
    a.update();
    assert!(has(&a, "clicked 0 times"));
    click_text(&mut a, "Click me");
    a.update();
    click_text(&mut a, "Click me");
    a.update();
    assert!(has(&a, "clicked 2 times"), "{:?}", texts(&a));
}

#[test]
fn test_b_form_shows_the_error_then_the_submitted_result() {
    let mut a = app(400, 300, b_form::view);
    a.update();
    click_text(&mut a, "Save");
    a.update();
    assert!(has(&a, "Name is required"), "{:?}", texts(&a));
    assert!(!texts(&a).iter().any(|t| t.starts_with("Hello")));
    click_text(&mut a, "Your name");
    a.feed(b"Ada");
    a.update();
    a.feed(b"\r");
    a.update();
    assert!(has(&a, "Hello, Ada!"), "Enter in the input submits: {:?}", texts(&a));
    assert!(!has(&a, "Name is required"), "the error is cleared");
}

#[test]
fn test_b_form_save_button_submits_a_typed_value() {
    let mut a = app(400, 300, b_form::view);
    a.update();
    click_text(&mut a, "Your name");
    a.feed(b"Grace");
    a.update();
    click_text(&mut a, "Save");
    a.update();
    assert!(has(&a, "Hello, Grace!"), "{:?}", texts(&a));
}

#[test]
fn test_c_list_moves_with_arrows_and_opens_with_enter() {
    let mut a = app(400, 300, c_list::view);
    a.update();
    assert!(has(&a, "Highlighted: none"));
    a.feed(b"\t");
    a.feed(b"\x1b[B");
    a.feed(b"\x1b[B");
    a.update();
    assert!(has(&a, "Highlighted: Banana"), "{:?}", texts(&a));
    a.feed(b"\r");
    a.update();
    assert!(has(&a, "Opened: Banana"), "{:?}", texts(&a));
    // Past the visible rows: the selection keeps moving and the list scrolls.
    a.feed(b"\x1b[F");
    a.update();
    assert!(has(&a, "Highlighted: Honeydew"), "End goes to the last row: {:?}", texts(&a));
    a.feed(b"\x1b[A");
    a.update();
    assert!(has(&a, "Highlighted: Grape"));
}

#[test]
fn test_c_list_click_selects_and_opens() {
    let mut a = app(400, 300, c_list::view);
    a.update();
    click_text(&mut a, "Cherry");
    a.update();
    assert!(has(&a, "Highlighted: Cherry") && has(&a, "Opened: Cherry"), "{:?}", texts(&a));
}

#[test]
fn test_d_dialog_opens_closes_and_a_toast_appears() {
    let mut a = app(600, 400, d_dialog_toast::view);
    a.update();
    assert!(!has(&a, "Delete project"));
    click_text(&mut a, "Open dialog");
    a.update();
    assert!(has(&a, "Delete project") && has(&a, "This cannot be undone."), "{:?}", texts(&a));
    click_text(&mut a, "Close");
    a.update();
    assert!(!has(&a, "Delete project"), "closed: {:?}", texts(&a));
    assert!(!has(&a, "Saved"));
    click_text(&mut a, "Fire toast");
    a.update();
    assert!(has(&a, "Saved") && has(&a, "Your changes are stored"), "{:?}", texts(&a));
}

#[test]
fn test_d_escape_closes_the_dialog() {
    let mut a = app(600, 400, d_dialog_toast::view);
    a.update();
    click_text(&mut a, "Open dialog");
    a.update();
    a.feed(b"\x1b");
    a.update();
    assert!(!has(&a, "Delete project"));
}

#[test]
fn test_e_router_navigates_shows_the_loader_then_the_data_and_goes_back() {
    let mut a = app(600, 400, e_router::view);
    a.update();
    assert!(has(&a, "Home"));
    click_text(&mut a, "Open user 7");
    a.update();
    assert!(has(&a, "Loading user 7..."), "the loading view shows while the loader runs: {:?}", texts(&a));
    settle(&mut a);
    assert!(has(&a, "User 7: Ada Lovelace"), "{:?}", texts(&a));
    assert!(!has(&a, "Home"));
    click_text(&mut a, "Back");
    a.update();
    assert!(has(&a, "Home"), "{:?}", texts(&a));
}

#[test]
fn test_e_router_loader_error_shows_the_error_view() {
    let mut a = app(600, 400, e_router::view);
    a.update();
    click_text(&mut a, "Open user 9");
    a.update();
    settle(&mut a);
    assert!(has(&a, "Failed: no user 9"), "{:?}", texts(&a));
}

#[test]
fn test_f_theme_switch_changes_the_card_colours() {
    fn backgrounds(a: &App) -> Vec<Color> {
        let mut out = Vec::new();
        let mut stack: Vec<NodeId> = a.tree().root().into_iter().collect();
        while let Some(id) = stack.pop() {
            out.push(a.tree().node(id).unwrap().style.bg);
            stack.extend(a.tree().children(id));
        }
        out
    }
    let mut a = app(400, 300, f_theme::view);
    a.update();
    let (dark, light) = (Theme::dark(), Theme::light());
    assert_ne!(dark.card, light.card);
    assert_eq!(a.in_root(|| theme::now().card), dark.card);
    assert!(backgrounds(&a).contains(&dark.card) && backgrounds(&a).contains(&dark.background));
    assert!(has(&a, "Dark theme"));
    click_text(&mut a, "Use light");
    a.update();
    assert_eq!(a.in_root(|| theme::now().card), light.card);
    assert!(has(&a, "Light theme") && has(&a, "Use dark"));
    let after = backgrounds(&a);
    assert!(after.contains(&light.card) && after.contains(&light.background), "the card and page repainted");
    assert!(!after.contains(&dark.card) && !after.contains(&dark.background), "no stale dark colour");
    click_text(&mut a, "Use dark");
    a.update();
    assert_eq!(a.in_root(|| theme::now().card), dark.card);
}

#[test]
fn test_g_async_loads_data() {
    let mut a = app(400, 300, g_async::view);
    a.update();
    assert!(has(&a, "Loading..."), "{:?}", texts(&a));
    settle(&mut a);
    assert!(has(&a, "Weather: 21 C, clear"), "{:?}", texts(&a));
    assert!(!has(&a, "Loading..."));
}

#[test]
fn test_g_async_error_then_retry_then_data() {
    let down = Arc::new(AtomicBool::new(true));
    let flag = down.clone();
    let mut a = app(400, 300, move || g_async::view_with(flag));
    a.update();
    assert!(has(&a, "Loading..."));
    settle(&mut a);
    assert!(has(&a, "Error: network down"), "{:?}", texts(&a));
    assert!(!has(&a, "Loading...") && !texts(&a).iter().any(|t| t.starts_with("Weather")));
    down.store(false, Ordering::SeqCst);
    click_text(&mut a, "Retry");
    a.update();
    assert!(has(&a, "Loading..."), "the retry loads again: {:?}", texts(&a));
    assert!(!has(&a, "Error: network down"));
    settle(&mut a);
    assert!(has(&a, "Weather: 21 C, clear"), "{:?}", texts(&a));
    assert!(!has(&a, "Retry"));
}

/// The helpers the guide tells a ported app to copy (`examples/migration/harness.rs`) work: find by text, click, type.
#[test]
fn test_guide_harness_finds_clicks_and_types() {
    let mut a = harness::app(400, 300, a_counter::view);
    a.update();
    assert!(harness::find_text(&a, "clicked 0 times").is_some());
    let button = harness::find_text(&a, "Click me").expect("the button label");
    harness::click(&mut a, button);
    assert!(harness::find_text(&a, "clicked 1 times").is_some());
    let mut b = harness::app(400, 300, b_form::view);
    b.update();
    harness::press(&mut b, b"\t");
    harness::press(&mut b, b"Ada\r");
    assert!(harness::find_text(&b, "Hello, Ada!").is_some(), "typing then Enter submits the form");
}

/// `docs/MIGRATING-FROM-TYPESCRIPT.md` embeds every example (and the harness) verbatim, so the guide cannot drift from the
/// code that is compiled and driven above.
#[test]
fn test_the_guide_embeds_the_examples_verbatim() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let guide = std::fs::read_to_string(dir.join("../../docs/MIGRATING-FROM-TYPESCRIPT.md")).expect("the migration guide");
    let mut files: Vec<_> = std::fs::read_dir(dir.join("examples/migration"))
        .expect("examples")
        .map(|e| e.expect("entry").file_name().into_string().expect("utf-8 name"))
        .filter(|n| n.ends_with(".rs"))
        .collect();
    files.sort();
    assert_eq!(files.len(), 8, "seven examples and the harness: {files:?}");
    for name in files {
        let code = std::fs::read_to_string(dir.join("examples/migration").join(&name)).expect("example");
        let block = format!("<!-- example:{name} -->\n````rust\n{code}````\n<!-- /example -->\n");
        assert!(guide.contains(&block), "the guide's copy of {name} differs from the file: regenerate the guide section");
    }
}
