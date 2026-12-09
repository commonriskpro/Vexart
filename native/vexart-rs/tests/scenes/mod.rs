//! Rust equivalents of the TypeScript visual-test scenes in `scripts/visual-test/scenes`.
//!
//! Each scene is the same tree as its TSX counterpart, written with the Rust builders; the
//! interaction scenes carry the same pointer script. `scene(name)` returns the size, the element
//! and the interaction to run before the frame is read. The scenes are shared by the
//! `scene_parity` test (compares against the goldens) and the `visual_parity` example (writes
//! PNGs for looking at).
#![allow(dead_code)]

use vexart_rs::headless::inputs::{ComboOption, SelectOption};
use vexart_rs::headless::collections::{virtual_list, Column, Tab, VirtualOpts};
use vexart_rs::headless::overlays::MenuEntry;
use vexart_rs::headless::Model;
use vexart_rs::grid::{fr, track_px, Line, Track};
use vexart_rs::ui::IntoChildren;
use vexart_core::BackdropFilter;
use vexart_rs::reactive::create_signal;
use vexart_rs::style::*;
use vexart_rs::styled::*;
use vexart_rs::{boxed, text, App, El};

#[path = "../../examples/common/dump.rs"]
mod dump;

/// The 42 scenes with a golden image, in the order of the report.
pub const NAMES: [&str; 42] = [
    "app-framework",
    "colors",
    "components-avatar-badge",
    "components-button-sizes",
    "components-button-variants",
    "components-checkbox-switch",
    "components-combobox",
    "components-dialog",
    "components-dropdown",
    "components-input",
    "components-list",
    "components-progress",
    "components-radio-slider",
    "components-select",
    "components-skeleton-separator",
    "components-table",
    "components-tabs-default",
    "components-tabs-line",
    "components-virtual-list",
    "effects-backdrop-blur",
    "effects-backdrop-filters",
    "effects-corner-radii",
    "effects-glow",
    "effects-gradient-linear",
    "effects-gradient-radial",
    "effects-opacity",
    "effects-shadow",
    "effects-transform-rotate",
    "effects-transform-scale",
    "hello",
    "interaction-focus",
    "interaction-hover",
    "interaction-press",
    "layout",
    "primitives-border-padding",
    "primitives-canvas",
    "primitives-floating",
    "primitives-scroll",
    "primitives-sizing",
    "theming-cards",
    "theming-typography",
    "grid-dashboard",
];

/// What to do with the app before reading pixels (the TypeScript `render` hooks).
pub type After = fn(&mut App);

pub struct Scene {
    pub width: u32,
    pub height: u32,
    pub build: Box<dyn Fn() -> El>,
    pub after: Option<After>,
}

const W: u32 = 420;
const H: u32 = 320;

fn c(v: u32) -> vexart_core::Color {
    rgba(v)
}

fn sgr(button: u32, x: u32, y: u32, press: bool) -> Vec<u8> {
    format!("\x1b[<{};{};{}{}", button, x + 1, y + 1, if press { 'M' } else { 'm' }).into_bytes()
}

fn click(app: &mut App, x: u32, y: u32) {
    app.feed(&sgr(0, x, y, true));
    app.feed(&sgr(0, x, y, false));
    app.update();
}

fn hover(app: &mut App, x: u32, y: u32) {
    app.feed(&sgr(35, x, y, true));
    app.update();
}

// ---- helpers.tsx ----

fn frame(title: &str, subtitle: &str, body: impl IntoChildren) -> El {
    let head = boxed().column().gap(4.0).children((text(title.to_owned()).color(c(0xf8fafcff)).size(18.0), text(subtitle.to_owned()).color(c(0x94a3b8ff)).size(12.0)));
    let mut kids = vec![head];
    body.push_into(&mut kids);
    boxed().width(W as f32).height(H as f32).bg(c(0x09090bff)).column().gap(12.0).padding(16.0).children(kids)
}

fn panel(title: Option<&str>, width: Dim, body: impl IntoChildren) -> El {
    let mut kids = Vec::new();
    if let Some(t) = title {
        kids.push(text(t.to_owned()).color(c(0xe4e4e7ff)).size(13.0));
    }
    body.push_into(&mut kids);
    boxed()
        .column()
        .width(width)
        .gap(8.0)
        .padding(12.0)
        .bg(c(0x18181bff))
        .border(Border { width: 1.0, color: c(0x27272aff) })
        .radius(10.0)
        .children(kids)
}

fn b(w: f32, h: f32) -> El {
    boxed().width(px(w)).height(px(h))
}

fn row(gap: f32) -> El {
    boxed().row().gap(gap)
}

fn col(gap: f32) -> El {
    boxed().column().gap(gap)
}

fn label(s: &str, size: f32, color: u32) -> El {
    text(s.to_owned()).size(size).color(c(color))
}

fn sample_select() -> Vec<SelectOption> {
    vec![SelectOption::new("alpha", "Alpha"), SelectOption::new("beta", "Beta"), SelectOption::new("gamma", "Gamma")]
}

fn sample_combo() -> Vec<ComboOption> {
    vec![ComboOption::new("alpha", "Alpha"), ComboOption::new("beta", "Beta"), ComboOption::new("gamma", "Gamma")]
}

// ---- hand-built controls from the scenes ----

fn checkbox(checked: bool, text_: &str, disabled: bool) -> El {
    let mut mark = b(16.0, 16.0)
        .radius(4.0)
        .bg(c(if checked { 0x2563ebff } else { 0x18181bff }))
        .border(Border { width: 1.0, color: c(if checked { 0x60a5faff } else { 0x52525bff }) })
        .justify(Justify::Center)
        .align(Align::Center);
    if checked {
        mark = mark.child(label("✓", 10.0, 0xf8fafcff));
    }
    row(8.0).align(Align::Center).opacity(if disabled { 0.55 } else { 1.0 }).children((mark, label(text_, 12.0, 0xe4e4e7ff)))
}

