//! Switching the theme repaints every styled component: after `set_theme(light)` no node may
//! still carry a colour that is a dark-only token value. Walks every node's paint colours (fill,
//! border, text, hover/focus/active paints, rings, gradients, glow, shadows), including overlay
//! content (open dialog and popover, a toast).

mod common;

use common::app;
use std::rc::Rc;
use vexart_rs::headless::collections::{Column, Tab};
use vexart_rs::headless::inputs::{ComboOption, RadioOption, SelectOption};
use vexart_rs::headless::overlays::{MenuEntry, ToastVariant};
use vexart_rs::headless::Model;
use vexart_rs::reactive::create_signal;
use vexart_rs::style::*;
use vexart_rs::styled::*;
use vexart_rs::theme::{self, Theme};
use vexart_core::Color;
use vexart_rs::{boxed, App, El, NodeId};

macro_rules! els {
    ($($x:expr),* $(,)?) => { vec![$(El::from($x)),*] };
}

const MD: &str = "# Title\n\nSome **bold** and `code`.\n\n> a quote\n\n- one\n- two\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n---\n\n```rust\nfn x() {}\n```";
const DIFF: &str = "--- a/f\n+++ b/f\n@@ -1,2 +1,2 @@\n-old\n+new\n same";

fn scene() -> vexart_rs::El {
    let open = create_signal(true);
    let pop = create_signal(true);
    let t = toaster();
    t.push("Saved", ToastVariant::Success, None);
    let sel = Model::local(Some(0usize));
    let col = || boxed().column().gap(4.0);
    boxed()
        .column()
        .gap(8.0)
        .children(els![
            col().children(els![h1("h1"), h2("h2"), h3("h3"), h4("h4"), p("p"), lead("lead"), large("large"), small("small"), muted("muted")]),
            col().children(els![
                button("a"),
                button("b").variant(Variant::Secondary),
                button("c").variant(Variant::Outline),
                button("d").variant(Variant::Ghost),
                button("e").variant(Variant::Destructive),
                badge("x"),
                badge("y").variant(BadgeVariant::Secondary),
                badge("z").variant(BadgeVariant::Outline),
                badge("w").variant(BadgeVariant::Destructive),
                avatar("Ada Lovelace"),
                separator(),
                skeleton().width(px(40.0)).height(px(8.0)),
                progress(|| 40.0).max(100.0),
            ]),
            vexart_rs::styled::card().children((card_header((card_title("t"), card_description("d"))), card_content(p("c")), card_footer(button("f")))),
            col().children(els![
                checkbox(true).label("c"),
                switch(true).label("s"),
                radio_group("a", vec![RadioOption::new("a", "A"), RadioOption::new("b", "B")]),
                slider(30.0f32).range(0.0, 100.0),
                input("hi").placeholder("p"),
                textarea("ta"),
                select("a", vec![SelectOption::new("a", "A")]),
                combobox("a", vec![ComboOption::new("a", "A")]),
            ]),
            col().children(els![
                list(vec!["one".into(), "two".into()], sel.clone()),
                table(vec![Column::new("a", "A")], vec![vec!["1".into()], vec!["2".into()]], sel.clone()),
                tabs(vec![Tab::new("T1", || boxed().child(p("x"))), Tab::new("T2", boxed)], 0usize),
                virtual_list(|| 5, 20.0, 60.0, sel, |i| p(format!("{i}")).build()),
                scroll_view().size(px(80.0), px(40.0)).child(p("s")),
                code(|| "let x = 1;".to_owned()).line_numbers(true),
                markdown(|| MD.to_owned()),
                diff(DIFF),
                dropdown_menu(button("m").build(), vec![MenuEntry::label("l"), MenuEntry::item("i", || {}), MenuEntry::Separator]),
                tooltip(button("tt").build(), "tip"),
            ]),
            dialog(open, || boxed().child(dialog_title("T")).child(dialog_description("D")).child(dialog_footer(button("ok")))),
            popover(pop, button("p").build(), || boxed().child(p("pop"))),
            t.view(),
        ])
}

