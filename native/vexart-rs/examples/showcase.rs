//! The Void component showcase (counterpart of `examples/void-showcase.tsx`): six tabs built from
//! the styled components.
//!
//!   cargo run --release -p vexart-rs --example showcase                  # real terminal
//!   cargo run --release -p vexart-rs --example showcase -- --script DIR  # headless: PNG per tab
//!   cargo run --release -p vexart-rs --example showcase -- --bench       # frame times per tab
//!
//! Keys: Tab / Shift+Tab move focus, T toggles the theme, Q or Ctrl+C quits.

#[path = "common/png.rs"]
mod png_out;
use png_out::png;
#[path = "common/dump.rs"]
mod dump;
use std::rc::Rc;
use vexart_core::TransportMode;
use vexart_rs::headless::code::{Highlighter, Token};
use vexart_rs::headless::collections::{Column, Tab};
use vexart_rs::headless::inputs::{ComboOption, RadioOption, SelectOption};
use vexart_rs::headless::overlays::{MenuEntry, ToastVariant};
use vexart_rs::headless::Model;
use vexart_rs::reactive::{create_signal, Signal};
use vexart_rs::style::*;
use vexart_rs::styled::*;
use vexart_rs::term::TermOptions;
use vexart_rs::theme::{self, radius, space, tok, Theme};
use vexart_rs::{boxed, host, show, runtime, text, App, AppConfig, El, EventKind, Key, Placement, Presentation};

// Not under `cfg(test)`: tests/partial_emit.rs includes this file and a binary has one allocator.
#[cfg(all(feature = "count-alloc", not(test)))]
#[global_allocator]
static ALLOC: vexart_rs::alloc_count::Counting = vexart_rs::alloc_count::Counting;

fn allocs() -> u64 {
    #[cfg(feature = "count-alloc")]
    return vexart_rs::alloc_count::snapshot().0;
    #[cfg(not(feature = "count-alloc"))]
    0
}

const KEYWORDS: [&str; 11] = ["const", "function", "return", "type", "import", "export", "from", "async", "await", "let", "var"];
const TYPES: [&str; 5] = ["number", "string", "boolean", "any", "void"];

/// The showcase's own tiny highlighter (the same token classes and colours as the TS one).
fn highlighter() -> Highlighter {
    let tok = |s: &str, c: u32| Token { text: s.to_owned(), color: Some(rgba(c)) };
    Rc::new(move |src: &str, _lang| {
        src.split('\n')
            .map(|line| {
                let cs: Vec<char> = line.chars().collect();
                let mut out = Vec::new();
                let mut i = 0;
                let word = |c: char| c.is_alphanumeric() || c == '_';
                while i < cs.len() {
                    let c = cs[i];
                    let start = i;
                    let piece = if c == '"' || c == '\'' {
                        match cs[i + 1..].iter().position(|x| *x == c) {
                            Some(p) => {
                                i += p + 2;
                                Some(true)
                            }
                            None => None,
                        }
                    } else {
                        None
                    };
                    if piece.is_none() {
                        if c.is_alphabetic() || c == '_' || c == '$' {
                            i += 1;
                            while i < cs.len() && (word(cs[i]) || cs[i] == '$') {
                                i += 1;
                            }
                        } else if c.is_ascii_digit() {
                            while i < cs.len() && cs[i].is_ascii_digit() {
                                i += 1;
                            }
                        } else if c.is_whitespace() {
                            while i < cs.len() && cs[i].is_whitespace() {
                                i += 1;
                            }
                        } else {
                            i += 1;
                            while i < cs.len() && !word(cs[i]) && !cs[i].is_whitespace() {
                                i += 1;
                            }
                        }
                    }
                    let s: String = cs[start..i].iter().collect();
                    out.push(if KEYWORDS.contains(&s.as_str()) {
                        tok(&s, 0xc678ddff)
                    } else if TYPES.contains(&s.as_str()) {
                        tok(&s, 0xe5c07bff)
                    } else if s.starts_with('"') || s.starts_with('\'') {
                        tok(&s, 0x98c379ff)
                    } else if s.chars().all(|c| c.is_ascii_digit()) {
                        tok(&s, 0xd19a66ff)
                    } else {
                        tok(&s, 0xabb2bfff)
                    });
                }
                if out.is_empty() {
                    out.push(tok("", 0xabb2bfff));
                }
                out
            })
            .collect()
    })
}

