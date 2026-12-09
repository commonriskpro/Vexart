//! `vexart dev --keep-state` as a real process on a pty, watching a small app built on `vexart-rs`:
//! an edit of a view function restarts the app (new pid, new view) and the counter the user had
//! raised comes back, because the app opted it in with `persist`. A headless `App` stands in for
//! the UI (no GPU); its output lines are the "screen".
//!
//! The first run compiles `vexart-core` and `vexart-rs` for the dev profile into the shared target
//! directory (minutes); later runs only compile the fixture.

mod common;

use common::*;
use std::time::Instant;

fn manifest() -> String {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf();
    format!(
        "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\n\
         vexart-rs = {{ path = {rs:?}, default-features = false }}\nvexart-core = {{ path = {core:?} }}\nlibc = \"0.2\"\n\n\
         [profile.dev]\nopt-level = 1\n\n[workspace]\n",
        rs = root.join("vexart-rs"),
        core = root.join("vexart-core"),
    )
}

/// The fixture app: `view_name` is what the "view function" renders; the counter is persisted.
fn source(view_name: &str) -> String {
    format!(
        r#"use std::cell::Cell;
use std::io::Write;
use std::rc::Rc;
use vexart_core::{{Gpu, TransportMode}};
use vexart_rs::persist::{{activate, persist, service}};
use vexart_rs::reactive::{{create_effect, create_signal, Signal}};
use vexart_rs::{{boxed, App, AppConfig, Presentation}};

/// The view function the test edits.
fn label(count: u32) -> String {{
    format!("VIEW-{view_name} count={{count}} pid={{}}", std::process::id())
}}

fn main() {{
    let slot: Rc<Cell<Option<Signal<u32>>>> = Rc::new(Cell::new(None));
    let put = slot.clone();
    let config = AppConfig {{ width: 100, height: 100, gpu: Gpu::Lazy, transport: TransportMode::Direct, presentation: Presentation::Discard, ..AppConfig::default() }};
    let app = App::new(config, move || {{
        let count = create_signal(0u32);
        persist("count", count);
        put.set(Some(count));
        create_effect(move || {{
            println!("{{}}", label(count.get()));
            let _ = std::io::stdout().flush();
        }});
        boxed()
    }})
    .expect("lazy app");
    let count = slot.get().unwrap();
    let state_fd = activate();
    loop {{
        let mut fds = [libc::pollfd {{ fd: 0, events: libc::POLLIN, revents: 0 }}, libc::pollfd {{ fd: state_fd, events: libc::POLLIN, revents: 0 }}];
        unsafe {{ libc::poll(fds.as_mut_ptr(), 2, -1) }};
        if fds[1].revents & libc::POLLIN != 0 {{
            app.in_root(service);
        }}
        if fds[0].revents & libc::POLLIN != 0 {{
            let mut buf = [0u8; 256];
            let n = unsafe {{ libc::read(0, buf.as_mut_ptr().cast(), buf.len()) }};
            if n <= 0 {{
                return;
            }}
            for _ in buf[..n as usize].iter().filter(|b| **b == b'+') {{
                app.in_root(|| count.set(count.get_untracked() + 1));
            }}
        }}
    }}
}}
"#
    )
}

fn fixture(view_name: &str) -> Fixture {
    let fixture = Fixture::new("unused");
    std::fs::write(fixture.path().join("Cargo.toml"), manifest()).unwrap();
    fixture.write(&source(view_name));
    fixture
}

/// `vexart dev --keep-state` in the fixture, sharing the repository's target directory (the heavy
/// dependencies are compiled once, not once per test).
fn dev(fixture: &Fixture) -> Pty {
    let target = std::env::var("CARGO_TARGET_DIR").unwrap_or_else(|_| format!("{}/../../target", env!("CARGO_MANIFEST_DIR")));
    Pty::spawn(VEXART, &["dev", "--keep-state", "--debounce", "100"], fixture.path(), &[("CARGO_TARGET_DIR", &target), ("TERM", "xterm-256color")])
}

fn pid_in(line: &str) -> i32 {
    line.split("pid=").nth(1).unwrap().split(|c: char| !c.is_ascii_digit()).next().unwrap().parse().unwrap()
}

fn line_with<'a>(text: &'a str, needle: &str) -> &'a str {
    text.lines().rev().find(|l| l.contains(needle)).unwrap_or_else(|| panic!("no line with {needle:?} in:\n{text}"))
}

#[test]
fn editing_a_view_restarts_the_app_and_the_persisted_counter_survives() {
    let fixture = fixture("v1");
    let mut dev = dev(&fixture);
    dev.wait_for("VIEW-v1 count=0", 1200);
    let first = pid_in(line_with(&dev.text(), "VIEW-v1 count=0"));

    // Use the app: raise the counter to 3.
    dev.write(b"+++\n");
    dev.wait_for("VIEW-v1 count=3", 30);

    // Edit the view function (a one-line change) and time it until the new view shows the old count.
    let mark = dev.out.len();
    let started = Instant::now();
    fixture.write(&source("v2"));
    dev.wait_for_after("VIEW-v2 count=3", mark, 300);
    let latency = started.elapsed();
    println!("edit-to-screen latency for a one-line change (dev profile, restart with state kept): {latency:.2?}");
    let second = pid_in(line_with(&dev.text(), "VIEW-v2 count=3"));
    assert_ne!(first, second, "the app was restarted: this is a restart that keeps state, not live patching");
    assert!(dev.text().contains("state saved"), "dev asked the app to save before stopping it:\n{}", dev.text());
    assert!(!dev.text().contains("VIEW-v2 count=0"), "the new run never showed the initial value");
    wait_dead(first, "the first app");

    // The restored signal is live, and a second edit keeps going from the new value.
    dev.write(b"+\n");
    dev.wait_for("VIEW-v2 count=4", 30);
    let mark = dev.out.len();
    fixture.write(&source("v3"));
    dev.wait_for_after("VIEW-v3 count=4", mark, 300);

    dev.write(b"\x03");
    assert_eq!(exit_code(dev.finish(30)), 130);
}
