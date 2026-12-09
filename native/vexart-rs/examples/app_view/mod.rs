//! The view of the `app` example: a multi-page app on the router (shared with the example's
//! tests): sidebar layout, home, a form with validation, a virtual-list data table with a detail
//! route, and settings that switch the theme.

use std::rc::Rc;
use vexart_rs::framework::{route, router, Router};
use vexart_rs::headless::inputs::{RadioOption, SelectOption};
use vexart_rs::headless::Model;
use vexart_rs::reactive::{create_effect, create_signal, Signal};
use vexart_rs::style::*;
use vexart_rs::styled::*;
use vexart_rs::theme::{self, radius, space, tok, Theme};
use vexart_rs::{boxed, text, El};

/// State shared by the pages (created once, in the app's root scope).
#[derive(Clone)]
pub struct Shared {
    pub submitted: Signal<Option<String>>,
    pub dark: Signal<String>,
}

fn nav_item(r: &Router, path: &'static str, label: &'static str) -> El {
    let (active, go) = (r.clone(), r.clone());
    boxed().width(grow())
        .padding_xy(space::S3, space::S2)
        .radius(radius::MD)
        .bg(move || if active.is_active(path) { theme::now().accent } else { theme::now().transparent })
        .hover_bg(Theme::dark().accent)
        .focusable()
        .on_press(move |_| {
            go.push(path);
        })
        .child(text(label).size(font_size()).color(tok(|t| t.foreground)))
}

fn font_size() -> f32 {
    theme::font::BASE
}

fn sidebar(r: &Router) -> El {
    boxed()
        .column()
        .gap(space::S1)
        .width(px(180.0))
        .height(grow())
        .padding(space::S3)
        .bg(tok(|t| t.card))
        .border_right(1.0, Theme::dark().border)
        .children((
            h3("Vexart app"),
            separator(),
            nav_item(r, "/", "Home"),
            nav_item(r, "/form", "Form"),
            nav_item(r, "/data", "Data table"),
            nav_item(r, "/settings", "Settings"),
        ))
}

fn home(r: Router) -> El {
    boxed().column().gap(space::S3).padding(space::S6).children((
        h2("Welcome"),
        lead("A multi-page app on the Vexart Rust router."),
        row_of_buttons(r),
    ))
}

fn row_of_buttons(r: Router) -> El {
    let (a, b) = (r.clone(), r);
    boxed().row().gap(space::S2).children((
        button("Open the form").on_press(move || {
            a.push("/form");
        }),
        button("Browse data").variant(Variant::Outline).on_press(move || {
            b.push("/data/3");
        }),
    ))
}

fn form_page(shared: Shared) -> El {
    use vexart_rs::headless::form::form;
    let submitted = shared.submitted;
    let f = form()
        .validated("name", "", |v, _| (v.trim().is_empty()).then(|| "Name is required".to_owned()))
        .validated("email", "", |v, _| (!v.contains('@')).then(|| "Enter a valid email".to_owned()))
        .field("plan", "free")
        .field("news", "false")
        .build(move |values| submitted.set(Some(format!("Saved {} <{}>", values["name"], values["email"]))));
    let (name, email, plan) = (f.field("name"), f.field("email"), f.field("plan"));
    let news = create_signal(false);
    let fs = f.clone();
    create_effect(move || fs.set_value("news", if news.get() { "true" } else { "false" }));
    let (f_name, f_email, f_submit, f_reset) = (f.clone(), f.clone(), f.clone(), f.clone());
    let err = |e: Signal<Option<String>>| text(move || e.get_clone().unwrap_or_default()).size(11.0).color(tok(|t| t.destructive));
    boxed().column().gap(space::S4).padding(space::S6).width(px(420.0)).children((
        h2("Profile"),
        boxed().column().gap(space::S1).children((small("Name"), input(Model::bound(name.value)).placeholder("Ada Lovelace").on_change(move |_| f_name.touch("name")), err(name.error))),
        boxed().column().gap(space::S1).children((small("Email"), input(Model::bound(email.value)).placeholder("ada@example.com").on_change(move |_| f_email.touch("email")), err(email.error))),
        boxed().column().gap(space::S1).children((
            small("Plan"),
            select(Model::bound(plan.value), vec![SelectOption::new("free", "Free"), SelectOption::new("pro", "Pro"), SelectOption::new("team", "Team")]).width(160.0),
        )),
        checkbox(news).label("Subscribe to the newsletter"),
        boxed().row().gap(space::S2).children((
            button("Save").on_press(move || f_submit.submit()),
            button("Reset").variant(Variant::Ghost).on_press(move || {
                f_reset.reset();
                submitted.set(None);
            }),
        )),
        text(move || submitted.get_clone().unwrap_or_default()).size(12.0).color(tok(|t| t.foreground)),
    ))
}