fn switch(checked: bool, text_: &str, disabled: bool) -> El {
    let track = b(36.0, 20.0).radius(999.0).bg(c(if checked { 0x22c55eff } else { 0x3f3f46ff })).child(
        b(14.0, 14.0).radius(999.0).bg(c(0xf8fafcff)).padding_sides([3.0, 0.0, 0.0, if checked { 19.0 } else { 3.0 }]),
    );
    row(8.0).align(Align::Center).opacity(if disabled { 0.55 } else { 1.0 }).children((track, label(text_, 12.0, 0xe4e4e7ff)))
}

fn radio(selected: bool, text_: &str) -> El {
    let mut dot = b(16.0, 16.0)
        .bg(c(0x18181bff))
        .radius(999.0)
        .border(Border { width: 1.0, color: c(if selected { 0x22c55eff } else { 0x52525bff }) })
        .justify(Justify::Center)
        .align(Align::Center);
    if selected {
        dot = dot.child(b(8.0, 8.0).bg(c(0x22c55eff)).radius(999.0));
    }
    row(8.0).align(Align::Center).children((dot, label(text_, 12.0, 0xe4e4e7ff)))
}

fn slider_bar(percentage: f32) -> El {
    let track = b(160.0, 6.0).bg(c(0x3f3f46ff)).radius(999.0).child(boxed().width(pct(percentage)).height(px(6.0)).bg(c(0x2563ebff)).radius(999.0));
    row(8.0).align(Align::Center).children((track, label(&format!("{percentage}"), 11.0, 0xe4e4e7ff)))
}

fn field(value: &str, placeholder: &str, disabled: bool) -> El {
    let shown = if value.is_empty() { placeholder } else { value };
    boxed()
        .row()
        .align(Align::Center)
        .width(pct(100.0))
        .height(px(36.0))
        .padding_sides([0.0, 12.0, 0.0, 12.0])
        .bg(c(if disabled { 0x27272aff } else { 0x18181bff }))
        .border(Border { width: 1.0, color: c(if disabled { 0x3f3f46ff } else { 0x52525bff }) })
        .radius(10.0)
        .opacity(if disabled { 0.6 } else { 1.0 })
        .child(label(shown, 12.0, if value.is_empty() { 0x71717aff } else { 0xf8fafcff }))
}

fn row3(a: El, b_: El, c_: El) -> El {
    boxed().row().gap(16.0).children((a, b_, c_))
}

fn gradient(from: u32, to: u32, angle: f32) -> Option<LinearGradient> {
    Some(LinearGradient { from: c(from), to: c(to), angle })
}

fn rot(deg: f32) -> Option<Transform> {
    Some(Transform { rotate: deg, ..Transform::default() })
}

// ---- the scenes ----