fn colours(app: &App) -> Vec<(String, Color)> {
    let mut out = Vec::new();
    let mut stack: Vec<NodeId> = app.tree().root().into_iter().collect();
    while let Some(id) = stack.pop() {
        let n = app.tree().node(id).unwrap();
        let r = app.tree().rect(id);
        let kind = format!("{:?}#{} {:?} {:?}", n.kind, id_index(id), n.text.chars().take(12).collect::<String>(), r);
        let mut add = |what: &str, c: Color| out.push((format!("{kind} {what}"), c));
        add("bg", n.style.bg);
        add("border", n.style.border.color);
        add("text", n.tstyle.color);
        if let Some(g) = n.style.gradient {
            add("gradient.from", g.from);
            add("gradient.to", g.to);
        }
        if let Some(g) = n.style.glow {
            add("glow", g.color);
        }
        n.style.shadows.iter().flatten().for_each(|s| add("shadow", s.color));
        if let Some(e) = n.ext() {
            for (i, s) in e.states.iter().enumerate() {
                let name = ["hover", "focus", "active"][i];
                [("bg", s.bg), ("border", s.border), ("text", s.text)].iter().for_each(|(w, c)| {
                    if let Some(c) = c {
                        add(&format!("{name}.{w}"), *c);
                    }
                });
                if let Some(r) = s.ring {
                    add(&format!("{name}.ring"), r.color);
                }
            }
        }
        stack.extend(app.tree().children(id));
    }
    out
}

fn id_index(id: NodeId) -> String {
    format!("{id:?}")
}

fn token_values(t: &Theme) -> Vec<(&'static str, Color)> {
    vec![
        ("background", t.background),
        ("foreground", t.foreground),
        ("card", t.card),
        ("card_foreground", t.card_foreground),
        ("popover", t.popover),
        ("popover_foreground", t.popover_foreground),
        ("primary", t.primary),
        ("primary_hover", t.primary_hover),
        ("primary_foreground", t.primary_foreground),
        ("secondary", t.secondary),
        ("secondary_foreground", t.secondary_foreground),
        ("muted", t.muted),
        ("muted_foreground", t.muted_foreground),
        ("accent", t.accent),
        ("accent_foreground", t.accent_foreground),
        ("destructive", t.destructive),
        ("border", t.border),
        ("input", t.input),
        ("ring", t.ring),
        ("ring_subtle", t.ring_subtle),
    ]
}

#[test]
fn test_every_styled_component_repaints_with_the_new_theme() {
    let mut a = app(900, 2400, scene);
    a.update();
    let dark = Theme::dark();
    let light = Theme::light();
    let light_values: Vec<Color> = token_values(&light).iter().map(|t| t.1).collect();
    // Tokens that only the dark theme has: finding one after the switch means a stale colour.
    // The gradient and glass-border tokens are fixed design constants in both frontends (not
    // theme tokens), so a colour that equals one of them by value is not a stale theme colour.
    let fixed = [
        theme::BORDER_GLASS_RIM,
        theme::BORDER_RIM_TOP,
        theme::BORDER_HAIRLINE,
        theme::GRADIENT_PRIMARY_BUTTON.from,
        theme::GRADIENT_PRIMARY_BUTTON.to,
        theme::GRADIENT_SECONDARY_BUTTON.from,
        theme::GRADIENT_SECONDARY_BUTTON.to,
        theme::GRADIENT_DESTRUCTIVE_BUTTON.from,
        theme::GRADIENT_DESTRUCTIVE_BUTTON.to,
        theme::GRADIENT_GLASS.from,
        theme::GRADIENT_GLASS.to,
    ];
    let dark_only: Vec<(&str, Color)> = token_values(&dark).into_iter().filter(|(_, c)| !light_values.contains(c) && !fixed.contains(c)).collect();
    assert!(dark_only.len() > 8);
    let before = colours(&a);
    assert!(before.iter().any(|(_, c)| dark_only.iter().any(|(_, d)| d == c)), "the dark scene uses dark tokens");
    a.in_root(|| theme::set_theme(light));
    a.update();
    let stale: Vec<String> = colours(&a)
        .into_iter()
        .filter_map(|(what, c)| dark_only.iter().find(|(_, d)| *d == c).map(|(name, _)| format!("{what} = dark.{name}")))
        .collect();
    assert!(stale.is_empty(), "colours still holding a dark-only token after the switch:\n{}\n{}", stale.join("\n"), a.debug_dump_tree());
    let _ = Rc::new(());
}
