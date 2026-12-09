//! Every prop and effect of the frontend on a few small scenes, rendered headlessly to PNGs.
//!
//!   cargo run --release -p vexart-rs --example gallery -- OUTDIR
//!
//! Scenes: `a` (shapes, gradients, shadows, glow, borders, opacity), `b` (clipping, transforms,
//! backdrop blur, filters, rings, ellipsis, layout props), `c` (images, canvas).

#[path = "common/png.rs"]
mod png_out;

use png_out::png;
use vexart_core::TransportMode;
use vexart_rs::style::*;
use vexart_rs::{boxed, canvas, image, text, Alignment, Anchor, App, AppConfig, BackdropFilter, El, Fit, Placement, Presentation};

const BG: u32 = 0x0b0b10ff;
const PANEL: u32 = 0x1a1a24ff;

fn label(s: &str) -> El {
    text(s.to_owned()).size(11.0).color(rgba(0x9ca3afff))
}

fn cell(name: &str, body: El) -> El {
    boxed().column().gap(6.0).child(label(name)).child(body)
}

fn scene_a() -> El {
    let tile = || boxed().width(px(88.0)).height(px(60.0));
    boxed()
        .column()
        .width(Dim::Pct(100.0))
        .height(Dim::Pct(100.0))
        .padding(14.0)
        .gap(14.0)
        .bg(rgba(BG))
        .children((
            boxed().row().gap(14.0).children((
                cell(
                    "linear",
                    tile().radius(10.0).fill(Some(GradientFill { kind: GradientKind::Linear(45.0), from: rgba(0xf97316ff), to: rgba(0x8b5cf6ff) })),
                ),
                cell("radial", tile().radius(10.0).fill(Some(GradientFill::radial(rgba(0xfde047ff), rgba(0x7c3aedff))))),
                cell("conic", tile().radius(30.0).fill(Some(GradientFill::conic(rgba(0xef4444ff), rgba(0x3b82f6ff), 0.0)))),
                cell(
                    "per-corner",
                    tile().bg(rgba(0x22c55eff)).radii([24.0, 2.0, 24.0, 2.0]).border(Border { width: 2.0, color: rgba(0xffffffff) }),
                ),
                cell("opacity .4", boxed().width(px(88.0)).height(px(60.0)).radius(8.0).bg(rgba(0x38bdf8ff)).opacity(0.4)),
            )),
            boxed().row().gap(26.0).padding(10.0).children((
                cell(
                    "multi shadow",
                    tile().bg(rgba(PANEL)).radius(10.0).shadows(&[
                        BoxShadow { dx: 0.0, dy: 4.0, blur: 8.0, color: rgba(0x00000099) },
                        BoxShadow { dx: 0.0, dy: 14.0, blur: 24.0, color: rgba(0x6366f1aa) },
                    ]),
                ),
                cell("glow", tile().bg(rgba(PANEL)).radius(10.0).glow(Some(Glow { radius: 16.0, color: rgba(0x34d399ff), intensity: 80.0 }))),
                cell(
                    "border sides",
                    tile()
                        .bg(rgba(PANEL))
                        .border_left(4.0, rgba(0x60a5faff))
                        .border_bottom(2.0, rgba(0x60a5faff))
                        .padding(8.0)
                        .child(text("border in layout").size(11.0).color(rgba(0xe5e5e5ff))),
                ),
                cell(
                    "border insets",
                    boxed()
                        .bg(rgba(PANEL))
                        .border(Border { width: 6.0, color: rgba(0xf472b6ff) })
                        .child(boxed().width(px(76.0)).height(px(48.0)).bg(rgba(0x0f172aff))),
                ),
            )),
            boxed().row().gap(14.0).children((
                cell(
                    "ellipsis",
                    boxed().width(px(150.0)).padding(6.0).bg(rgba(PANEL)).radius(6.0).child(
                        text("a very long title that does not fit its box").size(12.0).color(rgba(0xe5e5e5ff)).ellipsis(true),
                    ),
                ),
                cell(
                    "margin / min / max / self",
                    boxed().row().height(px(60.0)).width(px(230.0)).bg(rgba(PANEL)).radius(6.0).children((
                        boxed().width(px(40.0)).height(px(20.0)).margin(6.0).bg(rgba(0xf59e0bff)),
                        boxed().grow(1.0).max_width(70.0).height(px(20.0)).align_self(Align::End).bg(rgba(0x10b981ff)),
                        boxed().min_width(50.0).height(px(30.0)).align_self(Align::Center).bg(rgba(0xec4899ff)),
                    )),
                ),
            )),
        ))
}