pub fn scene(name: &str) -> Option<Scene> {
    let mk = |w: u32, h: u32, build: Box<dyn Fn() -> El>, after: Option<After>| Some(Scene { width: w, height: h, build, after });
    let std = |build: Box<dyn Fn() -> El>| mk(W, H, build, None);
    match name {
        "hello" => mk(
            400,
            300,
            Box::new(|| {
                boxed().width(px(400.0)).height(px(300.0)).bg(c(0x141414ff)).column().align(Align::Center).justify(Justify::Center).gap(12.0).children((
                    boxed().width(Dim::Auto).align_self(Align::Center).bg(c(0x262626ff)).radius(8.0).padding(16.0).child(label("Hello from TGE", 16.0, 0xfafafaff)),
                    label("Visual test", 12.0, 0xa3a3a3ff),
                ))
            }),
            None,
        ),
        "layout" => mk(
            400,
            300,
            Box::new(|| {
                boxed().width(px(400.0)).height(px(300.0)).bg(c(0x141414ff)).column().gap(8.0).padding(16.0).children((
                    boxed()
                        .row()
                        .width(pct(100.0))
                        .height(px(40.0))
                        .bg(c(0x262626ff))
                        .radius(6.0)
                        .justify(Justify::SpaceBetween)
                        .align(Align::Center)
                        .padding_xy(12.0, 0.0)
                        .children((label("Title", 14.0, 0xfafafaff), label("v1.0", 12.0, 0xa3a3a3ff))),
                    boxed().column().width(pct(100.0)).height(grow()).bg(c(0x1c1c1cff)).radius(6.0).padding(12.0).gap(6.0).children((
                        boxed().width(pct(100.0)).height(px(20.0)).bg(c(0x333333ff)).radius(4.0),
                        boxed().width(pct(80.0)).height(px(20.0)).bg(c(0x2d2d2dff)).radius(4.0),
                        boxed().width(pct(90.0)).height(px(20.0)).bg(c(0x333333ff)).radius(4.0),
                    )),
                    boxed().row().width(pct(100.0)).height(px(32.0)).gap(8.0).align(Align::Center).children((
                        b(60.0, 28.0).bg(c(0xe5e5e5ff)).radius(6.0),
                        b(60.0, 28.0).bg(c(0x333333ff)).radius(6.0),
                    )),
                ))
            }),
            None,
        ),
        "colors" => mk(
            400,
            200,
            Box::new(|| {
                let sw = [0xe5e5e5ffu32, 0x4eaed0ff, 0xa78bfaff, 0x22c55eff, 0xf59e0bff, 0xdc2626ff];
                boxed().width(px(400.0)).height(px(200.0)).bg(c(0x141414ff)).column().align(Align::Center).justify(Justify::Center).gap(8.0).child(
                    row(8.0).children(sw.iter().map(|&v| b(48.0, 48.0).bg(c(v)).radius(8.0)).collect::<Vec<_>>()),
                )
            }),
            None,
        ),
        "primitives-sizing" => std(Box::new(|| {
            frame(
                "Primitives · Sizing",
                "Fixed, grow and percent sizing",
                (
                    panel(
                        Some("Row sizing"),
                        grow(),
                        row(8.0).width(grow()).children((
                            b(64.0, 48.0).bg(c(0x0ea5e9ff)).radius(8.0),
                            boxed().width(grow()).height(px(48.0)).bg(c(0x1d4ed8ff)).radius(8.0),
                            boxed().width(pct(25.0)).height(px(48.0)).bg(c(0x312e81ff)).radius(8.0),
                        )),
                    ),
                    panel(
                        Some("Column sizing"),
                        grow(),
                        col(8.0).width(px(160.0)).children((
                            boxed().width(pct(100.0)).height(px(20.0)).bg(c(0x22c55eff)).radius(6.0),
                            boxed().width(pct(80.0)).height(px(20.0)).bg(c(0x16a34aff)).radius(6.0),
                            boxed().width(pct(60.0)).height(px(20.0)).bg(c(0x14532dff)).radius(6.0),
                        )),
                    ),
                ),
            )
        })),
        "primitives-border-padding" => std(Box::new(|| {
            frame(
                "Primitives · Border and padding",
                "Uniform and per-side borders",
                row(16.0).children((
                    panel(
                        Some("Uniform border"),
                        px(180.0),
                        boxed().padding(12.0).border(Border { width: 2.0, color: c(0x38bdf8ff) }).radius(10.0).child(label("Padded content", 13.0, 0xe4e4e7ff)),
                    ),
                    panel(
                        Some("Per-side border"),
                        px(180.0),
                        boxed()
                            .padding(12.0)
                            .border_sides(Some([3.0, 1.0, 5.0, 2.0]))
                            .border(Border { width: 0.0, color: c(0xf59e0bff) })
                            .radius(10.0)
                            .child(label("Asymmetric border", 13.0, 0xe4e4e7ff)),
                    ),
                )),
            )
        })),
        "primitives-canvas" => std(Box::new(|| {
            frame(
                "Primitives · Layered shapes",
                "Stable primitive composition snapshot",
                boxed().width(px(388.0)).height(px(220.0)).bg(c(0x0f172aff)).radius(16.0).padding(20.0).children((
                    b(120.0, 72.0).bg(c(0x2563ebff)).radius(16.0).shadow(Some(BoxShadow { dx: 0.0, dy: 10.0, blur: 16.0, color: c(0x020617aa) })),
                    b(88.0, 88.0).bg(c(0x22c55eff)).radius(999.0).absolute(164.0, 18.0),
                    b(120.0, 48.0).gradient(gradient(0xf59e0bff, 0x7c2d12ff, 20.0)).radius(14.0).absolute(228.0, 122.0),
                )),
            )
        })),
        "primitives-floating" => std(Box::new(|| {
            frame(
                "Primitives · Floating",
                "Floating panels and z-index",
                boxed().width(grow()).height(px(220.0)).bg(c(0x111827ff)).radius(18.0).padding(18.0).children((
                    b(180.0, 120.0).bg(c(0x1d4ed8ff)).radius(16.0),
                    b(180.0, 120.0)
                        .absolute(96.0, 54.0)
                        .z(10)
                        .bg(c(0x172554dd))
                        .border(Border { width: 1.0, color: c(0x60a5faff) })
                        .radius(16.0)
                        .shadow(Some(BoxShadow { dx: 0.0, dy: 10.0, blur: 18.0, color: c(0x020617aa) })),
                )),
            )
        })),
        "primitives-scroll" => std(Box::new(|| {
            frame(
                "Primitives · ScrollView",
                "Static snapshot of clipped scroll content",
                boxed().column().width(grow()).height(px(220.0)).scroll_y().bg(c(0x18181bff)).radius(12.0).padding(12.0).gap(8.0).children(
                    (0..12)
                        .map(|i| {
                            boxed()
                                .width(pct(100.0))
                                .height(px(28.0))
                                .shrink(0.0)
                                .bg(c(if i % 2 == 0 { 0x27272aff } else { 0x3f3f46ff }))
                                .radius(6.0)
                                .child(label(&format!("Row {}", i + 1), 12.0, 0xe4e4e7ff))
                        })
                        .collect::<Vec<_>>(),
                ),
            )
        })),
        "effects-shadow" => std(Box::new(|| {
            frame(
                "Effects · Shadows",
                "Single and multi-shadow rendering",
                row3(
                    panel(Some("Soft shadow"), px(120.0), b(88.0, 88.0).bg(c(0x22c55eff)).radius(16.0).shadow(Some(BoxShadow { dx: 0.0, dy: 12.0, blur: 20.0, color: c(0x00000066) }))),
                    panel(Some("Tall card"), px(120.0), b(88.0, 120.0).bg(c(0x2563ebff)).radius(16.0).shadow(Some(BoxShadow { dx: 0.0, dy: 10.0, blur: 18.0, color: c(0x020617aa) }))),
                    panel(
                        Some("Multi-shadow"),
                        px(120.0),
                        b(88.0, 88.0).bg(c(0xf59e0bff)).radius(16.0).shadows(&[
                            BoxShadow { dx: 0.0, dy: 6.0, blur: 10.0, color: c(0x00000055) },
                            BoxShadow { dx: 0.0, dy: 16.0, blur: 24.0, color: c(0x7c2d1266) },
                        ]),
                    ),
                ),
            )
        })),
        "effects-glow" => std(Box::new(|| {
            frame(
                "Effects · Glow",
                "Outer glow and halo behavior",
                row3(
                    panel(Some("Teal glow"), px(120.0), b(88.0, 88.0).bg(c(0x0f172aff)).radius(18.0).glow(Some(Glow { radius: 18.0, color: c(0x2dd4bfff), intensity: 72.0 }))),
                    panel(Some("Purple glow"), px(120.0), b(88.0, 88.0).bg(c(0x111827ff)).radius(18.0).glow(Some(Glow { radius: 22.0, color: c(0xa78bfaff), intensity: 80.0 }))),
                    panel(
                        Some("Glow + border"),
                        px(120.0),
                        b(88.0, 88.0).bg(c(0x09090bff)).radius(18.0).border(Border { width: 2.0, color: c(0xf43f5eff) }).glow(Some(Glow { radius: 16.0, color: c(0xf43f5eff), intensity: 68.0 })),
                    ),
                ),
            )
        })),
        "effects-gradient-linear" => std(Box::new(|| {
            frame(
                "Effects · Linear gradients",
                "Angles and color ramps",
                row3(
                    panel(Some("90°"), px(120.0), b(88.0, 120.0).radius(16.0).gradient(gradient(0x0ea5e9ff, 0x1d4ed8ff, 90.0))),
                    panel(Some("45°"), px(120.0), b(88.0, 120.0).radius(16.0).gradient(gradient(0x22c55eff, 0x14532dff, 45.0))),
                    panel(Some("180°"), px(120.0), b(88.0, 120.0).radius(16.0).gradient(gradient(0xf59e0bff, 0x7c2d12ff, 180.0))),
                ),
            )
        })),
        "effects-gradient-radial" => std(Box::new(|| {
            let r = |from: u32, to: u32| Some(GradientFill::radial(c(from), c(to)));
            frame(
                "Effects · Radial gradients",
                "Center-to-edge color transitions",
                row3(
                    panel(Some("Sky"), grow(), b(88.0, 88.0).radius(18.0).fill(r(0x38bdf8ff, 0x0f172aff))),
                    panel(Some("Emerald"), grow(), b(88.0, 88.0).radius(18.0).fill(r(0x4ade80ff, 0x052e16ff))),
                    panel(Some("Rose"), grow(), b(88.0, 88.0).radius(18.0).fill(r(0xfb7185ff, 0x4c0519ff))),
                ),
            )
        })),
        "effects-corner-radii" => std(Box::new(|| {
            frame(
                "Effects · Corner radii",
                "Per-corner radius composition",
                row3(
                    panel(Some("Uniform"), px(120.0), b(88.0, 88.0).bg(c(0x38bdf8ff)).radius(20.0)),
                    panel(Some("Top heavy"), px(120.0), b(88.0, 88.0).bg(c(0x22c55eff)).radii([28.0, 28.0, 6.0, 6.0])),
                    panel(Some("Diagonal"), px(120.0), b(88.0, 88.0).bg(c(0xf59e0bff)).radii([28.0, 6.0, 28.0, 6.0])),
                ),
            )
        })),
        "effects-backdrop-blur" => std(Box::new(|| {
            frame(
                "Effects · Backdrop blur",
                "Glassmorphism over layered gradients",
                boxed().width(grow()).height(px(220.0)).radius(18.0).gradient(gradient(0x0f172aff, 0x1d4ed8ff, 30.0)).child(
                    boxed().row().width(pct(100.0)).gap(16.0).padding(18.0).children({
                        let g = |bg: u32, blur: f32, bc: u32| boxed().grow(1.0).height(px(140.0)).bg(c(bg)).radius(18.0).border(Border { width: 1.0, color: c(bc) }).backdrop_blur(blur);
                        (g(0xffffff14, 8.0, 0xffffff24), g(0xffffff18, 14.0, 0xffffff2e), g(0xffffff10, 20.0, 0xffffff22))
                    }),
                ),
            )
        })),
        "effects-backdrop-filters" => std(Box::new(|| {
            frame(
                "Effects · Backdrop filters",
                "Brightness, contrast and saturate adjustments",
                boxed().width(grow()).height(px(220.0)).radius(18.0).gradient(gradient(0x7c3aedff, 0x0f172aff, 120.0)).child(boxed().row().gap(16.0).padding(18.0).children((
                    b(110.0, 140.0).bg(c(0xffffff18)).radius(18.0).backdrop(Some(BackdropFilter { blur: 10.0, brightness: 130.0, ..BackdropFilter::IDENTITY })),
                    b(110.0, 140.0).bg(c(0xffffff16)).radius(18.0).backdrop(Some(BackdropFilter { blur: 10.0, contrast: 140.0, ..BackdropFilter::IDENTITY })),
                    b(110.0, 140.0).bg(c(0xffffff16)).radius(18.0).backdrop(Some(BackdropFilter { blur: 10.0, saturate: 40.0, ..BackdropFilter::IDENTITY })),
                ))),
            )
        })),
        "effects-opacity" => std(Box::new(|| {
            frame(
                "Effects · Opacity",
                "Element-level alpha compositing",
                col(12.0).children((
                    panel(
                        Some("Opacity stack"),
                        grow(),
                        row(12.0).align(Align::Center).children((
                            b(88.0, 88.0).bg(c(0x2563ebff)).radius(16.0),
                            b(88.0, 88.0).bg(c(0x2563ebff)).radius(16.0).opacity(0.66),
                            b(88.0, 88.0).bg(c(0x2563ebff)).radius(16.0).opacity(0.33),
                        )),
                    ),
                    panel(
                        Some("Nested alpha"),
                        grow(),
                        b(140.0, 80.0).bg(c(0x7c3aedff)).radius(16.0).opacity(0.75).align(Align::Center).justify(Justify::Center).child(b(80.0, 36.0).bg(c(0xf8fafcff)).radius(10.0).opacity(0.6)),
                    ),
                )),
            )
        })),
        "effects-transform-rotate" => std(Box::new(|| {
            frame(
                "Effects · Rotate transform",
                "Matrix-composed rotation",
                row3(
                    panel(Some("-12°"), px(120.0), b(88.0, 88.0).bg(c(0x14b8a6ff)).radius(14.0).transform(rot(-12.0))),
                    panel(Some("18°"), px(120.0), b(88.0, 88.0).bg(c(0xf97316ff)).radius(14.0).transform(rot(18.0))),
                    panel(Some("32°"), px(120.0), b(88.0, 88.0).bg(c(0x8b5cf6ff)).radius(14.0).transform(rot(32.0))),
                ),
            )
        })),
        "effects-transform-scale" => std(Box::new(|| {
            frame(
                "Effects · Scale and skew",
                "Transform size changes without relayout",
                row3(
                    panel(Some("Scale 1.15"), px(120.0), b(88.0, 88.0).bg(c(0x2563ebff)).radius(14.0).transform(Some(Transform { scale: [1.15, 1.15], ..Transform::default() }))),
                    panel(Some("ScaleX/Y"), px(120.0), b(88.0, 88.0).bg(c(0x22c55eff)).radius(14.0).transform(Some(Transform { scale: [1.2, 0.8], ..Transform::default() }))),
                    panel(Some("Skew"), px(120.0), b(88.0, 88.0).bg(c(0xf43f5eff)).radius(14.0).transform(Some(Transform { skew: [10.0, -6.0], ..Transform::default() }))),
                ),
            )
        })),
        "components-avatar-badge" => std(Box::new(|| {
            frame(
                "Components · Avatar and badge",
                "Identity and semantic labels",
                row(16.0).children((
                    panel(
                        Some("Avatars"),
                        px(180.0),
                        row(10.0).align(Align::Center).children((avatar("Ada").size(AvatarSize::Sm), avatar("Linus"), avatar("Grace").size(AvatarSize::Lg).color(c(0x2563ebff)))),
                    ),
                    panel(
                        Some("Badges"),
                        px(180.0),
                        col(8.0).children((
                            row(8.0).children((badge("Stable"), badge("Beta").variant(BadgeVariant::Secondary))),
                            row(8.0).children((badge("Docs").variant(BadgeVariant::Outline), badge("Alert").variant(BadgeVariant::Destructive))),
                        )),
                    ),
                )),
            )
        })),
        "components-button-sizes" => std(Box::new(|| {
            frame(
                "Components · Button sizes",
                "Size scale and icon buttons",
                panel(
                    Some("Sizes"),
                    grow(),
                    (
                        row(10.0).align(Align::Center).children((
                            button("XS").size(Size::Xs),
                            button("Small").size(Size::Sm),
                            button("Default").size(Size::Default),
                            button("Large").size(Size::Lg),
                        )),
                        row(10.0).align(Align::Center).children((button("★").size(Size::Icon), button("✓").size(Size::IconSm), button("→").size(Size::IconLg))),
                    ),
                ),
            )
        })),
        "components-button-variants" => std(Box::new(|| {
            frame(
                "Components · Button variants",
                "Styled button variants",
                panel(
                    Some("Variants"),
                    grow(),
                    (
                        row(10.0).children((
                            button("Default"),
                            button("Secondary").variant(Variant::Secondary),
                            button("Outline").variant(Variant::Outline),
                            button("Ghost").variant(Variant::Ghost),
                        )),
                        row(10.0).children((button("Delete").variant(Variant::Destructive), button("Link").variant(Variant::Link))),
                    ),
                ),
            )
        })),
        "components-checkbox-switch" => std(Box::new(|| {
            frame(
                "Components · Checkbox and switch visuals",
                "Boolean control states",
                row(16.0).children((
                    panel(Some("Checkboxes"), px(180.0), col(10.0).children((checkbox(true, "Auto refresh", false), checkbox(false, "Notify on deploy", false), checkbox(true, "Disabled", true)))),
                    panel(Some("Switches"), px(180.0), col(10.0).children((switch(true, "Production", false), switch(false, "Preview mode", false), switch(true, "Locked", true)))),
                )),
            )
        })),
        "components-combobox" => std(Box::new(|| {
            frame(
                "Components · Combobox",
                "Autocomplete dropdown",
                panel(
                    Some("Combobox control"),
                    grow(),
                    col(12.0).width(px(240.0)).children((
                        combobox(Model::local("Alpha".to_owned()), sample_combo()).width(pct(100.0)),
                        combobox(Model::local(String::new()), sample_combo()).placeholder("Search environments").width(pct(100.0)),
                    )),
                ),
            )
        })),
        "components-select" => std(Box::new(|| {
            frame(
                "Components · Select",
                "Styled dropdown select",
                panel(
                    Some("Select control"),
                    grow(),
                    col(12.0).width(px(240.0)).children((
                        select(Model::local("beta".to_owned()), sample_select()).width(pct(100.0)),
                        select(Model::local(String::new()), sample_select()).placeholder("Choose a track").width(pct(100.0)),
                    )),
                ),
            )
        })),
        "components-dialog" => std(Box::new(|| {
            frame(
                "Components · Dialog",
                "Styled dialog composition",
                dialog(true, || {
                    col(16.0).children((
                        dialog_title("Delete deployment?"),
                        dialog_description("This action removes the selected preview deployment and clears its cache snapshot."),
                        dialog_footer((button("Cancel").variant(Variant::Ghost), button("Delete").variant(Variant::Destructive))),
                    ))
                })
                .width(280.0),
            )
        })),
        "components-dropdown" => mk(
            W,
            H,
            Box::new(|| {
                frame(
                    "Components · Dropdown",
                    "Open dropdown menu panel",
                    dropdown_menu(
                        button("Actions").variant(Variant::Outline),
                        vec![
                            MenuEntry::label("Project"),
                            MenuEntry::Separator,
                            MenuEntry::item("Open dashboard", || {}),
                            MenuEntry::item("Copy link", || {}),
                            MenuEntry::item("Archive", || {}).destructive(),
                        ],
                    )
                    .min_width(180.0),
                )
            }),
            Some(|app| click(app, 50, 85)),
        ),
        "components-input" => std(Box::new(|| {
            frame(
                "Components · Input visuals",
                "Single-line field states",
                panel(
                    Some("Field states"),
                    grow(),
                    col(10.0).width(px(280.0)).children((field("vexart", "", false), field("", "Empty placeholder", false), field("disabled@example.com", "", true))),
                ),
            )
        })),
        "components-list" => std(Box::new(|| {
            let items = ["Workspace", "Pipelines", "Alerts", "Deployments", "Settings"];
            frame(
                "Components · List",
                "Headless selectable list",
                panel(
                    Some("Navigation list"),
                    px(220.0),
                    col(8.0).children(
                        items
                            .iter()
                            .enumerate()
                            .map(|(i, it)| {
                                let sel = i == 2;
                                boxed()
                                    .width(pct(100.0))
                                    .padding(8.0)
                                    .bg(c(if sel { 0x1d4ed8ff } else { 0x18181bff }))
                                    .radius(8.0)
                                    .child(label(it, 13.0, if sel { 0xf8fafcff } else { 0xe4e4e7ff }))
                            })
                            .collect::<Vec<_>>(),
                    ),
                ),
            )
        })),
        "components-progress" => std(Box::new(|| {
            frame(
                "Components · Progress",
                "Progress bars at different ratios",
                panel(Some("Deploy pipeline"), grow(), col(14.0).children((progress(|| 18.0).width(280.0), progress(|| 54.0).width(280.0), progress(|| 88.0).width(280.0)))),
            )
        })),
        "components-radio-slider" => std(Box::new(|| {
            frame(
                "Components · Radio and slider visuals",
                "Selection and range controls",
                row(16.0).children((
                    panel(
                        Some("Release channel"),
                        px(180.0),
                        col(10.0).children((radio(false, "Preview"), radio(true, "Stable"), radio(false, "Canary"))),
                    ),
                    panel(Some("Concurrency"), px(180.0), col(14.0).children((slider_bar(72.0), slider_bar(24.0)))),
                )),
            )
        })),
        "components-skeleton-separator" => std(Box::new(|| {
            frame(
                "Components · Skeleton and separator",
                "Loading placeholders and dividers",
                panel(
                    Some("Loading card"),
                    grow(),
                    col(10.0).children((
                        skeleton().width(px(120.0)).height(px(20.0)),
                        skeleton().width(pct(100.0)).height(px(16.0)),
                        skeleton().width(pct(80.0)).height(px(16.0)),
                        separator(),
                        row(10.0).align(Align::Center).children((
                            skeleton().width(px(56.0)).height(px(56.0)).radius(999.0),
                            col(8.0).width(grow()).children((skeleton().width(pct(70.0)).height(px(14.0)), skeleton().width(pct(55.0)).height(px(14.0)))),
                        )),
                    )),
                ),
            )
        })),
        "components-table" => std(Box::new(|| {
            frame(
                "Components · Table",
                "Styled data table",
                panel(
                    Some("Service metrics"),
                    grow(),
                    table(
                        vec![Column::new("name", "Name"), Column::new("status", "Status"), Column::new("latency", "Latency")],
                        vec![
                            vec!["API".to_owned(), "Healthy".to_owned(), "31ms".to_owned()],
                            vec!["Queue".to_owned(), "Degraded".to_owned(), "82ms".to_owned()],
                            vec!["Cache".to_owned(), "Healthy".to_owned(), "12ms".to_owned()],
                        ],
                        Model::local(Some(1)),
                    ),
                ),
            )
        })),
        "components-tabs-default" | "components-tabs-line" => {
            let line = name == "components-tabs-line";
            std(Box::new(move || {
                let tab = |l: &str| {
                    let t = format!("{l} content");
                    Tab::new(l, move || label(&t, 14.0, 0xe4e4e7ff))
                };
                let tabs_ = tabs(vec![tab("Overview"), tab("Metrics"), tab("Logs")], Model::local(if line { 2 } else { 1 }));
                frame(
                    if line { "Components · Tabs line" } else { "Components · Tabs default" },
                    if line { "Underline tabs variant" } else { "Pill tabs variant" },
                    panel(Some(if line { "Metrics tabs" } else { "Overview tabs" }), grow(), if line { tabs_.variant(TabsVariant::Line) } else { tabs_ }),
                )
            }))
        }
        "components-virtual-list" => std(Box::new(|| {
            frame(
                "Components · VirtualList",
                "Virtualized collection snapshot",
                panel(
                    Some("Workers"),
                    grow(),
                    boxed().column().width(px(220.0)).child(virtual_list(
                        || 24,
                        VirtualOpts { item_height: 28.0, height: 180.0, overscan: 3 },
                        Model::local(Some(3)),
                        |_| {},
                        |i, ctx| {
                            let (sel, hov) = (ctx.selected.clone(), ctx.hover);
                            boxed()
                                .width(pct(100.0))
                                .height(px(24.0))
                                .padding_sides([0.0, 0.0, 0.0, 8.0])
                                .align(Align::Center)
                                .bg(move || if sel() { c(0x22c55eff) } else if hov.get() { c(0x1d4ed8ff) } else { c(0x18181bff) })
                                .radius(6.0)
                                .child(label(&format!("Worker {}", i + 1), 12.0, 0xf8fafcff))
                        },
                    )),
                ),
            )
        })),
        "interaction-focus" => std(Box::new(|| {
            frame(
                "Interaction · Focus visual",
                "Focused-state snapshot",
                panel(
                    Some("Focus ring"),
                    grow(),
                    b(180.0, 72.0).bg(c(0x18181bff)).border(Border { width: 2.0, color: c(0x22c55eff) }).radius(14.0).glow(Some(Glow { radius: 12.0, color: c(0x22c55eff), intensity: 68.0 })),
                ),
            )
        })),
        "interaction-hover" => mk(
            W,
            H,
            Box::new(|| {
                frame(
                    "Interaction · Hover",
                    "Pointer hover styles after movement",
                    panel(Some("Hover target"), grow(), b(180.0, 96.0).bg(c(0x1f2937ff)).radius(16.0).hover_bg(c(0x2563ebff)).hover_glow(Glow { radius: 14.0, color: c(0x38bdf8ff), intensity: 70.0 })),
                )
            }),
            Some(|app| hover(app, 72, 122)),
        ),
        "interaction-press" => mk(
            W,
            H,
            Box::new(|| {
                let pressed = create_signal(false);
                frame(
                    "Interaction · Press",
                    "State update after onPress",
                    panel(
                        Some("Press target"),
                        grow(),
                        b(180.0, 88.0)
                            .bg(move || if pressed.get() { c(0x22c55eff) } else { c(0x1f2937ff) })
                            .radius(16.0)
                            .on_press(move |_| pressed.set(true))
                            .justify(Justify::Center)
                            .align(Align::Center)
                            .child(text(move || (if pressed.get() { "Pressed" } else { "Waiting" }).to_owned()).size(14.0).color(c(0xf8fafcff))),
                    ),
                )
            }),
            Some(|app| click(app, 82, 126)),
        ),
        "theming-cards" => std(Box::new(|| {
            let one = |title: &str, desc: &str, body: &str, btn: El| {
                card().children((
                    card_header((card_title(title.to_owned()), card_description(desc.to_owned()))),
                    card_content(label(body, 13.0, 0xe4e4e7ff)),
                    card_footer(btn),
                ))
            };
            frame(
                "Theming · Cards",
                "Composed styled surfaces",
                row(16.0).children((
                    one("Deployment", "Production environment is healthy.", "Latency 31ms · Error rate 0.02%", button("Open").size(Size::Sm).into()),
                    one("Preview", "Branch preview is building.", "Commit 8a1f4b2 · ETA 12s", button("Inspect").size(Size::Sm).variant(Variant::Secondary).into()),
                )),
            )
        })),
        "theming-typography" => std(Box::new(|| {
            frame(
                "Theming · Typography",
                "Void typography primitives",
                panel(
                    Some("Copy scale"),
                    grow(),
                    col(8.0).children((
                        h1("Vexart Preview"),
                        h2("Engine status"),
                        lead("Pixel-native UI primitives running in the terminal."),
                        p("Typography tokens should stay consistent across documentation, overlays and dashboards."),
                        muted("Muted helper text for secondary metadata."),
                        small("Small print and auxiliary notes."),
                    )),
                ),
            )
        })),
        "app-framework" => std(Box::new(|| {
            boxed().width(px(W as f32)).height(px(H as f32)).class("bg-background p-4").children((
                boxed().class("rounded-xl border border-border bg-card p-4 shadow-lg").children((
                    text("@vexart/app").class("text-xl font-semibold text-foreground"),
                    text("Filesystem routes, className styles, Bun runtime.").class("mt-2 text-sm text-muted-foreground"),
                    boxed().class("mt-4 flex-row gap-3").children((
                        boxed().class("rounded-md bg-primary px-4 py-2").child(text("Home").class("text-sm font-medium text-primary-foreground")),
                        boxed().class("rounded-md border border-border bg-secondary px-4 py-2").child(text("Projects").class("text-sm font-medium text-secondary-foreground")),
                    )),
                )),
                boxed().class("mt-4 flex-row gap-3").children((
                    boxed().class("rounded-lg border border-border bg-muted p-3 w-44").children((
                        text("Route manifest").class("text-sm font-semibold text-foreground"),
                        text("app/page.tsx -> /").class("mt-2 text-xs text-muted-foreground"),
                        text("app/projects/[id]/page.tsx").class("mt-1 text-xs text-muted-foreground"),
                    )),
                    boxed().class("rounded-lg border border-ring bg-accent p-3 w-44").children((
                        text("Focus restore").class("text-sm font-semibold text-accent-foreground"),
                        text("router.push() queues route focus.").class("mt-2 text-xs text-muted-foreground"),
                    )),
                )),
            ))
        })),
        "grid-dashboard" => std(Box::new(grid_dashboard)),
        _ => None,
    }
}

