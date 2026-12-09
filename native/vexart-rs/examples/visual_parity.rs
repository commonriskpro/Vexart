//! Renders the effect scenes of `scripts/visual-test/scenes` headlessly for a side-by-side
//! comparison with the TypeScript goldens.
//!
//!   cargo run --release -p vexart-rs --example visual_parity -- OUTDIR

#[path = "common/png.rs"]
mod png_out;
use png_out::png;
use vexart_core::TransportMode;
use vexart_rs::style::*;
use vexart_rs::{boxed, text, App, AppConfig, El, Presentation};

const W: u32 = 420;
const H: u32 = 320;

fn frame(title: &str, subtitle: &str, body: El) -> El {
    boxed().width(W as f32).height(H as f32).bg(rgba(0x09090bff)).column().gap(12.0).padding(16.0).children((
        boxed().column().gap(4.0).children((text(title).color(rgba(0xf8fafcff)).size(18.0), text(subtitle).color(rgba(0x94a3b8ff)).size(12.0))),
        body,
    ))
}

fn panel(title: &str, w: Option<f32>, body: El) -> El {
    let p = boxed()
        .column()
        .gap(8.0)
        .padding(12.0)
        .bg(rgba(0x18181bff))
        .border(Border { width: 1.0, color: rgba(0x27272aff) })
        .radius(10.0)
        .children((text(title).color(rgba(0xe4e4e7ff)).size(13.0), body));
    match w {
        Some(w) => p.width(px(w)),
        None => p.grow(1.0),
    }
}

fn row3(a: El, b: El, c: El) -> El {
    boxed().row().gap(16.0).align(Align::Start).children((a, b, c))
}