fn col(gap: f32) -> El {
    boxed().column().gap(gap)
}

fn row(gap: f32) -> El {
    boxed().row().gap(gap)
}

/// `flex-row gap-4 items-start` with columns `flex-col gap-4 flex-1`.
fn page(cols: Vec<Vec<El>>) -> El {
    row(space::S4).width(pct(100.0)).align(Align::Start).children(cols.into_iter().map(|c| boxed().column().gap(space::S4).flex(1.0).children(c)).collect::<Vec<_>>())
}

fn card(title: &str, desc: &str, body: impl Into<El>) -> El {
    let head = if desc.is_empty() { card_header(card_title(title.to_owned())) } else { card_header((card_title(title.to_owned()), card_description(desc.to_owned()))) };
    // Like the TypeScript card content: the body fits its widest child (its own children stretch to it).
    vexart_rs::styled::card().small().children((head, card_content(body.into().align_self(Align::Start)))).into()
}

fn field(label: &str, body: impl Into<El>) -> El {
    col(space::S1).children((small(label.to_owned()), body.into()))
}

fn inputs_tab() -> El {
    let name = create_signal(String::new());
    let area = create_signal("Hello\nWorld".to_owned());
    let checked = create_signal(true);
    let switched = create_signal(false);
    let radio = create_signal("a".to_owned());
    let lang = create_signal("ts".to_owned());
    let combo = create_signal(String::new());
    let slider = create_signal(42.0f32);
    page(vec![
        vec![
            card(
                "Text Inputs",
                "Single-line and multi-line editors",
                col(space::S4).children((
                    field("VoidInput", input(name).placeholder("Type here...")),
                    field("VoidTextarea", textarea(area).size(px(300.0), px(100.0))),
                )),
            ),
            card(
                "Selection",
                "Dropdown and combobox pickers",
                col(space::S4).children((
                    field(
                        "VoidSelect",
                        select(
                            lang,
                            vec![SelectOption::new("ts", "TypeScript"), SelectOption::new("rs", "Rust"), SelectOption::new("go", "Go"), SelectOption::new("py", "Python")],
                        ),
                    ),
                    field(
                        "VoidCombobox",
                        combobox(
                            combo,
                            vec![ComboOption::new("vexart", "Vexart"), ComboOption::new("ink", "Ink"), ComboOption::new("bubbletea", "Bubbletea"), ComboOption::new("textual", "Textual")],
                        )
                        .placeholder("Search frameworks..."),
                    ),
                )),
            ),
        ],
        vec![
            card(
                "Toggles",
                "Switches and checkboxes",
                col(space::S3).children((
                    checkbox(checked).label("Enable notifications"),
                    checkbox(false).label("Marketing emails"),
                    separator(),
                    switch(switched).label("Dark mode"),
                    switch(true).label("Auto-save"),
                )),
            ),
            card(
                "Radio & Slider",
                "Discrete and continuous values",
                col(space::S4).children((
                    radio_group(radio, vec![RadioOption::new("a", "Option A"), RadioOption::new("b", "Option B"), RadioOption::new("c", "Option C")]),
                    separator(),
                    slider_field(slider),
                )),
            ),
        ],
    ])
}

fn slider_field(v: Signal<f32>) -> El {
    col(space::S1).children((small(move || format!("VoidSlider: {}", v.get().round())), slider(v).range(0.0, 100.0)))
}