fn grid_dashboard() -> El {
    let card = |el: El| el.bg(c(0x171b26ff)).border(Border { width: 1.0, color: c(0x30394dff) }).radius(8.0).padding(10.0);
    let header = card(boxed()).bg(c(0x111827ff)).border(Border { width: 1.0, color: c(0x3b82f6ff) }).grid_area("header").child(
        boxed().row().align(Align::Center).width(grow()).height(grow()).children((
            col(3.0).width(grow()).children((label("Grid dashboard", 17.0, 0xf8fafcff), label("v1.x beta · retained layout", 11.0, 0x93a4bfff))),
            b(76.0, 26.0).bg(c(0x123524ff)).border(Border { width: 1.0, color: c(0x2dd477ff) }).radius(6.0).justify(Justify::Center).align(Align::Center).child(label("ONLINE", 11.0, 0x8ef0b2ff)),
        )),
    );
    let nav = |t: &str, active: bool| {
        let e = boxed().width(grow()).height(px(30.0)).padding_xy(8.0, 0.0).radius(6.0).justify(Justify::Center).align(Align::Center);
        if active {
            e.bg(c(0x24314aff)).border(Border { width: 1.0, color: c(0x5b8defff) }).child(label(t, 11.0, 0xe6efffff))
        } else {
            e.border(Border { width: 1.0, color: c(0x30394dff) }).child(label(t, 11.0, 0x94a3b8ff))
        }
    };
    let side = card(boxed()).grid_area("sidebar").column().gap(8.0).children((
        label("Workspace", 12.0, 0xcbd5e1ff),
        nav("Overview", true),
        nav("Deployments", false),
        nav("Activity", false),
        boxed().width(grow()).height(grow()),
        label("3 collaborators", 10.0, 0x64748bff),
    ));
    let stat = |t: &str, v: &str, vc: u32, vs: f32| card(boxed()).bg(c(0x1a2334ff)).child(col(2.0).children((label(t, 10.0, 0x94a3b8ff), label(v, vs, vc))));
    let content = card(boxed())
        .grid_area("content")
        .bg(c(0x101522ff))
        .grid_columns(vec![Track::Repeat(vexart_rs::grid::Repeat::AutoFit, vec![Track::MinMax(vexart_rs::grid::Breadth::Px(96.0), vexart_rs::grid::Breadth::Fr(1.0))])])
        .grid_auto(vec![], vec![track_px(44.0)])
        .grid_gap(8.0, 8.0)
        .children((
            card(boxed()).bg(c(0x1b263bff)).grid_col(Line::At(1), Line::At(3)).child(boxed().row().align(Align::Center).width(grow()).height(grow()).children((
                col(2.0).width(grow()).children((label("Requests", 12.0, 0xe2e8f0ff), label("1,284", 18.0, 0x7dd3fcff))),
                label("+12.4%", 11.0, 0x4ade80ff),
            ))),
            stat("Latency", "31 ms", 0xf8fafcff, 14.0),
            stat("Errors", "0.08%", 0xfca5a5ff, 14.0),
            card(boxed()).bg(c(0x151d2dff)).grid_col(Line::At(1), Line::At(3)).child(boxed().row().align(Align::Center).width(grow()).height(grow()).gap(8.0).children((
                label("Environment", 10.0, 0x94a3b8ff),
                boxed()
                    .width(grow())
                    .height(px(24.0))
                    .bg(c(0x0d1422ff))
                    .border(Border { width: 1.0, color: c(0x3b4b66ff) })
                    .radius(5.0)
                    .padding_xy(8.0, 0.0)
                    .align(Align::Center)
                    .child(label("Production", 10.0, 0xe2e8f0ff)),
                b(48.0, 24.0).bg(c(0x1d4ed8ff)).radius(5.0).justify(Justify::Center).align(Align::Center).child(label("Apply", 10.0, 0xf8fafcff)),
            ))),
        ));
    let footer = boxed().grid_area("footer").row().align_self(Align::Center).align(Align::Center).gap(10.0).children((
        label("Updated just now", 10.0, 0x64748bff),
        boxed().width(grow()),
        label("Open inspector →", 10.0, 0x60a5faff),
    ));
    boxed()
        .width(px(W as f32))
        .height(px(H as f32))
        .grid_columns(vec![track_px(120.0), fr(1.0)])
        .grid_rows(vec![track_px(52.0), fr(1.0), track_px(28.0)])
        .grid_areas(&["header header", "sidebar content", "footer footer"])
        .grid_gap(12.0, 12.0)
        .padding(16.0)
        .bg(c(0x090d16ff))
        .children((header, side, content, footer))
}

