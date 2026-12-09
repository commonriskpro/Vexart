//! Focus, keyboard delivery, wheel scrolling, paste and the two widgets, driven by synthetic
//! input bytes against a laid-out (GPU-less) app.

mod common;

use common::*;
use std::cell::RefCell;
use std::rc::Rc;
use vexart_rs::events::{EventKind, Key};
use vexart_rs::reactive::{create_signal, Signal};
use vexart_rs::tree::{FLAG_ACTIVE, FLAG_FOCUS};
use vexart_rs::{boxed, button, px, rgba, text, text_input, App, El, NodeId};

fn focusable(label: &str) -> El {
    boxed().width(80.0).height(30.0).focusable().focus_border(rgba(0x60a5faff)).child(text(label.to_owned()))
}

fn three() -> App {
    app(300, 200, || boxed().column().width(px(300.0)).height(px(200.0)).children((focusable("a"), focusable("b"), focusable("c"))))
}

fn kids(a: &App) -> Vec<NodeId> {
    a.tree().children(scene_root(a)).collect()
}

#[test]
fn test_tab_walks_focusable_nodes_in_tree_order_and_wraps() {
    let mut a = three();
    a.build_only();
    let k = kids(&a);
    assert_eq!(a.focused(), None);
    a.feed(b"\t");
    assert_eq!(a.focused(), Some(k[0]));
    a.feed(b"\t\t");
    assert_eq!(a.focused(), Some(k[2]));
    a.feed(b"\t");
    assert_eq!(a.focused(), Some(k[0]), "wraps");
    a.feed(b"\x1b[Z");
    assert_eq!(a.focused(), Some(k[2]), "Shift+Tab goes back and wraps");
    assert!(a.tree().node(k[2]).unwrap().flags & FLAG_FOCUS != 0);
    assert!(a.tree().node(k[0]).unwrap().flags & FLAG_FOCUS == 0);
    a.feed(b"\x1b");
    assert_eq!(a.focused(), None, "Escape blurs");
    assert!(a.tree().node(k[2]).unwrap().flags & FLAG_FOCUS == 0);
}

#[test]
fn test_clicking_focuses_the_nearest_focusable_and_clicking_away_blurs() {
    let mut a = three();
    a.build_only();
    let k = kids(&a);
    click(&mut a, 10, 40); // second box (y 30..60)
    assert_eq!(a.focused(), Some(k[1]));
    click(&mut a, 250, 150); // empty space
    assert_eq!(a.focused(), None);
    // Clicking the text inside a focusable node focuses the node.
    click(&mut a, 3, 5);
    assert_eq!(a.focused(), Some(k[0]));
}

