//! App mounting (headless build, quit keys, theme preset, options) and the class mapper.

mod common;

use vexart_core::Gpu;
use vexart_rs::events::{Key, KeyEvent, Mods};
use vexart_rs::framework::class::{cache_len, clear_cache, diagnostics};
use vexart_rs::framework::mount::{build_app, key_matches, use_app, AppOptions, ThemePreset, Transport};
use vexart_rs::framework::terminal::{infer_caps, Transmission};
use vexart_rs::{boxed, text, Presentation};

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
    assert!(app.quit_requested(), "the configured quit key requests quit");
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

/// Partial emission requested by the options (the `force`-like case: no probe wait either) is
/// ignored inside tmux, as the TypeScript compositor's `fullFramesOnly` does; elsewhere it is on.
#[test]
fn test_partial_emission_stays_off_inside_tmux() {
    let mut opts = AppOptions::new("p");
    opts.partial_emission = Some(true);
    let build = |pairs: &'static [(&'static str, &'static str)]| {
        let env = move |k: &str| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| (*v).to_owned());
        build_app(&opts, infer_caps(&env), (64, 64), Presentation::Discard, Gpu::Lazy, |_| boxed()).expect("app")
    };
    let tmux = build(&[("TMUX", "/tmp/t,1,0"), ("TERM", "tmux-256color"), ("GHOSTTY_RESOURCES_DIR", "/x")]);
    assert!(!tmux.partial_emission(), "tmux frames stay whole");
    // TMUX inherited by a terminal started from a pane (TERM restored): not tmux.
    let plain = build(&[("TMUX", "/tmp/t,1,0"), ("TERM", "xterm-256color"), ("GHOSTTY_RESOURCES_DIR", "/x")]);
    assert!(plain.partial_emission());
    assert!(build(&[("GHOSTTY_RESOURCES_DIR", "/x")]).partial_emission());
}

#[test]
fn test_full_frames_only_overrides_a_forced_partial_emission() {
    use vexart_core::PartialEmit;
    let on = |full_frames_only| {
        let config = vexart_rs::AppConfig {
            width: 64,
            height: 64,
            presentation: Presentation::Discard,
            gpu: Gpu::Lazy,
            partial_emit: Some(PartialEmit { probe: false, ..PartialEmit::default() }),
            full_frames_only,
            ..vexart_rs::AppConfig::default()
        };
        vexart_rs::App::new(config, boxed).expect("app").partial_emission()
    };
    assert!(on(false));
    assert!(!on(true), "`force` does not reach past the gate");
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

/// `leading-*` named values are multiples of the font size (the TypeScript `lineHeight` took up to 4 as a
/// multiple), the numeric scale and brackets are pixels, and the order of `text-*` does not matter.
#[test]
fn test_class_leading_is_a_multiple_of_the_font_size() {
    let height = |classes: &'static str| {
        let mut app = common::app(400, 300, move || boxed().child(text("hi").class(classes)));
        app.build_only();
        let node = app.tree().children(common::scene_root(&app)).next().unwrap();
        app.tree().rect(node).unwrap()[3]
    };
    assert_eq!(height("text-[20px] leading-normal"), 30.0, "1.5 x 20");
    assert_eq!(height("leading-normal text-[20px]"), 30.0, "order does not matter");
    assert_eq!(height("text-[20px] leading-none"), 20.0);
    assert_eq!(height("text-[20px] leading-6"), 24.0, "numeric scale is pixels");
    assert_eq!(height("text-[20px] leading-[40px]"), 40.0, "bracket px");
    assert_eq!(height("text-[20px] leading-[2]"), 40.0, "bracket multiple");
}

/// `z-N` and the `shadow` scale (the theme's `SHADOW_*` sets) resolve; `shadow-none` clears them.
#[cfg(feature = "styled")]
#[test]
fn test_class_z_and_shadow_tokens() {
    use vexart_rs::theme::{SHADOW_LG, SHADOW_MD};
    let node = |classes: &'static str| {
        let mut app = common::app(400, 300, move || boxed().child(boxed().class(classes)));
        app.build_only();
        let id = app.tree().children(common::scene_root(&app)).next().unwrap();
        let n = app.tree().node(id).unwrap();
        (n.style.z, n.fx().shadows.iter().flatten().count(), n.fx().shadows[0])
    };
    let (z, count, first) = node("z-5 shadow-lg");
    assert_eq!((z, count), (5, SHADOW_LG.len()));
    assert_eq!(first, Some(SHADOW_LG[0]));
    assert_eq!(node("shadow").2, Some(SHADOW_MD[0]), "bare `shadow` is the md set");
    assert_eq!(node("shadow-lg shadow-none").1, 0, "later tokens override earlier ones");
    assert!(vexart_rs::framework::class::diagnostics("z-5 shadow-sm shadow-huge").iter().any(|d| d.token == "shadow-huge"));
}

/// The flex shorthands, `w-grow` and the wider border scale of the TypeScript resolver.
#[test]
fn test_class_flex_shorthands_grow_and_border_widths() {
    use vexart_rs::style::Dim;
    let node = |classes: &'static str| {
        let mut app = common::app(400, 300, move || boxed().child(boxed().class(classes)));
        app.build_only();
        let id = app.tree().children(common::scene_root(&app)).next().unwrap();
        let s = app.tree().node(id).unwrap().style;
        (s.grow, s.shrink, s.width, s.border.width)
    };
    assert_eq!((node("flex-none").0, node("flex-none").1), (0.0, Some(0.0)));
    assert_eq!((node("flex-auto").0, node("flex-auto").1), (1.0, Some(1.0)));
    assert_eq!((node("flex-initial").0, node("flex-initial").1), (0.0, Some(1.0)));
    assert_eq!(node("flex-1 grow-0").0, 0.0);
    assert_eq!(node("shrink").1, Some(1.0));
    assert_eq!(node("w-grow").2, Dim::Grow);
    assert_eq!((node("border-1").3, node("border-4").3, node("border-8").3), (1.0, 4.0, 8.0));
    assert!(vexart_rs::framework::class::diagnostics("border-3").iter().any(|d| d.token == "border-3"));
}

#[cfg(feature = "styled")]
#[test]
fn test_class_primary_hover_and_ring_subtle_tokens() {
    use vexart_rs::theme::{self, Theme};
    let mut app = common::app(400, 300, || boxed().child(boxed().class("bg-primary-hover border-ring-subtle")));
    app.build_only();
    let id = app.tree().children(common::scene_root(&app)).next().unwrap();
    let s = app.tree().node(id).unwrap().style;
    let t = app.in_root(theme::now);
    assert_eq!((s.bg, s.border.color), (t.primary_hover, t.ring_subtle));
    assert_ne!(Theme::dark().primary_hover, Theme::dark().primary, "the token is not just the base colour");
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