// ---- rendering and comparing ----

/// Render a scene headlessly (after its interaction script) to RGBA. Each scene gets its own
/// thread: the global hooks (terminal size, focus, theme) belong to the first app of a thread.
pub fn render(name: &str) -> Option<(u32, u32, Vec<u8>, String)> {
    let name = name.to_owned();
    std::thread::spawn(move || render_here(&name)).join().expect("scene thread")
}

fn render_here(name: &str) -> Option<(u32, u32, Vec<u8>, String)> {
    let s = scene(name)?;
    let build = s.build;
    let mut app = App::new(
        vexart_rs::AppConfig { width: s.width, height: s.height, transport: vexart_core::TransportMode::Direct, presentation: vexart_rs::Presentation::Discard, ..vexart_rs::AppConfig::default() },
        build,
    )
    .expect("an adapter");
    app.update();
    if let Some(after) = s.after {
        after(&mut app);
    }
    let pixels = app.render_rgba().expect("render");
    Some((s.width, s.height, pixels, dump::layout_json(&app)))
}

/// The golden image of a scene, as RGBA. `VEXART_TS_SCENES` names a directory of fresh
/// TypeScript renders to use instead of the checked-in goldens.
pub fn reference(name: &str) -> Option<(u32, u32, Vec<u8>)> {
    let path = match std::env::var("VEXART_TS_SCENES") {
        Ok(dir) => format!("{dir}/{name}.png"),
        Err(_) => format!("{}/../../scripts/visual-test/references/{name}.png", env!("CARGO_MANIFEST_DIR")),
    };
    let img = image::open(path).ok()?.to_rgba8();
    Some((img.width(), img.height(), img.into_raw()))
}