fn display_tab() -> El {
    let native = boxed()
        .padding_xy(12.0, 6.0)
        .radius(radius::MD)
        .bg(rgba(0x059669ff))
        .hover_bg(rgba(0x10b981ff))
        .child(text("Native JSX <button>").size(10.0).weight(600).color(rgba(0xffffffff)));
    page(vec![
        vec![
            card(
                "Buttons",
                "All variants and sizes + Web-Native button",
                col(space::S3).children((
                    row(space::S2).align(Align::Center).children((
                        button("Default"),
                        button("Secondary").variant(Variant::Secondary),
                        button("Outline").variant(Variant::Outline),
                        button("Ghost").variant(Variant::Ghost),
                        button("Destructive").variant(Variant::Destructive),
                    )),
                    row(space::S2).align(Align::Center).children((
                        button("XS").size(Size::Xs),
                        button("SM").size(Size::Sm),
                        button("Default"),
                        button("LG").size(Size::Lg),
                    )),
                    separator(),
                    col(6.0).children((
                        small("Web-Native <button> with Tailwind className & onClick"),
                        row(space::S2).align(Align::Center).children((native, text("Bare text string inside <span>").size(10.0).color(tok(|t| t.muted_foreground)))),
                    )),
                )),
            ),
            card(
                "Badges",
                "Status indicators and tags",
                row(space::S2).children((
                    badge("Default"),
                    badge("Secondary").variant(BadgeVariant::Secondary),
                    badge("Outline").variant(BadgeVariant::Outline),
                    badge("Destructive").variant(BadgeVariant::Destructive),
                )),
            ),
            card(
                "Avatar",
                "User initials and custom colored avatars",
                row(space::S3).align(Align::Center).children((
                    avatar("Sarah Chen").size(AvatarSize::Sm),
                    avatar("Alex Rivera"),
                    avatar("Jordan Kim").size(AvatarSize::Lg),
                    avatar("Custom").color(rgba(0x56d4c8ff)),
                )),
            ),
        ],
        vec![
            vexart_rs::styled::card()
                .small()
                .children((
                    card_header((card_title("Card Anatomy"), card_description("Every Card sub-component"))),
                    card_content(p("This is the CardContent area. It holds the main content of the card.")),
                    card_footer((button("Cancel").variant(Variant::Outline).size(Size::Sm), button("Save").size(Size::Sm))),
                ))
                .into(),
            card(
                "Progress & Skeleton",
                "Loading states and gauges",
                col(space::S3).children((
                    field("VoidProgress", progress(|| 72.0).max(100.0)),
                    separator(),
                    col(space::S1).children((
                        small("Skeleton"),
                        skeleton().width(px(200.0)).height(px(12.0)),
                        skeleton().width(px(160.0)).height(px(12.0)),
                        skeleton().width(px(120.0)).height(px(12.0)),
                    )),
                )),
            ),
        ],
    ])
}

fn collections_tab() -> El {
    let list_sel = Model::local(Some(0usize));
    let table_sel = Model::local(Some(0usize));
    let data = [("vexart", "1.0.0-beta.11", "12,470"), ("solid-js", "1.9.0", "892,341"), ("flexily", "0.6.0", "3,128"), ("wgpu", "29.0", "—"), ("marked", "18.0", "45,000,000")];
    let lines = [
        "Line 1: Vexart is a GPU-accelerated terminal UI engine.",
        "Line 2: Write JSX with SolidJS reconciliation.",
        "Line 3: Get browser-quality visuals in the terminal.",
        "Line 4: Shadows, gradients, glow, backdrop blur.",
        "Line 5: MSDF text rendering for crisp fonts.",
        "Line 6: 25 headless primitives out of the box.",
        "Line 7: Void design system with dark & light theme.",
        "Line 8: Supports Kitty, Ghostty, and WezTerm.",
    ];
    page(vec![
        vec![
            card(
                "VoidList",
                "Keyboard navigable list",
                list(["Dashboard", "Settings", "Profile", "Notifications", "Billing", "Help"].iter().map(|s| s.to_string()).collect(), list_sel).size(px(280.0), px(200.0)),
            ),
            card(
                "VoidScrollView",
                "Themed scrollable container",
                scroll_view().size(px(280.0), px(120.0)).padding(space::S3).gap(space::S2).children(lines.iter().map(|l| p(l.to_string()).build()).collect::<Vec<_>>()),
            ),
        ],
        vec![card(
            "VoidTable",
            "Striped data table with selection",
            table(
                vec![Column::new("name", "Package").width(120.0), Column::new("version", "Version").width(90.0), Column::new("downloads", "Downloads").width(120.0)],
                data.iter().map(|r| vec![r.0.to_owned(), r.1.to_owned(), r.2.to_owned()]).collect(),
                table_sel,
            ),
        )],
    ])
}

