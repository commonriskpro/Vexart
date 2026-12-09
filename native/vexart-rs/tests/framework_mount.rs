//! App mounting (headless build, quit keys, theme preset, options) and the class mapper.

mod common;

use vexart_core::Gpu;
use vexart_rs::events::{Key, KeyEvent, Mods};
use vexart_rs::framework::class::{cache_len, clear_cache, diagnostics};
use vexart_rs::framework::mount::{build_app, key_matches, use_app, AppOptions, ThemePreset, Transport};
use vexart_rs::framework::terminal::{infer_caps, Transmission};
use vexart_rs::{boxed, host, text, Presentation};

fn key(k: Key, ctrl: bool, shift: bool) -> KeyEvent {
    KeyEvent { key: k, mods: Mods { ctrl, shift, ..Mods::NONE } }
}

#[test]
fn test_key_specs() {
    assert!(key_matches("ctrl+c", &key(Key::Char('c'), true, false)));
    assert!(!key_matches("ctrl+c", &key(Key::Char('c'), false, false)));
    assert!(key_matches("q", &key(Key::Char('Q'), false, true)), "shift is part of a printable character");
    assert!(key_matches("escape", &key(Key::Escape, false, false)));
    assert!(key_matches("shift+tab", &key(Key::Tab, false, true)));
    assert!(!key_matches("tab", &key(Key::Tab, false, true)));
    assert!(key_matches("f5", &key(Key::F(5), false, false)));
}

fn headless(opts: &AppOptions, root: impl FnOnce(&vexart_rs::framework::AppContext) -> vexart_rs::El) -> vexart_rs::App {
    let env = |_: &str| None;
    build_app(opts, infer_caps(&env), (320, 200), Presentation::Discard, Gpu::Lazy, root).expect("app")
}

#[test]
fn test_build_app_provides_context_and_quit_keys() {
    let seen = std::rc::Rc::new(std::cell::RefCell::new(String::new()));
    let s2 = seen.clone();
    let opts = AppOptions::new("demo").quit(&["ctrl+q"]).transport(Transport::Direct);
    let mut app = headless(&opts, move |ctx| {
        *s2.borrow_mut() = format!("{}:{}", ctx.options.name, use_app().options.default_route);
        boxed().child(text("x")).focusable()
    });
    app.build_only();
    assert_eq!(*seen.borrow(), "demo:/");
    app.feed(b"\x11"); // ctrl+q
    app.frame().unwrap();
    assert!(host::quit_requested(), "the configured quit key requests quit");
}

#[cfg(feature = "styled")]
#[test]
fn test_theme_preset_applies_before_the_first_frame() {
    use vexart_rs::theme::{self, Theme};
    let opts = AppOptions::new("t").theme(ThemePreset::Light);
    let mut app = headless(&opts, |_| boxed());
    app.build_only();
    assert_eq!(app.in_root(theme::now), Theme::light());
}

#[test]
fn test_transport_follows_the_capabilities() {
    let env = |k: &str| (k == "TERM_PROGRAM").then(|| "ghostty".to_owned());
    assert_eq!(infer_caps(&env).transmission, Transmission::Shm);
}

#[test]
fn test_class_parses_once_and_resolves_the_scales() {
    clear_cache();
    let mut app = common::app(400, 300, || {
        boxed().class("flex-col p-4 gap-2 w-[120] h-10 rounded-lg bg-[#ff0000]").child(boxed().class("flex-1 bg-[#00ff00]").height(20.0)).child(text("hi").class("text-lg font-bold"))
    });
    app.build_only();
    let root = common::scene_root(&app);
    let r = app.tree().rect(root).unwrap();
    assert_eq!((r[2], r[3]), (120.0, 40.0));
    let kids: Vec<_> = app.tree().children(root).collect();
    assert_eq!(app.tree().rect(kids[0]).unwrap()[1], 16.0, "p-4 is 16 px");
    assert_eq!(cache_len(), 3, "three distinct strings parsed");
    let _ = boxed().class("flex-col p-4 gap-2 w-[120] h-10 rounded-lg bg-[#ff0000]");
    assert_eq!(cache_len(), 3, "the same string hits the cache");
    assert_eq!(diagnostics("p-4 frobnicate bg-nothing").iter().map(|d| d.token.as_str()).collect::<Vec<_>>(), vec!["frobnicate", "bg-nothing"]);
}

#[cfg(feature = "styled")]
#[test]
fn test_class_theme_tokens_follow_a_theme_switch() {
    use vexart_rs::theme::{self, Theme};
    let mut app = common::app(100, 100, || boxed().class("bg-card w-10 h-10"));
    app.build_only();
    let root = common::scene_root(&app);
    let bg = |app: &vexart_rs::App| app.tree().node(root).unwrap().style.bg;
    assert_eq!(bg(&app), Theme::dark().card);
    app.in_root(|| theme::set_theme(Theme::light()));
    app.build_only();
    assert_eq!(bg(&app), Theme::light().card, "bg-card repaints with the theme");
}