/// Where the Rust-rendered snapshot of a scene lives (checked in, owned by this crate).
pub fn snapshot_path(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots").join(format!("{name}.png"))
}

/// Every scene the snapshots cover.
pub fn snapshot_names() -> Vec<&'static str> {
    NAMES.to_vec()
}

/// The checked-in snapshot of a scene, as RGBA.
pub fn snapshot(name: &str) -> Option<(u32, u32, Vec<u8>)> {
    let img = image::open(snapshot_path(name)).ok()?.to_rgba8();
    Some((img.width(), img.height(), img.into_raw()))
}

/// Write `pixels` as the snapshot of `name` (the bless path).
pub fn write_snapshot(name: &str, w: u32, h: u32, pixels: &[u8]) {
    use image::ImageEncoder;
    let path = snapshot_path(name);
    std::fs::create_dir_all(path.parent().expect("a directory")).expect("create tests/snapshots");
    let mut bytes = Vec::new();
    image::codecs::png::PngEncoder::new_with_quality(&mut bytes, image::codecs::png::CompressionType::Best, image::codecs::png::FilterType::Adaptive)
        .write_image(pixels, w, h, image::ExtendedColorType::Rgba8)
        .expect("encode the snapshot");
    std::fs::write(path, bytes).expect("write the snapshot");
}