#[test]
fn test_focus_and_blur_handlers_and_paint_state() {
    let log = Rc::new(RefCell::new(Vec::<&'static str>::new()));
    let (l1, l2) = (log.clone(), log.clone());
    let mut a = app(200, 100, move || {
        boxed().width(px(200.0)).height(px(100.0)).children((
            boxed().width(50.0).height(30.0).focusable().bg(rgba(0x111111ff)).focus_bg(rgba(0x333333ff)).on_focus(move |_| l1.borrow_mut().push("focus")).on_blur(move |_| l2.borrow_mut().push("blur")),
            boxed().width(50.0).height(30.0).focusable(),
        ))
    });
    a.build_only();
    let k = kids(&a);
    a.feed(b"\t");
    assert_eq!(*log.borrow(), vec!["focus"]);
    assert!(a.tree().needs_paint(), "a focus background is a paint change");
    a.build_only();
    assert_eq!(a.tree().node(k[0]).unwrap().eff_bg(), rgba(0x333333ff));
    a.feed(b"\t");
    assert_eq!(*log.borrow(), vec!["focus", "blur"]);
    assert_eq!(a.tree().node(k[0]).unwrap().eff_bg(), rgba(0x111111ff));
    // A focus change on a node with no focus styling does not dirty the frame.
    a.feed(b"\t");
    a.feed(b"\t");
    assert_eq!(a.focused(), Some(k[1]));
    a.build_only();
    a.feed(b"\x1b");
    assert_eq!(a.focused(), None);
    assert!(!a.tree().needs_paint(), "k[1] has no focus paint: nothing to redraw");
}

#[test]
fn test_keys_go_to_the_focused_node_and_bubble() {
    let log = Rc::new(RefCell::new(Vec::<String>::new()));
    let (l1, l2) = (log.clone(), log.clone());
    let mut a = app(200, 100, move || {
        boxed()
            .width(px(200.0))
            .height(px(100.0))
            .on_key(move |e| {
                if let EventKind::Key(k) = e.kind {
                    l1.borrow_mut().push(format!("outer {:?}", k.key));
                }
            })
            .child(boxed().width(50.0).height(30.0).focusable().on_key(move |e| {
                if let EventKind::Key(k) = e.kind {
                    l2.borrow_mut().push(format!("inner {:?}", k.key));
                    if k.key == Key::Char('x') {
                        e.stop_propagation();
                    }
                }
            }))
    });
    a.build_only();
    a.feed(b"q"); // nothing focused: delivered to the scene root
    a.feed(b"\t");
    a.feed(b"y");
    a.feed(b"x");
    assert_eq!(*log.borrow(), vec!["outer Char('q')", "outer Tab", "inner Char('y')", "outer Char('y')", "inner Char('x')"]);
}

#[test]
fn test_enter_and_space_press_the_focused_node_and_prevent_default_stops_defaults() {
    let n = Rc::new(RefCell::new(0));
    let n2 = n.clone();
    let mut a = app(200, 100, move || {
        boxed().width(px(200.0)).height(px(100.0)).children((button("Go", move || *n2.borrow_mut() += 1), boxed().width(10.0).height(10.0).focusable().on_key(|e| e.prevent_default())))
    });
    a.build_only();
    a.feed(b"\t");
    a.feed(b"\r");
    a.feed(b" ");
    assert_eq!(*n.borrow(), 2);
    a.feed(b"\t"); // onto the second node
    a.feed(b"\t"); // its handler prevents the default Tab
    assert_eq!(a.focused(), Some(kids(&a)[1]));
}

#[test]
fn test_ctrl_c_requests_quit_unless_handled() {
    let mut a = three();
    a.build_only();
    assert!(!a.quit_requested());
    a.feed(b"\x03");
    assert!(a.quit_requested());
}

#[test]
fn test_wheel_scrolls_the_container_under_the_pointer_and_bubbles_out() {
    let mut a = app(300, 300, || {
        boxed().column().width(px(300.0)).height(px(300.0)).scroll_y().children((
            boxed().height(100.0).stretch().bg(rgba(0x222222ff)),
            boxed().column().height(100.0).scroll_y().children((0..10).map(|_| boxed().height(30.0).stretch()).collect::<Vec<_>>()),
            boxed().height(400.0).stretch().bg(rgba(0x333333ff)),
        ))
    });
    a.build_only();
    let outer = scene_root(&a);
    let inner = kids(&a)[1];
    // Wheel over the inner list scrolls it (3 ticks * 16px = 48, max 200).
    a.feed(&sgr(65, 10, 150, true));
    a.feed(&sgr(65, 10, 150, true));
    a.feed(&sgr(65, 10, 150, true));
    assert_eq!(a.tree().scroll_offset(inner), [0.0, 48.0]);
    assert_eq!(a.tree().scroll_offset(outer), [0.0, 0.0]);
    // At its end the inner list passes the wheel to the outer container.
    for _ in 0..14 {
        a.feed(&sgr(65, 10, 150, true));
    }
    assert_eq!(a.tree().scroll_offset(inner), [0.0, 200.0]);
    assert!(a.tree().scroll_offset(outer)[1] > 0.0, "the surplus scrolls the ancestor");
    // Wheel up with the pointer over the first (non-scrolling) child scrolls the outer one back.
    let o = a.tree().scroll_offset(outer)[1];
    a.build_only();
    a.feed(&sgr(64, 10, 20, true));
    assert!(a.tree().scroll_offset(outer)[1] < o);
    // Shift + wheel is horizontal; a vertical-only container does not move.
    let before = a.tree().scroll_offset(outer);
    a.feed(&sgr(65 + 4, 10, 20, true));
    assert_eq!(a.tree().scroll_offset(outer), before);
}

#[test]
fn test_wheel_handler_can_prevent_the_default_scroll() {
    let seen = Rc::new(RefCell::new(Vec::<(f32, f32)>::new()));
    let s2 = seen.clone();
    let mut a = app(200, 100, move || {
        boxed().column().width(px(200.0)).height(px(100.0)).scroll_y().on_scroll(move |e| {
            if let EventKind::Scroll { dx, dy } = e.kind {
                s2.borrow_mut().push((dx, dy));
                e.prevent_default();
            }
        }).children((0..10).map(|_| boxed().height(30.0)).collect::<Vec<_>>())
    });
    a.build_only();
    a.feed(&sgr(65, 10, 10, true));
    assert_eq!(*seen.borrow(), vec![(0.0, 16.0)]);
    assert_eq!(a.tree().scroll_offset(scene_root(&a)), [0.0, 0.0]);
}

#[test]
fn test_arrow_and_page_keys_scroll_the_focused_lists_container() {
    let mut a = app(200, 100, || {
        boxed().column().width(px(200.0)).height(px(100.0)).scroll_y().children((
            boxed().height(30.0).stretch().focusable(),
            boxed().height(500.0).stretch(),
        ))
    });
    a.build_only();
    let list = scene_root(&a);
    a.feed(b"\t");
    a.feed(b"\x1b[B");
    assert_eq!(a.tree().scroll_offset(list), [0.0, 16.0]);
    a.feed(b"\x1b[6~");
    assert!(a.tree().scroll_offset(list)[1] > 90.0, "a page");
    a.feed(b"\x1b[F");
    assert_eq!(a.tree().scroll_offset(list)[1], 430.0, "End: content 530 - viewport 100");
    a.feed(b"\x1b[H");
    assert_eq!(a.tree().scroll_offset(list)[1], 0.0);
}

#[test]
fn test_focusing_an_offscreen_node_scrolls_it_into_view() {
    let mut a = app(200, 100, || {
        boxed().column().width(px(200.0)).height(px(100.0)).scroll_y().children((0..10).map(|_| boxed().height(40.0).stretch().focusable()).collect::<Vec<_>>())
    });
    a.build_only();
    let list = scene_root(&a);
    for _ in 0..4 {
        a.feed(b"\t");
    }
    // Fourth box spans y 120..160 in a 100px viewport.
    assert_eq!(a.tree().scroll_offset(list), [0.0, 60.0]);
}

#[test]
fn test_idle_pointer_motion_does_not_dirty_the_frame() {
    let mut a = three();
    a.build_only();
    assert!(!a.tree().needs_paint());
    a.feed(&sgr(35, 250, 150, true));
    a.feed(&sgr(35, 251, 151, true));
    a.feed(&sgr(35, 20, 10, true)); // over a focusable box with no hover paint
    assert!(!a.tree().needs_paint(), "no handler or hover paint: nothing to redraw");
    assert!(a.frame().map(|f| f.is_none()).unwrap_or(true));
}

#[test]
fn test_button_press_hover_and_active_states() {
    let n = Rc::new(RefCell::new(0));
    let n2 = n.clone();
    let mut a = app(300, 100, move || boxed().width(px(300.0)).height(px(100.0)).child(button("Press me", move || *n2.borrow_mut() += 1)));
    a.build_only();
    let b = kids(&a)[0];
    let base = a.tree().node(b).unwrap().style.bg;
    a.feed(&sgr(35, 10, 10, true));
    a.build_only();
    assert_ne!(a.tree().node(b).unwrap().eff_bg(), base, "hover colour");
    a.feed(&sgr(0, 10, 10, true));
    assert!(a.tree().node(b).unwrap().flags & FLAG_ACTIVE != 0);
    a.feed(&sgr(0, 10, 10, false));
    assert!(a.tree().node(b).unwrap().flags & FLAG_ACTIVE == 0);
    assert_eq!(*n.borrow(), 1);
    // Release away from the button: no click.
    a.feed(&sgr(0, 10, 10, true));
    a.feed(&sgr(0, 250, 90, false));
    assert_eq!(*n.borrow(), 1);
}

#[test]
fn test_text_input_edits_with_cursor_movement() {
    let mut sig = None::<Signal<String>>;
    let mut a = app(300, 100, || {
        let value = create_signal(String::new());
        sig = Some(value);
        boxed().width(px(300.0)).height(px(100.0)).child(text_input(value, "type here"))
    });
    let value = sig.unwrap();
    a.build_only();
    let get = |a: &App| a.in_root(|| value.get_clone_untracked());
    a.feed(b"\t");
    a.feed(b"hello");
    assert_eq!(get(&a), "hello");
    a.feed(b"\x1b[D\x1b[D"); // left, left
    a.feed(b"XY");
    assert_eq!(get(&a), "helXYlo");
    a.feed(b"\x7f"); // backspace removes Y
    assert_eq!(get(&a), "helXlo");
    a.feed(b"\x1b[3~"); // delete removes l
    assert_eq!(get(&a), "helXo");
    a.feed(b"\x1b[H");
    a.feed(b"> ");
    assert_eq!(get(&a), "> helXo");
    a.feed(b"\x1b[F");
    a.feed("é!".as_bytes());
    assert_eq!(get(&a), "> helXoé!");
    a.feed(b"\x7f\x7f\x7f");
    assert_eq!(get(&a), "> helX");
    // Ctrl+U deletes to the start, Ctrl+A / Ctrl+E move.
    a.feed(b"\x01");
    a.feed(b"\x1b[C");
    a.feed(b"\x0b"); // Ctrl+K: delete to end from after '>'
    assert_eq!(get(&a), ">");
    a.feed(b"\x15");
    assert_eq!(get(&a), "");
    // Editing keys at the edges are consumed; Enter and Tab are not (they bubble / move focus).
    a.feed(b"\x7f\x1b[D\x1b[3~");
    assert_eq!(get(&a), "");
    // Paste inserts at the cursor and drops control characters.
    a.feed(b"ab\x1b[D");
    a.feed(b"\x1b[200~12\n34\x1b[201~");
    assert_eq!(get(&a), "a1234b");
    a.feed(b"Z");
    assert_eq!(get(&a), "a1234Zb");
}

#[test]
fn test_text_input_shows_a_caret_only_when_focused_and_a_placeholder_when_empty() {
    let mut sig = None::<Signal<String>>;
    let mut a = app(300, 100, || {
        let value = create_signal(String::new());
        sig = Some(value);
        boxed().width(px(300.0)).height(px(100.0)).child(text_input(value, "type here"))
    });
    let value = sig.unwrap();
    a.build_only();
    let field = kids(&a)[0];
    let parts: Vec<NodeId> = a.tree().children(field).collect();
    let (before, caret, after, placeholder) = (parts[0], parts[1], parts[2], parts[3]);
    let caret_bg = |a: &App| a.tree().node(caret).unwrap().style.bg;
    assert!(!caret_bg(&a).is_visible());
    assert!(!a.tree().node(placeholder).unwrap().style.hidden, "placeholder while empty");
    a.feed(b"\t");
    a.build_only();
    assert!(caret_bg(&a).is_visible(), "caret while focused");
    a.feed(b"ab");
    a.build_only();
    assert!(a.tree().node(placeholder).unwrap().style.hidden);
    assert_eq!(a.tree().node(before).unwrap().text, "ab");
    assert_eq!(a.tree().node(after).unwrap().text, "");
    // The caret sits right after the text before the cursor: layout positions it.
    let (rb, rc) = (a.tree().rect(before).unwrap(), a.tree().rect(caret).unwrap());
    assert_eq!(rc[0], rb[0] + rb[2]);
    a.in_root(|| value.set(String::new()));
    a.build_only();
    assert!(!a.tree().node(placeholder).unwrap().style.hidden || a.tree().node(before).unwrap().text.is_empty());
    a.feed(b"\x1b");
    a.build_only();
    assert!(!caret_bg(&a).is_visible(), "caret hidden after blur");
}

#[test]
fn test_stale_focus_and_hover_are_dropped_when_nodes_go_away() {
    let flag = Rc::new(RefCell::new(None::<Signal<bool>>));
    let f2 = flag.clone();
    let mut a = app(200, 100, move || {
        let on = create_signal(true);
        *f2.borrow_mut() = Some(on);
        boxed().width(px(200.0)).height(px(100.0)).child(vexart_rs::show(move || on.get(), || boxed().width(50.0).height(30.0).focusable().hover_bg(rgba(0x444444ff))))
    });
    a.build_only();
    a.feed(b"\t");
    assert!(a.focused().is_some());
    a.feed(&sgr(35, 10, 10, true));
    assert!(a.hovered().is_some());
    let on = flag.borrow().unwrap();
    a.in_root(|| on.set(false));
    a.build_only();
    assert_eq!(a.focused(), None);
    assert!(a.hovered().is_none_or(|h| h == a.frame_root() || a.tree().node(h).is_some()));
}

#[test]
fn test_synthetic_resize_input_is_reported() {
    let mut a = three();
    a.dispatch_input(vexart_rs::Input::Resize);
    assert!(a.take_resize_request());
    assert!(!a.take_resize_request());
}

#[test]
fn test_focus_scope_traps_tab_and_clicks_and_restores_on_pop() {
    let mut a = app(200, 100, || {
        boxed().row().children((
            boxed().width(px(40.0)).height(px(40.0)).focusable(),
            boxed().column().width(px(80.0)).children((boxed().height(px(20.0)).focusable(), boxed().height(px(20.0)).focusable())),
        ))
    });
    a.build_only();
    let root = scene_root(&a);
    let outside = kids(&a)[0];
    let dialog = kids(&a)[1];
    let inner: Vec<_> = a.tree().children(dialog).collect();
    a.feed(b"\t");
    assert_eq!(a.focused(), Some(outside));
    a.push_focus_scope(dialog);
    assert_eq!(a.focused(), Some(inner[0]), "focus moves into the scope");
    a.feed(b"\t");
    a.feed(b"\t");
    assert_eq!(a.focused(), Some(inner[0]), "Tab wraps inside the scope");
    // A click outside the scope does not take focus.
    a.feed(&sgr(0, 10, 10, true));
    a.feed(&sgr(0, 10, 10, false));
    assert_eq!(a.focused(), Some(inner[0]));
    a.pop_focus_scope();
    assert_eq!(a.focused(), Some(outside), "the previous focus comes back");
    let _ = root;
}

#[test]
fn test_wheel_tick_is_one_cell_and_the_per_frame_cap_limits_a_burst() {
    use vexart_core::{Gpu, TransportMode};
    use vexart_rs::{App, AppConfig, Presentation};
    let mut a = App::new(
        AppConfig { width: 200, height: 100, gpu: Gpu::Lazy, transport: TransportMode::Direct, presentation: Presentation::Discard, scroll_speed: Some(2.0), ..AppConfig::default() },
        || boxed().column().width(px(200.0)).height(px(100.0)).scroll_y().children((0..20).map(|_| boxed().height(30.0).shrink(0.0).stretch()).collect::<Vec<_>>()),
    )
    .expect("lazy");
    a.update();
    for _ in 0..14 {
        a.feed(&sgr(65, 10, 10, true));
    }
    assert_eq!(a.tree().scroll_offset(scene_root(&a))[1], 32.0, "two lines of 16 px in one frame");
    a.update();
    a.feed(&sgr(65, 10, 10, true));
    assert_eq!(a.tree().scroll_offset(scene_root(&a))[1], 48.0, "the next frame moves again");
}

#[test]
fn test_scroll_speed_scales_the_wheel_tick_of_that_container_only() {
    let list = |speed: f32| boxed().column().height(100.0).scroll_y().scroll_speed(speed).children((0..10).map(|_| boxed().height(30.0).stretch()).collect::<Vec<_>>());
    let mut a = app(300, 300, move || boxed().column().width(px(300.0)).height(px(300.0)).children((list(3.0), list(1.0))));
    a.build_only();
    let (fast, normal) = (kids(&a)[0], kids(&a)[1]);
    a.feed(&sgr(65, 10, 50, true));
    a.feed(&sgr(65, 10, 150, true));
    let (f, n) = (a.tree().scroll_offset(fast)[1], a.tree().scroll_offset(normal)[1]);
    assert!(n > 0.0 && (f - 3.0 * n).abs() < 0.01, "3x container moved {f}, default one {n}");
}
