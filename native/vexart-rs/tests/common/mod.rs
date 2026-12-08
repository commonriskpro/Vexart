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