const SAMPLE_CODE: &str = "import { createApp, VoidCard, VoidButton } from \"vexart\"\n\nfunction App() {\n  return (\n    <VoidCard>\n      <VoidButton onPress={() => save()}>\n        Save Changes\n      </VoidButton>\n    </VoidCard>\n  )\n}\n\nawait createApp(() => <App />)";
const SAMPLE_MD: &str = "# Vexart\n\nThe **first** GPU-accelerated UI engine for the terminal.\n\n## Features\n\n- Pixel-perfect rendering\n- JSX + SolidJS reactivity\n- 25 headless primitives\n- Void 2.0 Obsidian design system\n- Web-Native JSX & Tailwind className\n\n## Quick Start\n\n```typescript\nimport { createApp } from \"vexart\"\nawait createApp(() => <App />)\n```\n\n> Built with Rust and WGPU.";
const SAMPLE_DIFF: &str = "--- a/package.json\n+++ b/package.json\n@@ -1,3 +1,3 @@\n-  \"name\": \"@vxrt/core\",\n+  \"name\": \"vexart\",\n-  \"version\": \"0.10.0-beta.9\"\n+  \"version\": \"1.0.0-beta.11\"";

fn code_tab() -> El {
    page(vec![
        vec![
            card(
                "VoidCode",
                "Syntax-highlighted code block",
                code(|| SAMPLE_CODE.to_owned()).language("typescript").highlighter(highlighter()).width(px(360.0)).line_numbers(true),
            ),
            card("VoidDiff", "Unified diff viewer", diff(SAMPLE_DIFF).width(px(360.0))),
        ],
        vec![card("VoidMarkdown", "Rendered markdown content", markdown(|| SAMPLE_MD.to_owned()).highlighter(highlighter()).width(px(360.0)))],
    ])
}