fn stripes() -> El {
    boxed()
        .row()
        .width(Dim::Pct(100.0))
        .height(Dim::Pct(100.0))
        .children((
            boxed().grow(1.0).bg(rgba(0xef4444ff)),
            boxed().grow(1.0).bg(rgba(0xf59e0bff)),
            boxed().grow(1.0).bg(rgba(0x22c55eff)),
            boxed().grow(1.0).bg(rgba(0x3b82f6ff)),
            boxed().grow(1.0).bg(rgba(0xa855f7ff)),
        ))
}

fn scene_b() -> El {
    let rows = || {
        (0..12).fold(boxed().column().padding(6.0).gap(4.0), |c, i| {
            c.child(
                boxed()
                    .height(px(22.0))
                    .padding_xy(8.0, 0.0)
                    .align(Align::Center)
                    .bg(rgba(if i % 2 == 0 { 0x3b82f6ff } else { 0xf43f5eff }))
                    .child(text(format!("row {i}")).size(11.0).color(rgba(0xffffffff))),
            )
        })
    };
    boxed()
        .column()
        .width(Dim::Pct(100.0))
        .height(Dim::Pct(100.0))
        .padding(14.0)
        .gap(14.0)
        .bg(rgba(BG))
        .children((
            boxed().row().gap(24.0).children((
                cell(
                    "rounded clip + scroll",
                    boxed()
                        .width(px(110.0))
                        .height(px(80.0))
                        .radius(24.0)
                        .bg(rgba(0x111827ff))
                        .border(Border { width: 1.0, color: rgba(0x374151ff) })
                        .scroll_y()
                        .scroll_offset([0.0, 30.0])
                        .child(rows()),
                ),
                cell(
                    "rotate 12 + scale",
                    boxed().width(px(110.0)).height(px(80.0)).child(
                        boxed()
                            .width(px(80.0))
                            .height(px(50.0))
                            .margin(14.0)
                            .radius(8.0)
                            .fill(Some(GradientFill { kind: GradientKind::Linear(0.0), from: rgba(0xf97316ff), to: rgba(0xec4899ff) }))
                            .transform(Some(Transform { rotate: 12.0, scale: [1.15, 1.15], ..Transform::default() }))
                            .child(text("rotated").size(13.0).color(rgba(0xffffffff))),
                    ),
                ),
                cell(
                    "grayscale filter",
                    boxed().width(px(110.0)).height(px(80.0)).child(
                        boxed()
                            .width(px(110.0))
                            .height(px(80.0))
                            .filter(Some(BackdropFilter { grayscale: 100.0, ..BackdropFilter::IDENTITY }))
                            .child(stripes()),
                    ),
                ),
                cell(
                    "focus ring",
                    boxed()
                        .padding_xy(14.0, 8.0)
                        .radius(8.0)
                        .bg(rgba(PANEL))
                        .focus_ring(rgba(0x60a5faff), 2.0, 2.0)
                        .focusable()
                        .child(text("focused").size(12.0).color(rgba(0xe5e5e5ff))),
                ),
            )),
            cell(
                "backdrop blur (glass)",
                boxed().width(px(420.0)).height(px(110.0)).child(
                    boxed()
                        .width(px(420.0))
                        .height(px(110.0))
                        .child(stripes())
                        .child(
                            boxed()
                                .absolute(40.0, 22.0)
                                .width(px(220.0))
                                .height(px(66.0))
                                .radius(16.0)
                                .bg(rgba(0xffffff33))
                                .border(Border { width: 1.0, color: rgba(0xffffff66) })
                                .padding(10.0)
                                .backdrop_blur(10.0)
                                .child(text("glass panel").size(14.0).color(rgba(0xffffffff))),
                        ),
                ),
            ),
        ))
}

/// A 120x60 test picture: a diagonal colour ramp with a white frame.
fn make_picture(path: &str) {
    let mut img = ::image::RgbaImage::new(120, 60);
    for (x, y, p) in img.enumerate_pixels_mut() {
        let edge = x < 3 || y < 3 || x >= 117 || y >= 57;
        *p = if edge { ::image::Rgba([255, 255, 255, 255]) } else { ::image::Rgba([(x * 2) as u8, (y * 4) as u8, 200, 255]) };
    }
    img.save(path).expect("write picture");
}

