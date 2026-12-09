//! Every overlay of the showcase, driven the way a real terminal drives it: SGR-Pixel reports
//! with pointer motion onto the trigger, a press and a release at the same point, and the frame
//! loop between them. Each overlay must open, be painted, and be the same pixels whether frames
//! are presented whole or as partial patches.
//!
//! Needs a real adapter: `cargo test -p vexart-rs --features gpu-tests --test showcase_overlays`.
#![cfg(feature = "gpu-tests")]
#![allow(dead_code, unused_imports, clippy::duplicate_mod)]

#[path = "../examples/showcase.rs"]
mod showcase;

use std::time::Duration;
use vexart_core::PartialEmit;
use vexart_rs::{App, NodeId, Presentation};

fn rect_of(app: &App, label: &str) -> Option<[f32; 4]> {
    fn find(app: &App, id: NodeId, label: &str) -> Option<[f32; 4]> {
        if app.tree().node(id)?.text == label {
            return app.tree().abs_rect(id);
        }
        app.tree().children(id).find_map(|c| find(app, c, label))
    }
    find(app, app.frame_root(), label)
}

fn sgr(button: u32, x: u32, y: u32, press: bool) -> Vec<u8> {
    format!("\x1b[<{};{};{}{}", button, x + 1, y + 1, if press { 'M' } else { 'm' }).into_bytes()
}

/// Move onto `(x, y)` in a few steps, press and release there, with a frame between each report.
fn real_click(app: &mut App, x: u32, y: u32) {
    for (dx, dy) in [(40, 30), (12, 8), (3, 2), (0, 0)] {
        app.feed(&sgr(35, x + dx, y + dy, true));
        app.frame().expect("frame");
    }
    app.feed(&sgr(0, x, y, true));
    app.frame().expect("frame");
    app.feed(&sgr(0, x, y, false));
    app.frame().expect("frame");
}

fn centre(app: &App, label: &str) -> (u32, u32) {
    let r = rect_of(app, label).unwrap_or_else(|| panic!("no text {label:?}"));
    ((r[0] + r[2] / 2.0) as u32, (r[1] + r[3] / 2.0) as u32)
}

struct Case {
    name: &'static str,
    tab: usize,
    /// Text of the trigger to press.
    trigger: &'static str,
    /// Text that exists only while the overlay is open.
    shown: &'static str,
    /// Hover time the overlay needs after the press (tooltips open on hover alone).
    wait: Duration,
    press: bool,
}

const CASES: [Case; 7] = [
    Case { name: "popover", tab: 4, trigger: "Open Popover", shown: "Glassmorphic Popover", wait: Duration::ZERO, press: true },
    Case { name: "dialog", tab: 4, trigger: "Open Dialog", shown: "Confirm Action", wait: Duration::ZERO, press: true },
    Case { name: "dropdown", tab: 4, trigger: "Options Menu", shown: "Profile", wait: Duration::ZERO, press: true },
    Case { name: "toast", tab: 4, trigger: "Success", shown: "Saved successfully", wait: Duration::ZERO, press: true },
    Case { name: "tooltip", tab: 4, trigger: "Hover me", shown: "This is a tooltip", wait: Duration::from_millis(500), press: false },
    Case { name: "select", tab: 0, trigger: "TypeScript", shown: "Python", wait: Duration::ZERO, press: true },
    Case { name: "combobox", tab: 0, trigger: "Search frameworks...", shown: "Bubbletea", wait: Duration::ZERO, press: true },
];

/// Open the overlay of `c`; returns the frames before and after and whether its text is in the tree.
fn run(c: &Case, partial: bool) -> (Vec<u8>, Vec<u8>, bool) {
    let (mut app, tab) = showcase::build(1280, 800, Presentation::Discard, partial.then_some(PartialEmit { probe: false, ..PartialEmit::default() }));
    app.frame().expect("frame");
    app.in_root(|| tab.set(c.tab));
    app.frame().expect("frame");
    app.frame().expect("frame");
    let before = app.presented_rgba().expect("pixels");
    assert!(rect_of(&app, c.shown).is_none(), "{}: already open", c.name);
    let (x, y) = centre(&app, c.trigger);
    if c.press {
        real_click(&mut app, x, y);
    } else {
        for (dx, dy) in [(30, 20), (8, 5), (0, 0)] {
            app.feed(&sgr(35, x + dx, y + dy, true));
            app.frame().expect("frame");
        }
    }
    app.in_root(|| vexart_rs::timers::run_due(std::time::Instant::now() + c.wait));
    for _ in 0..3 {
        app.frame().expect("frame");
    }
    let open = rect_of(&app, c.shown).is_some();
    (before, app.presented_rgba().expect("pixels"), open)
}

#[test]
fn test_every_showcase_overlay_opens_and_paints_on_a_real_click_in_both_present_modes() {
    for c in CASES {
        let name = c.name;
        let c1 = Case { ..c };
        let (before, full, open) = std::thread::spawn(move || run(&c1, false)).join().expect("scenario");
        assert!(open, "{name}: the overlay is not open after a real click (whole frames)");
        assert_ne!(before, full, "{name}: opened but nothing was painted (whole frames)");
        let c2 = Case { ..c };
        let (_, part, open) = std::thread::spawn(move || run(&c2, true)).join().expect("scenario");
        assert!(open, "{name}: the overlay is not open after a real click (partial)");
        assert_eq!(full, part, "{name}: partial emission differs from whole frames");
    }
}