/// Write `expected | actual | difference` side by side for a failing scene to `dir/<name>.png`
/// (the difference panel is black where the two agree and brighter the more they differ).
pub fn write_diff_image(dir: &std::path::Path, name: &str, w: u32, h: u32, expected: &[u8], actual: &[u8]) -> std::path::PathBuf {
    let (w, h) = (w as usize, h as usize);
    let mut out = vec![255u8; w * 3 * h * 4];
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) * 4;
            let (e, a) = (expected.get(i..i + 4), actual.get(i..i + 4));
            let (Some(e), Some(a)) = (e, a) else { continue };
            let d = (0..3).map(|c| e[c].abs_diff(a[c]) as u32).max().unwrap_or(0);
            let boost = (d * 4).min(255) as u8;
            for (panel, px) in [(0, [e[0], e[1], e[2], 255]), (1, [a[0], a[1], a[2], 255]), (2, [boost, 0, 0, 255])] {
                let o = (y * w * 3 + panel * w + x) * 4;
                out[o..o + 4].copy_from_slice(&px);
            }
        }
    }
    std::fs::create_dir_all(dir).expect("create the diff directory");
    let path = dir.join(format!("{name}.png"));
    image::save_buffer(&path, &out, (w * 3) as u32, h as u32, image::ColorType::Rgba8).expect("write the diff image");
    path
}

/// Mean absolute channel difference (0..255) and the share of pixels that differ by more than
/// `tol` in some channel.
pub fn diff(a: &[u8], b: &[u8], tol: u8) -> (f64, f64) {
    let (mut sum, mut over) = (0u64, 0usize);
    for (p, q) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
        let d = (0..3).map(|i| p[i].abs_diff(q[i])).collect::<Vec<_>>();
        sum += d.iter().map(|&v| v as u64).sum::<u64>();
        if d.iter().any(|&v| v > tol) {
            over += 1;
        }
    }
    let n = (a.len() / 4).max(1);
    (sum as f64 / (n * 3) as f64, over as f64 * 100.0 / n as f64)
}
