//! Pointer text selection across wrapped lines and across text nodes, copied through OSC 52.

mod common;

use common::{app, scene_root, sgr};
use vexart_rs::style::*;
use vexart_rs::{boxed, text, App, NodeId};

fn drag(a: &mut App, from: (u32, u32), to: (u32, u32)) {
    a.feed(&sgr(0, from.0, from.1, true));
    a.feed(&sgr(32, (from.0 + to.0) / 2, (from.1 + to.1) / 2, true));
    a.feed(&sgr(32, to.0, to.1, true));
    a.feed(&sgr(0, to.0, to.1, false));
}

fn kids(a: &App) -> Vec<NodeId> {
    a.tree().children(common::scene_root(a)).collect()
}

fn osc52_text(sent: &str) -> String {
    // "\x1b]52;c;<base64>\x07"
    let b64 = sent.trim_start_matches("\x1b]52;c;").trim_end_matches('\x07');
    let table = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let (mut bits, mut n, mut out) = (0u32, 0, Vec::new());
    for c in b64.bytes().filter(|&c| c != b'=') {
        bits = (bits << 6) | table.iter().position(|&t| t == c).unwrap() as u32;
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((bits >> n) as u8);
            bits &= (1 << n) - 1;
        }
    }
    String::from_utf8(out).unwrap()
}

const LONG: &str = "alpha bravo charlie delta echo foxtrot golf hotel india juliet kilo lima";

#[test]
fn test_a_drag_across_wrapped_lines_selects_through_the_soft_wrap_and_highlights_each_line() {
    let mut a = app(300, 200, || boxed().column().width(px(110.0)).child(text(LONG).selectable()));
    a.frame().expect("frame");
    let t = kids(&a)[0];
    let r = a.tree().abs_rect(t).unwrap();
    assert!(r[3] >= 3.0 * 17.0, "the text wraps onto several lines: {r:?}");
    a.in_root(vexart_rs::host::take);
    // From the first line, left part, to the third line, middle.
    drag(&mut a, (r[0] as u32 + 4, r[1] as u32 + 8), (r[0] as u32 + 50, r[1] as u32 + 17 * 2 + 8));
    a.frame().expect("frame");
    let picked = a.selected_text();
    assert!(LONG.contains(&picked) && !picked.contains('\n'), "a soft wrap adds no newline: {picked:?}");
    assert!(picked.split(' ').count() >= 4, "it reaches across three lines: {picked:?}");
    assert_eq!(a.tree().selection_rects(t).len(), 3, "one highlight rectangle per wrapped line");
    let sent = String::from_utf8(a.in_root(vexart_rs::host::take)).unwrap();
    assert_eq!(osc52_text(&sent), picked, "OSC 52 carries the selection");
}

#[test]
fn test_a_drag_across_several_text_nodes_joins_rows_with_newlines() {
    let mut a = app(300, 200, || {
        boxed().column().width(px(260.0)).selectable().children((text("first line of text"), text("second line"), text("third line of text")))
    });
    a.frame().expect("frame");
    let k = kids(&a);
    let (r0, r2) = (a.tree().abs_rect(k[0]).unwrap(), a.tree().abs_rect(k[2]).unwrap());
    a.in_root(vexart_rs::host::take);
    drag(&mut a, (r0[0] as u32 + 40, r0[1] as u32 + 8), (r2[0] as u32 + 40, r2[1] as u32 + 8));
    let picked = a.selected_text();
    let parts: Vec<&str> = picked.split('\n').collect();
    assert_eq!(parts.len(), 3, "three rows: {picked:?}");
    assert!("first line of text".ends_with(parts[0]) && !parts[0].is_empty());
    assert_eq!(parts[1], "second line", "a node the range crosses is taken whole");
    assert!("third line of text".starts_with(parts[2]) && !parts[2].is_empty());
    a.frame().expect("frame");
    assert_eq!(a.tree().selection_rects(k[1]).len(), 1, "the middle node is highlighted whole");
    assert_eq!(osc52_text(&String::from_utf8(a.in_root(vexart_rs::host::take)).unwrap()), picked);
}

#[test]
fn test_nodes_side_by_side_on_one_row_join_without_a_newline_and_dragging_backwards_is_the_same() {
    let mut a = app(300, 100, || boxed().row().width(px(280.0)).selectable().children((text("name:"), text("value"))));
    a.frame().expect("frame");
    let k = kids(&a);
    let (r0, r1) = (a.tree().abs_rect(k[0]).unwrap(), a.tree().abs_rect(k[1]).unwrap());
    let (y, left, right) = (r0[1] as u32 + 8, r0[0] as u32 + 1, (r1[0] + r1[2]) as u32 + 20);
    drag(&mut a, (left, y), (right, y));
    let forward = a.selected_text();
    assert_eq!(forward, "name:value");
    a.in_root(vexart_rs::hooks::clear_selection);
    drag(&mut a, (right, y), (left, y));
    assert_eq!(a.selected_text(), forward, "the direction of the drag does not matter");
}

#[test]
fn test_dragging_below_the_text_selects_to_its_end_and_a_click_elsewhere_clears() {
    let mut a = app(300, 200, || boxed().column().width(px(200.0)).children((boxed().height(px(10.0)), boxed().selectable().child(text("hello world")), boxed().height(px(60.0)))));
    a.frame().expect("frame");
    let t = a.tree().children(kids(&a)[1]).next().unwrap();
    let r = a.tree().abs_rect(t).unwrap();
    drag(&mut a, (r[0] as u32 + 1, r[1] as u32 + 5), (r[0] as u32 + 5, 190));
    assert_eq!(a.selected_text(), "hello world", "a pointer below the last text selects to its end");
    common::click(&mut a, 250, 150);
    assert_eq!(a.selected_text(), "", "pressing outside clears the selection");
    let _ = scene_root(&a);
}

#[test]
fn test_programmatic_range_across_nodes_and_stale_selection_is_empty() {
    let mut a = app(300, 100, || boxed().column().children((text("one"), text("two"), text("three"))));
    a.frame().expect("frame");
    let k = kids(&a);
    use vexart_rs::hooks::{set_selection_range, TextPoint};
    a.in_root(|| set_selection_range(TextPoint { node: k[2], offset: 2 }, TextPoint { node: k[0], offset: 1 }));
    assert_eq!(a.selected_text(), "ne\ntwo\nth", "endpoints given in reverse order are normalised");
    a.tree_mut().remove(k[1]);
    a.frame().expect("frame");
    assert_eq!(a.selected_text(), "ne\nth", "a removed node drops out of the range");
}