fn scene_c(picture: String) -> El {
    let (p1, p2, p3, p4) = (picture.clone(), picture.clone(), picture.clone(), picture);
    boxed().column().gap(14.0).padding(16.0).bg(rgba(BG)).children((
        boxed().row().gap(14.0).children((
            cell("contain 70x70", boxed().bg(rgba(PANEL)).child(image(p1).width(px(70.0)).height(px(70.0)).fit(Fit::Contain))),
            cell("cover 70x70", boxed().bg(rgba(PANEL)).child(image(p2).width(px(70.0)).height(px(70.0)).fit(Fit::Cover))),
            cell("fill 70x70", boxed().bg(rgba(PANEL)).child(image(p3).width(px(70.0)).height(px(70.0)).fit(Fit::Fill))),
            cell("rounded 24", boxed().bg(rgba(PANEL)).child(image(p4).width(px(70.0)).height(px(70.0)).radius(24.0).fit(Fit::Cover))),
        )),
        cell(
            "canvas 200x60 (sine + dots)",
            canvas(200, 60, |pm| {
                pm.clear(rgba(0x14141eff));
                let mut prev = (0.0, 30.0);
                for x in 0..200 {
                    let y = 30.0 + (x as f32 / 12.0).sin() * 20.0;
                    pm.line(prev.0, prev.1, x as f32, y, 2.0, rgba(0x34d399ff));
                    prev = (x as f32, y);
                }
                for i in 0..8 {
                    pm.fill_circle(12.0 + i as f32 * 24.0, 50.0, 4.0, rgba(0xf59e0bff));
                }
            })
            .width(px(200.0))
            .height(px(60.0)),
        ),
        boxed().width(px(120.0)).height(px(26.0)).radius(6.0).bg(rgba(0x3b82f6ff)).child(text("anchor".to_owned()).color(rgba(0xffffffff)).size(12.0)).child(
            boxed()
                .padding_xy(8.0, 4.0)
                .radius(4.0)
                .bg(rgba(0x171717f2))
                .border(Border { width: 1.0, color: rgba(0x404040ff) })
                .child(text("portal below, centred".to_owned()).size(12.0).color(rgba(0xe5e5e5ff)))
                .portal(Anchor::Point(300.0, 238.0), Placement::Below, Alignment::Center, 6.0),
        ),
    ))
}

fn render(dir: &str, name: &str, w: u32, h: u32, scene: fn() -> El, focus_first: bool) {
    let mut app = App::new(
        AppConfig { width: w, height: h, transport: TransportMode::Direct, presentation: Presentation::Discard, ..AppConfig::default() },
        scene,
    )
    .expect("app");
    if focus_first {
        app.update();
        let mut order = Vec::new();
        app.tree().focus_order(&mut order);
        app.set_focus(order.first().copied());
    }
    app.update();
    assert!(app.wait_media(5000), "images decoded");
    let rgba = app.render_rgba().expect("render");
    png(&format!("{dir}/{name}.png"), &rgba, w as usize, h as usize, 1);
    println!("{name}: {} surfaces, {} segments", app.paint().surfaces, app.paint().segments().len());
}

fn render_boxed(dir: &str, name: &str, w: u32, h: u32, scene: Box<dyn FnOnce() -> El>) {
    let mut app = App::new(
        AppConfig { width: w, height: h, transport: TransportMode::Direct, presentation: Presentation::Discard, ..AppConfig::default() },
        scene,
    )
    .expect("app");
    app.update();
    assert!(app.wait_media(5000), "images decoded");
    let rgba = app.render_rgba().expect("render");
    png(&format!("{dir}/{name}.png"), &rgba, w as usize, h as usize, 1);
    println!("{name}: {} surfaces, {} segments", app.paint().surfaces, app.paint().segments().len());
}

fn main() {
    let dir = std::env::args().nth(1).expect("OUTDIR");
    std::fs::create_dir_all(&dir).unwrap();
    render(&dir, "a", 560, 330, scene_a, false);
    render(&dir, "b", 560, 330, scene_b, true);
    let picture = format!("{dir}/picture.png");
    make_picture(&picture);
    let scene = move || scene_c(picture.clone());
    render_boxed(&dir, "c", 560, 330, Box::new(scene));
    let _ = std::fs::remove_file(format!("{dir}/picture.png"));
}