fn overlays_tab() -> El {
    let dialog_open = create_signal(false);
    let popover_open = create_signal(false);
    let toaster = toaster();
    let t1 = toaster.clone();
    let (t2, t3, t4, t5, t6) = (toaster.clone(), toaster.clone(), toaster.clone(), toaster.clone(), toaster.clone());
    let menu = dropdown_menu(
        button("Options Menu").variant(Variant::Outline).size(Size::Sm).build(),
        vec![
            MenuEntry::label("Actions"),
            MenuEntry::item("Profile", move || {
                t1.push("Profile opened", ToastVariant::Info, None);
            }),
            MenuEntry::item("Settings", move || {
                t2.push("Settings saved", ToastVariant::Success, None);
            }),
            MenuEntry::Separator,
            MenuEntry::item("Log out", move || {
                t3.push("Logged out", ToastVariant::Error, None);
            })
            .destructive(),
        ],
    );
    let pop = popover(
        popover_open,
        // No `on_press` here: the popover toggles itself when its trigger is pressed, and a second
        // toggle from the app would open and close it again within the same click.
        button("Open Popover").variant(Variant::Secondary).size(Size::Sm).build(),
        move || {
            col(space::S2).padding(4.0).children((
                text("Glassmorphic Popover").size(10.0).weight(600).color(tok(|t| t.foreground)),
                text("Rendered with WGPU glass gradient, specular rim, and ambient glow.").size(10.0).color(tok(|t| t.muted_foreground)),
                button("Close").size(Size::Xs).variant(Variant::Outline).on_press(move || popover_open.set(false)),
            ))
        },
    )
    .placement(Placement::Below);
    let glass = col(space::S1)
        .width(pct(100.0))
        .padding(space::S3)
        .gradient(Some(theme::GRADIENT_GLASS))
        .border(Border { width: 1.0, color: theme::BORDER_GLASS_RIM })
        .radius(radius::LG)
        .shadows(&theme::SHADOW_MD)
        .glow(Some(theme::GLOW_AMBIENT))
        .children((
            text("Glass Surface (Specular Glass)").size(10.0).weight(600).color(tok(|t| t.foreground)),
            text("Specular rim border with ambient glow and glass gradient").size(10.0).color(tok(|t| t.muted_foreground)),
        ));
    let primary = row(0.0)
        .padding_xy(12.0, 6.0)
        .align(Align::Center)
        .justify(Justify::Center)
        .gradient(Some(theme::GRADIENT_PRIMARY_BUTTON))
        .border(Border { width: 1.0, color: theme::BORDER_RIM_TOP })
        .radius(radius::MD)
        .glow(Some(theme::GLOW_PRIMARY))
        .child(text("Primary Gradient + Glow").size(10.0).weight(700).color(rgba(0x000000ff)));
    let secondary = row(0.0)
        .padding_xy(12.0, 6.0)
        .align(Align::Center)
        .justify(Justify::Center)
        .gradient(Some(theme::GRADIENT_SECONDARY_BUTTON))
        .border(Border { width: 1.0, color: theme::BORDER_HAIRLINE })
        .radius(radius::MD)
        .child(text("Secondary Rim").size(10.0).weight(500).color(tok(|t| t.foreground)));
    let dlg = dialog(dialog_open, move || {
        col(space::S4).children((
            dialog_title("Confirm Action"),
            dialog_description("Are you sure you want to proceed? This action cannot be undone."),
            dialog_footer((
                button("Cancel").variant(Variant::Outline).on_press(move || dialog_open.set(false)),
                button("Delete").variant(Variant::Destructive).on_press(move || dialog_open.set(false)),
            )),
        ))
    })
    .width(360.0);
    boxed().column().width(pct(100.0)).children((
        page(vec![
            vec![
                card("Dialog", "Modal with backdrop blur & ambient glow", button("Open Dialog").on_press(move || dialog_open.set(true))),
                // The TypeScript showcase's `<Show when={dialogOpen()}>` leaves an empty node here
                // while the dialog is closed that takes one gap; kept so the two renders line up.
                show(move || !dialog_open.get(), boxed),
                card("Dropdown Menu", "Glassmorphic menu with item selection", menu),
                card(
                    "Toasts",
                    "Notification system",
                    row(space::S2).children((
                        button("Success").size(Size::Sm).on_press(move || {
                            t4.push("Saved successfully", ToastVariant::Success, None);
                        }),
                        button("Error").size(Size::Sm).variant(Variant::Destructive).on_press(move || {
                            t5.push("Something went wrong", ToastVariant::Error, None);
                        }),
                        button("Info").size(Size::Sm).variant(Variant::Outline).on_press(move || {
                            t6.push("New update available", ToastVariant::Info, None);
                        }),
                    )),
                ),
            ],
            vec![
                card("Popover", "Floating panel with specular rim & glass", pop),
                card(
                    "Tooltip",
                    "Hover for details",
                    row(space::S3).children((
                        tooltip(button("Hover me").variant(Variant::Outline).size(Size::Sm).build(), "This is a tooltip"),
                        tooltip(badge("Info").build(), "Another tooltip with longer text"),
                    )),
                ),
                card(
                    "Void 2.0 Surfaces & Glass",
                    "WGPU shader effects: glassmorphism, specular rim & glow",
                    col(space::S3).children((glass, row(space::S2).align(Align::Center).children((primary, secondary)))),
                ),
            ],
        ]),
        dlg,
        toaster.view(),
    ))
}