fn data_page(r: Router, rows: usize) -> El {
    let selected = Model::local(Some(0usize));
    let go = r.clone();
    boxed().column().gap(space::S3).padding(space::S6).children((
        h2("Data"),
        muted(format!("{rows} rows, only the visible window exists as nodes")),
        virtual_list(
            move || rows,
            28.0,
            340.0,
            selected.on_change(move |i| {
                if let Some(i) = i {
                    go.push(&format!("/data/{i}"));
                }
            }),
            |i| {
                boxed().row().padding_xy(space::S3, 6.0).gap(space::S3).children((
                    text(format!("#{i:05}")).size(12.0).color(tok(|t| t.muted_foreground)),
                    text(format!("Record {i}")).size(12.0).color(tok(|t| t.foreground)),
                ))
            },
        ),
    ))
}

fn detail_page(r: Router, id: impl Fn() -> String + 'static) -> El {
    let id = Rc::new(id);
    let back = r;
    let (i1, i2) = (id.clone(), id);
    boxed().column().gap(space::S3).padding(space::S6).children((
        h2(move || format!("Record {}", i1())),
        p(move || format!("Detail of record {}. Back keeps the table's place in history.", i2())),
        button("Back").variant(Variant::Outline).on_press(move || {
            back.back();
        }),
    ))
}

fn settings_page(shared: Shared) -> El {
    let theme_name = shared.dark;
    create_effect(move || theme::set_theme(if theme_name.get_clone() == "light" { Theme::light() } else { Theme::dark() }));
    let compact = create_signal(false);
    boxed().column().gap(space::S4).padding(space::S6).children((
        h2("Settings"),
        boxed().column().gap(space::S2).children((small("Theme"), radio_group(theme_name, vec![RadioOption::new("dark", "Dark"), RadioOption::new("light", "Light")]))),
        switch(compact).label("Compact density"),
    ))
}

/// Build the router and the root view.
pub fn view(rows: usize) -> (El, Router) {
    let shared = Shared { submitted: create_signal(None), dark: create_signal("dark".to_owned()) };
    let (s_form, s_set) = (shared.clone(), shared);
    let r = router([
        route("").layout(|p, outlet| {
            boxed().row().width(pct(100.0)).height(pct(100.0)).bg(tok(|t| t.background)).children((sidebar(&p.router), boxed().column().flex(1.0).height(grow()).child(outlet)))
        })
        .children([
            route("/").view(|p| home(p.router)),
            route("form").view(move |_| form_page(s_form.clone())),
            route("data").children([
                route("").view(move |p| data_page(p.router, rows)),
                route(":id").view(|p| {
                    let q = p.clone();
                    detail_page(p.router, move || q.param("id"))
                }),
            ]),
            route("settings").view(move |_| settings_page(s_set.clone())),
        ]),
    ])
    .not_found(|_| boxed().padding(space::S6).child(h2("Not found")))
    .build();
    (r.outlet(), r)
}
