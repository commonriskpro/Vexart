//! A multi-page app on `vexart_rs::framework`: router with a sidebar layout, a form page, a
//! virtual-list data table with a detail route and a settings page that switches the theme.
//!
//!   cargo run --release -p vexart-rs --example app                  # real terminal
//!   cargo run --release -p vexart-rs --example app -- --script DIR  # headless: a PNG per page
//!
//! Keys: Tab / Shift+Tab move focus, Enter / Space press, Ctrl+C quits. Alt+Left goes back.

#[path = "common/png.rs"]
mod png_out;
mod app_view;

use png_out::png;
use vexart_core::Gpu;
use vexart_rs::framework::terminal::{infer_caps, process_env};
use vexart_rs::framework::{build_app, mount, AppOptions, Transport};
use vexart_rs::Presentation;

const ROWS: usize = 10_000;

fn script(dir: &str) {
    std::fs::create_dir_all(dir).unwrap();
    let opts = AppOptions::new("app").transport(Transport::Direct);
    let (w, h) = (1100u32, 640u32);
    let mut router = None;
    let mut app = build_app(&opts, infer_caps(&process_env), (w, h), Presentation::Discard, Gpu::Eager, |_| {
        let (el, r) = app_view::view(ROWS);
        router = Some(r);
        el
    })
    .expect("app");
    let router = router.unwrap();
    for (name, path) in [("home", "/"), ("form", "/form"), ("data", "/data"), ("detail", "/data/42"), ("settings", "/settings"), ("missing", "/nowhere")] {
        app.in_root(|| router.push(path));
        app.frame().unwrap();
        let rgba = app.render_rgba().unwrap();
        png(&format!("{dir}/{name}.png"), &rgba, w as usize, h as usize, 1);
        if std::env::var_os("VEXART_DUMP_TREE").is_some() {
            println!("{}", app.debug_dump_tree());
        }
        println!("{name}: {path} -> {} ({} nodes)", router.path_untracked(), app.tree().len());
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    if let Some(a) = args.next() {
        match a.as_str() {
            "--script" => return script(&args.next().expect("--script OUTDIR")),
            other => panic!("unknown flag {other}"),
        }
    }
    let result = mount(AppOptions::new("Vexart app").quit(&["ctrl+c", "ctrl+q"]), |_| app_view::view(ROWS).0);
    if let Err(e) = result {
        eprintln!("app: {e}");
        std::process::exit(1);
    }
}