fn typography_tab() -> El {
    page(vec![
        vec![card(
            "Heading Scale",
            "Typography components & Web-Native headings",
            col(space::S3).children((
                h1("Heading 1"),
                h2("Heading 2"),
                h3("Heading 3"),
                h4("Heading 4"),
                separator(),
                col(space::S1).children((
                    small("Web-Native JSX Headings"),
                    text("Web-Native <h1> Tag").size(20.0).weight(700).color(tok(|t| t.foreground)),
                    text("Web-Native <h2> Tag").size(16.0).weight(600).color(tok(|t| t.foreground)),
                    text("Web-Native <h3> Tag").size(12.0).weight(600).color(tok(|t| t.muted_foreground)),
                )),
            )),
        )],
        vec![
            card(
                "Body Text",
                "Prose and microcopy primitives",
                col(space::S3).children((
                    lead("Lead — introductory text that stands out."),
                    p("Paragraph — standard body text for content areas."),
                    large("Large — emphasized text for callouts."),
                    small("Small — captions, labels, and metadata."),
                    muted_text("Muted — secondary information, less important."),
                    separator(),
                    col(space::S1).children((
                        small("Web-Native JSX Paragraph & Spans"),
                        row(0.0).children((
                            text("Standard Web-Native ").size(10.0).color(tok(|t| t.foreground)).nowrap(true).nowrap(true),
                            text("inline text").size(10.0).weight(700).color(tok(|t| t.primary)),
                            text(" with Tailwind classes.").size(10.0).color(tok(|t| t.foreground)).nowrap(true).nowrap(true),
                        )),
                    )),
                )),
            ),
            card("Separator", "", col(space::S2).children((p("Content above"), separator(), p("Content below")))),
        ],
    ])
}

fn muted_text(t: &str) -> Type {
    muted(t.to_owned())
}

