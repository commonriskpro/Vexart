#![allow(dead_code)]
use vexart_core::{Gpu, TransportMode};
use vexart_rs::{App, AppConfig, El, NodeId, Presentation};

/// An app with no GPU: layout, input and tree logic only.
pub fn app(w: u32, h: u32, build: impl FnOnce() -> El) -> App {
    App::new(
        AppConfig { width: w, height: h, gpu: Gpu::Lazy, transport: TransportMode::Direct, presentation: Presentation::Discard, ..AppConfig::default() },
        build,
    )
    .expect("a lazy context needs no adapter")
}

pub fn scene_root(app: &App) -> NodeId {
    app.tree().children(app.frame_root()).next().expect("scene root")
}

/// SGR-Pixel mouse report (0-based pixel coordinates).
pub fn sgr(button: u32, x: u32, y: u32, press: bool) -> Vec<u8> {
    format!("\x1b[<{};{};{}{}", button, x + 1, y + 1, if press { 'M' } else { 'm' }).into_bytes()
}

pub fn click(app: &mut App, x: u32, y: u32) {
    app.feed(&sgr(0, x, y, true));
    app.feed(&sgr(0, x, y, false));
}

/// The first node (depth first from the frame root, overlay included) whose text is `needle`.
pub fn find_text(a: &App, needle: &str) -> Option<NodeId> {
    let mut stack = vec![a.tree().root()?];
    while let Some(n) = stack.pop() {
        if a.tree().node(n)?.text == needle {
            return Some(n);
        }
        stack.extend(a.tree().children(n));
    }
    None
}

/// Centre of a laid-out node in pixels.
pub fn center(a: &App, n: NodeId) -> (u32, u32) {
    let r = a.tree().abs_rect(n).expect("laid out");
    ((r[0] + r[2] / 2.0) as u32, (r[1] + r[3] / 2.0) as u32)
}

/// Click the node whose text is `label`.
pub fn click_text(a: &mut App, label: &str) {
    let n = find_text(a, label).unwrap_or_else(|| panic!("no node with text {label:?}"));
    let (x, y) = center(a, n);
    click(a, x, y);
}