fn scene(name: &str) -> El {
    let b = |w: f32, h: f32| boxed().width(px(w)).height(px(h));
    match name {
        "effects-shadow" => frame(
            "Effects · Shadows",
            "Single and multi-shadow rendering",
            row3(
                panel("Soft shadow", Some(120.0), b(88.0, 88.0).bg(rgba(0x22c55eff)).radius(16.0).shadow(Some(BoxShadow { dx: 0.0, dy: 12.0, blur: 20.0, color: rgba(0x00000066) }))),
                panel("Tall card", Some(120.0), b(88.0, 120.0).bg(rgba(0x2563ebff)).radius(16.0).shadow(Some(BoxShadow { dx: 0.0, dy: 10.0, blur: 18.0, color: rgba(0x020617aa) }))),
                panel(
                    "Multi-shadow",
                    Some(120.0),
                    b(88.0, 88.0).bg(rgba(0xf59e0bff)).radius(16.0).shadows(&[
                        BoxShadow { dx: 0.0, dy: 6.0, blur: 10.0, color: rgba(0x00000055) },
                        BoxShadow { dx: 0.0, dy: 16.0, blur: 24.0, color: rgba(0x7c2d1266) },
                    ]),
                ),
            ),
        ),
        "effects-glow" => frame(
            "Effects · Glow",
            "Outer glow and halo behavior",
            row3(
                panel("Teal glow", Some(120.0), b(88.0, 88.0).bg(rgba(0x0f172aff)).radius(18.0).glow(Some(Glow { radius: 18.0, color: rgba(0x2dd4bfff), intensity: 72.0 }))),
                panel("Purple glow", Some(120.0), b(88.0, 88.0).bg(rgba(0x111827ff)).radius(18.0).glow(Some(Glow { radius: 22.0, color: rgba(0xa78bfaff), intensity: 80.0 }))),
                panel(
                    "Glow + border",
                    Some(120.0),
                    b(88.0, 88.0).bg(rgba(0x09090bff)).radius(18.0).border(Border { width: 2.0, color: rgba(0xf43f5eff) }).glow(Some(Glow { radius: 16.0, color: rgba(0xf43f5eff), intensity: 68.0 })),
                ),
            ),
        ),
        "effects-gradient-linear" => {
            let g = |from: u32, to: u32, angle: f32| Some(LinearGradient { from: rgba(from), to: rgba(to), angle });
            frame(
                "Effects · Linear gradients",
                "Angles and color ramps",
                row3(
                    panel("90°", Some(120.0), b(88.0, 120.0).radius(16.0).gradient(g(0x0ea5e9ff, 0x1d4ed8ff, 90.0))),
                    panel("45°", Some(120.0), b(88.0, 120.0).radius(16.0).gradient(g(0x22c55eff, 0x14532dff, 45.0))),
                    panel("180°", Some(120.0), b(88.0, 120.0).radius(16.0).gradient(g(0xf59e0bff, 0x7c2d12ff, 180.0))),
                ),
            )
        }
        "effects-gradient-radial" => {
            let r = |from: u32, to: u32| Some(GradientFill::radial(rgba(from), rgba(to)));
            frame(
                "Effects · Radial gradients",
                "Center-to-edge color transitions",
                row3(
                    panel("Sky", None, b(88.0, 88.0).radius(18.0).fill(r(0x38bdf8ff, 0x0f172aff))),
                    panel("Emerald", None, b(88.0, 88.0).radius(18.0).fill(r(0x4ade80ff, 0x052e16ff))),
                    panel("Rose", None, b(88.0, 88.0).radius(18.0).fill(r(0xfb7185ff, 0x4c0519ff))),
                ),
            )
        }
        "effects-corner-radii" => frame(
            "Effects · Corner radii",
            "Per-corner radius composition",
            row3(
                panel("Uniform", Some(120.0), b(88.0, 88.0).bg(rgba(0x38bdf8ff)).radius(20.0)),
                panel("Top heavy", Some(120.0), b(88.0, 88.0).bg(rgba(0x22c55eff)).radii([28.0, 28.0, 6.0, 6.0])),
                panel("Diagonal", Some(120.0), b(88.0, 88.0).bg(rgba(0xf59e0bff)).radii([28.0, 6.0, 28.0, 6.0])),
            ),
        ),
        "effects-backdrop-blur" => frame(
            "Effects · Backdrop blur",
            "Glassmorphism over layered gradients",
            boxed()
                .height(px(220.0))
                .radius(18.0)
                .gradient(Some(LinearGradient { from: rgba(0x0f172aff), to: rgba(0x1d4ed8ff), angle: 30.0 }))
                .child(boxed().row().width(pct(100.0)).gap(16.0).padding(18.0).children({
                    let g = |bg: u32, blur: f32, bc: u32| {
                        boxed().grow(1.0).height(px(140.0)).bg(rgba(bg)).radius(18.0).border(Border { width: 1.0, color: rgba(bc) }).backdrop_blur(blur)
                    };
                    (g(0xffffff14, 8.0, 0xffffff24), g(0xffffff18, 14.0, 0xffffff2e), g(0xffffff10, 20.0, 0xffffff22))
                })),
        ),
        "effects-opacity" => frame(
            "Effects · Opacity",
            "Element-level alpha compositing",
            boxed().column().gap(12.0).children((
                panel(
                    "Opacity stack",
                    None,
                    boxed().row().gap(12.0).align(Align::Center).children((
                        b(88.0, 88.0).bg(rgba(0x2563ebff)).radius(16.0),
                        b(88.0, 88.0).bg(rgba(0x2563ebff)).radius(16.0).opacity(0.66),
                        b(88.0, 88.0).bg(rgba(0x2563ebff)).radius(16.0).opacity(0.33),
                    )),
                ),
                panel(
                    "Nested alpha",
                    None,
                    b(140.0, 80.0).bg(rgba(0x7c3aedff)).radius(16.0).opacity(0.75).align(Align::Center).justify(Justify::Center).child(b(80.0, 36.0).bg(rgba(0xf8fafcff)).radius(10.0).opacity(0.6)),
                ),
            )),
        ),
        "effects-transform-rotate" => {
            let t = |deg: f32| Some(Transform { rotate: deg, ..Transform::default() });
            frame(
                "Effects · Rotate transform",
                "Matrix-composed rotation",
                row3(
                    panel("-12°", Some(120.0), b(88.0, 88.0).bg(rgba(0x14b8a6ff)).radius(14.0).transform(t(-12.0))),
                    panel("18°", Some(120.0), b(88.0, 88.0).bg(rgba(0xf97316ff)).radius(14.0).transform(t(18.0))),
                    panel("32°", Some(120.0), b(88.0, 88.0).bg(rgba(0x8b5cf6ff)).radius(14.0).transform(t(32.0))),
                ),
            )
        }
        "effects-transform-scale" => frame(
            "Effects · Scale and skew",
            "Transform size changes without relayout",
            row3(
                panel("Scale 1.15", Some(120.0), b(88.0, 88.0).bg(rgba(0x2563ebff)).radius(14.0).transform(Some(Transform { scale: [1.15, 1.15], ..Transform::default() }))),
                panel("ScaleX/Y", Some(120.0), b(88.0, 88.0).bg(rgba(0x22c55eff)).radius(14.0).transform(Some(Transform { scale: [1.2, 0.8], ..Transform::default() }))),
                panel("Skew (unsupported)", Some(120.0), b(88.0, 88.0).bg(rgba(0xf43f5eff)).radius(14.0)),
            ),
        ),
        other => panic!("unknown scene {other}"),
    }
}

fn main() {
    let dir = std::env::args().nth(1).expect("OUTDIR");
    std::fs::create_dir_all(&dir).unwrap();
    for name in [
        "effects-shadow",
        "effects-glow",
        "effects-gradient-linear",
        "effects-gradient-radial",
        "effects-corner-radii",
        "effects-backdrop-blur",
        "effects-opacity",
        "effects-transform-rotate",
        "effects-transform-scale",
    ] {
        let mut app = App::new(
            AppConfig { width: W, height: H, transport: TransportMode::Direct, presentation: Presentation::Discard, ..AppConfig::default() },
            || scene(name),
        )
        .expect("adapter");
        let pixels = app.render_rgba().expect("render");
        png(&format!("{dir}/{name}.png"), &pixels, W as usize, H as usize, 1);
    }
}