fn view(tab: Signal<usize>, dark: Signal<bool>) -> El {
    let toggle = move || {
        let d = !dark.get_untracked();
        dark.set(d);
        theme::set_theme(if d { Theme::dark() } else { Theme::light() });
    };
    let tabs_el = tabs(
        vec![
            Tab::new("Inputs", inputs_tab),
            Tab::new("Display", display_tab),
            Tab::new("Collections", collections_tab),
            Tab::new("Code & Docs", code_tab),
            Tab::new("Overlays", overlays_tab),
            Tab::new("Typography", typography_tab),
        ],
        Model::bound(tab),
    );
    let labels = ["Inputs", "Display", "Collections", "Code & Docs", "Overlays", "Typography"];
    let header = boxed().row()
        .width(pct(100.0))
        .height(px(44.0))
        .shrink(0.0)
        .padding_xy(space::S6, 0.0)
        .align(Align::Center)
        .justify(Justify::SpaceBetween)
        .bg(move || {
            let mut c = theme::theme().get().card;
            c.a = (c.a as f32 * 0.8) as u8;
            c
        })
        .border_bottom(1.0, theme::theme().get_clone_untracked().border)
        .children((
            col(2.0).grow(1.0).children((
                row(space::S3).align(Align::Center).children((text("Void Component Showcase").size(16.0).weight(700).color(tok(|t| t.foreground)), badge("v1.0").variant(BadgeVariant::Outline))),
                text("Void 2.0 Obsidian Design System · 25 headless primitives · [Tab] navigate · [T] theme · [Q] quit").size(10.0).color(tok(|t| t.muted_foreground)),
            )),
            button(move || if dark.get() { "Dark [T]".to_owned() } else { "Light [T]".to_owned() }).variant(Variant::Outline).size(Size::Xs).on_press(toggle),
        ));
    let footer = boxed().row()
        .width(pct(100.0))
        .height(px(28.0))
        .shrink(0.0)
        .padding_xy(space::S6, 6.0)
        .align(Align::Center)
        .justify(Justify::SpaceBetween)
        .bg(move || {
            let mut c = theme::theme().get().card;
            c.a = (c.a as f32 * 0.3) as u8;
            c
        })
        .border_top(1.0, theme::theme().get_clone_untracked().border)
        .children((
            text(move || format!("Tab {} of 6 ({}) · GPU-accelerated Terminal UI · Kitty / Ghostty / WezTerm", tab.get() + 1, labels[tab.get().min(5)])).size(10.0).color(tok(|t| t.muted_foreground)),
            row(space::S3).align(Align::Center).children((
                row(0.0).children((
                    text("Theme: ").size(10.0).color(tok(|t| t.muted_foreground)).nowrap(true),
                    text(move || if dark.get() { "Obsidian Dark".to_owned() } else { "Pure Light".to_owned() }).size(10.0).weight(600).color(tok(|t| t.foreground)),
                )),
                row(0.0).children((
                    text("Press ").size(10.0).color(tok(|t| t.muted_foreground)).nowrap(true),
                    text("T").size(10.0).weight(600).color(tok(|t| t.foreground)),
                    text(" to toggle").size(10.0).color(tok(|t| t.muted_foreground)).nowrap(true),
                )),
            )),
        ));
    let main = boxed().column().width(pct(100.0)).flex(1.0).padding_xy(space::S6, space::S3).scroll_y().child(tabs_el);
    boxed()
        .column()
        .width(pct(100.0))
        .height(pct(100.0))
        .bg(tok(|t| t.background))
        .on_key(move |e| {
            let EventKind::Key(k) = e.kind else { return };
            if k.mods.ctrl || k.mods.alt || k.mods.meta {
                return;
            }
            match k.key {
                Key::Char('t') | Key::Char('T') => toggle(),
                Key::Char('q') | Key::Char('Q') => host::request_quit(),
                _ => {}
            }
        })
        .children((header, main, footer))
}

pub(crate) fn build(w: u32, h: u32, presentation: Presentation, partial_emit: Option<vexart_core::PartialEmit>) -> (App, Signal<usize>) {
    let mut slot = None;
    let app = App::new(AppConfig { width: w, height: h, transport: TransportMode::Direct, presentation, partial_emit, ..AppConfig::default() }, || {
        let tab = create_signal(0usize);
        slot = Some(tab);
        view(tab, create_signal(true))
    })
    .expect("app");
    (app, slot.unwrap())
}

fn script(dir: &str, bench: bool) {
    std::fs::create_dir_all(dir).unwrap();
    let (w, h) = (1280u32, 800u32);
    let (mut app, tab) = build(w, h, Presentation::Discard, None);
    let names = ["inputs", "display", "collections", "code", "overlays", "typography"];
    for (i, n) in names.iter().enumerate() {
        app.in_root(|| tab.set(i));
        app.frame().unwrap();
        if bench {
            let pct50 = |v: &mut Vec<f64>| {
                v.sort_by(|a, b| a.partial_cmp(b).unwrap());
                v[v.len() / 2]
            };
            // Tab switch: the whole tab is built and painted.
            let trace = std::env::var_os("VEXART_ALLOC_TRACE").is_some();
            let arm = |on: bool| {
                #[cfg(feature = "count-alloc")]
                if trace {
                    vexart_rs::alloc_count::trace_arm(on);
                }
                let _ = (trace, on);
            };
            let report = |label: &str| {
                #[cfg(feature = "count-alloc")]
                if trace {
                    vexart_rs::alloc_count::trace_report(label, 60, 18);
                }
                let _ = label;
            };
            arm(true);
            let (mut sw, a0) = (Vec::new(), allocs());
            for _ in 0..30 {
                app.in_root(|| tab.set((i + 1) % 6));
                app.frame().unwrap();
                app.in_root(|| tab.set(i));
                let t = std::time::Instant::now();
                app.frame().unwrap();
                sw.push(t.elapsed().as_secs_f64() * 1e3);
            }
            let sw_allocs = (allocs() - a0) as f64 / 60.0;
            arm(false);
            report(&format!("{n} tab switch"));
            // Steady state: the pointer moves between two spots (hover changes repaint).
            let sgr = |x: u32, y: u32| format!("\x1b[<35;{};{}M", x + 1, y + 1).into_bytes();
            arm(true);
            let (mut st, a1) = (Vec::new(), allocs());
            for k in 0..60 {
                let (x, y) = if k % 2 == 0 { (84, 76) } else { (440, 76) };
                app.feed(&sgr(x, y));
                let t = std::time::Instant::now();
                app.frame().unwrap();
                st.push(t.elapsed().as_secs_f64() * 1e3);
            }
            let st_allocs = (allocs() - a1) as f64 / 60.0;
            arm(false);
            report(&format!("{n} hover"));
            println!("{n}: switch p50 {:.2} ms ({:.0} allocs/frame) | steady hover p50 {:.2} ms ({:.0} allocs/frame) | {} nodes", pct50(&mut sw), sw_allocs, pct50(&mut st), st_allocs, app.tree().len());
            continue;
        }
        let rgba = app.render_rgba().unwrap();
        png(&format!("{dir}/{n}.png"), &rgba, w as usize, h as usize, 1);
        std::fs::write(format!("{dir}/{n}.json"), dump::layout_json(&app)).unwrap();
        println!("{n}: {} nodes", app.tree().len());
    }
    if !bench {
        overlay_shots(dir, &mut app, tab, w, h);
    }
}

pub(crate) fn click(app: &mut App, x: u32, y: u32) {
    for press in [true, false] {
        app.feed(format!("\x1b[<0;{};{}{}", x + 1, y + 1, if press { 'M' } else { 'm' }).as_bytes());
    }
}

/// Interaction shots on the Overlays tab: dialog open, then dropdown open, then a toast.
fn overlay_shots(dir: &str, app: &mut App, tab: Signal<usize>, w: u32, h: u32) {
    let shot = |app: &mut App, name: &str| {
        let rgba = app.render_rgba().unwrap();
        png(&format!("{dir}/{name}.png"), &rgba, w as usize, h as usize, 1);
        std::fs::write(format!("{dir}/{name}.json"), dump::layout_json(app)).unwrap();
    };
    app.in_root(|| tab.set(4));
    app.frame().unwrap();
    click(app, 100, 197);
    shot(app, "overlays-dialog");
    app.feed(b"\x1b");
    app.frame().unwrap();
    click(app, 100, 348);
    shot(app, "overlays-dropdown");
    if std::env::var_os("VEXART_DUMP_TREE").is_some() {
        println!("{}", app.debug_dump_tree());
    }
    app.feed(b"\x1b");
    click(app, 85, 481);
    shot(app, "overlays-toast");
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (mut dir, mut bench) = (None, false);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--script" => dir = Some(args.next().expect("--script OUTDIR")),
            "--bench" => {
                bench = true;
                dir = Some(String::new())
            }
            other => panic!("unknown flag {other}"),
        }
    }
    if let Some(d) = dir {
        return script(&d, bench);
    }
    // Partial emission follows VEXART_PARTIAL_EMIT (on by default behind the probe), never in tmux.
    let env = AppConfig::from_env();
    let (mut app, _) = build(0, 0, Presentation::Stdout, env.partial_emit.filter(|_| !env.full_frames_only));
    runtime::run(&mut app, TermOptions::interactive()).expect("run");
}
