//! Partial emission differential test: for scripted mutation sequences on the example scenes, the
//! retained target after a partial recomposition must be byte-identical to a full repaint.
//!
//! Each scenario runs twice with the same script, once presenting whole frames (the default) and
//! once with `AppConfig::partial_emit` on, and compares the presented pixels after every step.
//! The partial run must also really use the partial path (frames that recompose only damaged
//! rectangles, frames that touch nothing), or the comparison would prove nothing.
//!
//! Needs a real adapter: `cargo test -p vexart-rs --features gpu-tests --test partial_emit`.
#![cfg(feature = "gpu-tests")]
// The examples are included as they are; two of them load `common/png.rs`.
#![allow(dead_code, unused_imports, clippy::duplicate_mod)]

#[path = "../examples/dashboard.rs"]
mod dashboard;
#[path = "../examples/interactive.rs"]
mod interactive;
#[path = "../examples/showcase.rs"]
mod showcase;

use std::cell::Cell;
use vexart_core::{DamagePolicy, PartialEmit, Recomposed, TransportMode};
use vexart_rs::reactive::{create_signal, Signal};
use vexart_rs::style::*;
use vexart_rs::{boxed, text, App, AppConfig, Presentation};

/// Run `f` on a thread of its own: the reactive runtime and the hooks are thread-local, and two
/// apps one after the other on the same thread would share (and dispose) them.
fn fresh<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::spawn(f).join().expect("scenario thread")
}

/// What a run recorded after each step.
#[derive(Default)]
struct Run {
    frames: Vec<Vec<u8>>,
    kinds: Vec<Option<Recomposed>>,
    damaged: Vec<u64>,
}

impl Run {
    /// Run the frame and record the presented pixels and how the frame was recomposed.
    fn step(&mut self, app: &mut App) {
        let times = app.frame().expect("frame");
        self.kinds.push(times.as_ref().and_then(|t| t.recomposed));
        self.damaged.push(times.map_or(0, |t| t.damaged_px));
        self.frames.push(app.presented_rgba().expect("presented pixels"));
    }
}

fn config(w: u32, h: u32, partial: bool) -> AppConfig {
    config_with(w, h, partial.then(PartialEmit::default).map(|p| PartialEmit { probe: false, ..p }))
}

/// A policy that always prefers patches, to exercise them on scenes the cost model would send whole.
fn always_patch() -> PartialEmit {
    PartialEmit { probe: false, policy: DamagePolicy { full_pixel_ps: u32::MAX, ..DamagePolicy::default() } }
}

fn config_with(w: u32, h: u32, partial_emit: Option<PartialEmit>) -> AppConfig {
    AppConfig {
        width: w,
        height: h,
        transport: TransportMode::Direct,
        presentation: Presentation::Discard,
        // No terminal answers a probe here; the recomposition does not depend on it.
        partial_emit,
        ..AppConfig::default()
    }
}

/// Compare `full` and `part` step by step; on the first difference say where.
fn assert_same(name: &str, w: u32, full: &Run, part: &Run) {
    assert_eq!(full.frames.len(), part.frames.len(), "{name}: step count");
    for (i, (a, b)) in full.frames.iter().zip(&part.frames).enumerate() {
        if a == b {
            continue;
        }
        let diff: Vec<usize> = (0..a.len() / 4).filter(|&p| a[p * 4..p * 4 + 4] != b[p * 4..p * 4 + 4]).collect();
        let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
        for &p in &diff {
            let (x, y) = (p as u32 % w, p as u32 / w);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
        for &p in diff.iter().take(8) {
            eprintln!("  px ({},{}) full {:?} part {:?}", p as u32 % w, p as u32 / w, &a[p * 4..p * 4 + 4], &b[p * 4..p * 4 + 4]);
        }
        panic!(
            "{name}: step {i} ({:?}, damaged {} px) differs from a full repaint in {} pixels, bounding box ({x0},{y0})-({x1},{y1})",
            part.kinds[i],
            part.damaged[i],
            diff.len()
        );
    }
}

/// The partial run must have used each of the paths a frontend relies on.
fn assert_exercised(name: &str, part: &Run) {
    let count = |k: Recomposed| part.kinds.iter().filter(|&&x| x == Some(k)).count();
    eprintln!("{name}: {} damaged, {} full, {} unchanged of {} frames", count(Recomposed::Damaged), count(Recomposed::Full), count(Recomposed::Unchanged), part.kinds.len());
    if std::env::var_os("VEXART_TEST_VERBOSE").is_some() {
        eprintln!("{name}: {:?}", part.kinds.iter().zip(&part.damaged).collect::<Vec<_>>());
    }
    if matches!(name, "heavy-bg" | "long-list" | "dashboard") {
        // These scenes change most of the screen every frame: whole frames are the right answer.
        return;
    }
    assert!(count(Recomposed::Damaged) > 0, "{name}: no frame recomposed only its damage ({} full, {} unchanged)", count(Recomposed::Full), count(Recomposed::Unchanged));
    assert!(count(Recomposed::Full) >= 1, "{name}: the first frame is whole");
}

// ---- dashboard -------------------------------------------------------------------------------

fn dashboard_run(partial: Option<PartialEmit>, scene: &str, steps: usize) -> Run {
    use dashboard::*;
    let (w, h) = (960u32, 540u32);
    let tick_cell = std::cell::Cell::new(None::<Signal<u32>>);
    let lines_cell = std::cell::RefCell::new(Vec::<Signal<String>>::new());
    let mut app = App::new(config_with(w, h, partial), || match scene {
        "text-heavy" => {
            let sigs: Vec<Signal<String>> = (0..TEXT_LINES).map(|i| create_signal(line_value(i, 0))).collect();
            let el = text_heavy(w, h, &sigs);
            *lines_cell.borrow_mut() = sigs;
            el
        }
        "heavy-bg" | "long-list" => {
            let tick = create_signal(0u32);
            tick_cell.set(Some(tick));
            if scene == "heavy-bg" { heavy_bg(w, h, tick) } else { long_list(w, h, tick) }
        }
        _ => {
            let tick = create_signal(0u32);
            tick_cell.set(Some(tick));
            dashboard(w, h, Some(tick))
        }
    })
    .expect("adapter");
    let lines = lines_cell.into_inner();
    let tick = tick_cell.get();
    let mut run = Run::default();
    run.step(&mut app);
    for n in 1..=steps {
        app.in_root(|| {
            if scene == "text-heavy" {
                let line = n % TEXT_LINES;
                lines[line].set(line_value(line, n + 1));
            } else if let Some(tick) = tick {
                tick.set(n as u32);
            }
        });
        run.step(&mut app);
        // A frame with nothing to do changes nothing.
        run.step(&mut app);
    }
    run
}

#[test]
fn test_dashboard_scenes_partial_equals_full() {
    let by_cost = || Some(PartialEmit { probe: false, ..PartialEmit::default() });
    for scene in ["dashboard", "text-heavy", "heavy-bg", "long-list"] {
        let full = fresh(move || dashboard_run(None, scene, 10));
        let part = fresh(move || dashboard_run(by_cost(), scene, 10));
        assert_same(scene, 960, &full, &part);
        assert_exercised(scene, &part);
    }
}

/// The dashboard's damage is over half the frame, so under the cost model it is sent whole (see
/// `assert_exercised`). Forcing patches on it (many rectangles, 55 % of the frame) is the case that
/// found text whose lines wrap past a box shorter than them: see `test_text_taller_than_its_box_*`.
#[test]
fn test_dashboard_with_patches_forced_equals_full() {
    let full = fresh(move || dashboard_run(None, "dashboard", 10));
    let forced = fresh(move || dashboard_run(Some(always_patch()), "dashboard", 10));
    assert_same("dashboard (patches forced)", 960, &full, &forced);
    assert_exercised("dashboard (patches forced)", &forced);
}

// ---- interactive -----------------------------------------------------------------------------

fn interactive_run(partial: bool) -> Run {
    use interactive::*;
    let (mut app, m) = build(config(640, 400, partial));
    let mut run = Run::default();
    run.step(&mut app);
    // Scroll the list, hover rows, press + and -, type into the field, select an item, tick.
    for _ in 0..3 {
        app.feed(&sgr(65, 100, 200, true));
        run.step(&mut app);
    }
    for (x, y) in [(100, 100), (100, 130), (60, 250), (372, 96), (400, 190), (500, 300)] {
        app.feed(&sgr(35, x, y, true));
        run.step(&mut app);
    }
    for _ in 0..3 {
        app.feed(&sgr(0, 372, 96, true));
        app.feed(&sgr(0, 372, 96, false));
        run.step(&mut app);
    }
    app.feed(&sgr(0, 400, 190, true));
    app.feed(&sgr(0, 400, 190, false));
    run.step(&mut app);
    for ch in b"vexart" {
        app.feed(&[*ch]);
        run.step(&mut app);
    }
    app.feed(&sgr(0, 60, 120, true));
    app.feed(&sgr(0, 60, 120, false));
    run.step(&mut app);
    app.feed(b"\t");
    run.step(&mut app);
    for n in 1..6 {
        app.in_root(|| m.clock.set(n));
        run.step(&mut app);
    }
    for _ in 0..3 {
        app.feed(&sgr(64, 100, 200, true));
        run.step(&mut app);
    }
    // A resize forgets everything: the next frame is whole and still right.
    app.resize(600, 380).expect("resize");
    run.step(&mut app);
    app.feed(&sgr(35, 200, 100, true));
    run.step(&mut app);
    run
}

#[test]
fn test_interactive_partial_equals_full() {
    let full = fresh(|| interactive_run(false));
    let part = fresh(|| interactive_run(true));
    assert_same("interactive", 640, &full, &part);
    assert_exercised("interactive", &part);
}

// ---- showcase --------------------------------------------------------------------------------

fn showcase_run(partial: bool) -> Run {
    use showcase::*;
    let (w, h) = (1280u32, 800u32);
    let (mut app, tab) = build(w, h, Presentation::Discard, partial.then_some(PartialEmit { probe: false, ..PartialEmit::default() }));
    let mut run = Run::default();
    run.step(&mut app);
    for i in [1usize, 2, 3, 4, 5, 0] {
        app.in_root(|| tab.set(i));
        run.step(&mut app);
        // Pointer moves over the tab: hover repaints a few widgets.
        for (x, y) in [(84, 76), (440, 76), (200, 300), (700, 400)] {
            app.feed(format!("\x1b[<35;{};{}M", x + 1, y + 1).as_bytes());
            run.step(&mut app);
        }
    }
    // Overlays: dialog, dropdown, toast (portals, backdrops, shadows).
    app.in_root(|| tab.set(4));
    run.step(&mut app);
    click(&mut app, 100, 197);
    run.step(&mut app);
    app.feed(b"\x1b");
    run.step(&mut app);
    click(&mut app, 100, 348);
    run.step(&mut app);
    app.feed(b"\x1b");
    run.step(&mut app);
    click(&mut app, 85, 481);
    run.step(&mut app);
    // Keyboard: focus moves, then the theme toggle repaints everything.
    for _ in 0..4 {
        app.feed(b"\t");
        run.step(&mut app);
    }
    app.feed(b"t");
    run.step(&mut app);
    // Mouse wheel over content.
    for _ in 0..3 {
        app.feed(format!("\x1b[<65;{};{}M", 401, 301).as_bytes());
        run.step(&mut app);
    }
    run
}

#[test]
fn test_showcase_partial_equals_full() {
    let full = fresh(|| showcase_run(false));
    let part = fresh(|| showcase_run(true));
    assert_same("showcase", 1280, &full, &part);
    assert_exercised("showcase", &part);
}

// ---- effects -----------------------------------------------------------------------------------

/// Everything that paints outside its box or reads what is below it, each driven by one signal:
/// a moving box with shadow and glow, a rotating gradient box, a filtered subtree, a group
/// opacity, a rounded clip with a scrolled child, a canvas that is redrawn, a stack whose order
/// flips, a node that comes and goes, and a blurred glass panel over bars that change colour.
fn effects_run(partial: bool) -> Run {
    use vexart_rs::style::*;
    use vexart_rs::{boxed, canvas, px, rgba, text, BackdropFilter, El};
    let (w, h) = (520u32, 380u32);
    let cell = std::cell::RefCell::new(None::<Vec<Signal<u32>>>);
    let mut app = App::new(config(w, h, partial), || {
        let sigs: Vec<Signal<u32>> = (0..10).map(|_| create_signal(0u32)).collect();
        let (sb, sm, sr, sf, so, sc, sp, sz, sh, sl) = (sigs[0], sigs[1], sigs[2], sigs[3], sigs[4], sigs[5], sigs[6], sigs[7], sigs[8], sigs[9]);
        *cell.borrow_mut() = Some(sigs);
        let bars = boxed().row().width(px(300.0)).height(px(80.0)).children((
            boxed().width(px(100.0)).height(px(80.0)).bg(move || rgba(0x3b82f6ff ^ (sb.get().wrapping_mul(0x01010100) & 0x00ffff00))),
            boxed().width(px(100.0)).height(px(80.0)).bg(rgba(0xf43f5eff)),
            boxed().width(px(100.0)).height(px(80.0)).bg(move || rgba(if sb.get() % 2 == 0 { 0x22c55eff } else { 0xeab308ff })),
        ));
        let glass = boxed()
            .absolute(40.0, 14.0)
            .width(px(200.0))
            .height(px(52.0))
            .radius(14.0)
            .bg(rgba(0xffffff22))
            .backdrop_blur(8.0)
            .child(text("glass").size(14.0).color(rgba(0xffffffff)));
        let mover = boxed()
            .row()
            .width(px(300.0))
            .height(px(60.0))
            .child(
                boxed()
                    .width(px(44.0))
                    .height(px(36.0))
                    .margins(move || [10.0, 0.0, 10.0, 4.0 + (sm.get() as f32) * 9.0])
                    .radius(10.0)
                    .bg(rgba(0x6366f1ff))
                    .shadow(Some(BoxShadow { dx: 3.0, dy: 5.0, blur: 14.0, color: rgba(0x000000aa) }))
                    .glow(move || Some(Glow { radius: 6.0 + (sm.get() as f32), color: rgba(0x34d399ff), intensity: 70.0 })),
            );
        let rotating = boxed().width(px(110.0)).height(px(80.0)).child(
            boxed()
                .width(px(70.0))
                .height(px(44.0))
                .margin(14.0)
                .radius(8.0)
                .fill(Some(GradientFill { kind: GradientKind::Linear(30.0), from: rgba(0xf97316ff), to: rgba(0xec4899ff) }))
                .transform(move || Some(Transform { rotate: (sr.get() as f32) * 11.0, scale: [1.0 + (sr.get() as f32) * 0.03, 1.0], ..Transform::default() }))
                .child(text("spin").size(13.0).color(rgba(0xffffffff))),
        );
        let filtered = boxed()
            .width(px(110.0))
            .height(px(60.0))
            .filter(move || Some(BackdropFilter { grayscale: ((sf.get() as f32) * 10.0).min(100.0), ..BackdropFilter::IDENTITY }))
            .child(boxed().row().children((
                boxed().width(px(55.0)).height(px(60.0)).bg(rgba(0xef4444ff)),
                boxed().width(px(55.0)).height(px(60.0)).bg(rgba(0x3b82f6ff)),
            )));
        let faded = boxed()
            .width(px(110.0))
            .height(px(60.0))
            .bg(rgba(0x1f2937ff))
            .opacity(move || 1.0 - ((so.get() as f32) % 8.0) / 10.0)
            .child(text("group").size(14.0).color(rgba(0xffffffff)))
            .child(boxed().width(px(30.0)).height(px(30.0)).bg(rgba(0xfacc15ff)));
        let clip = boxed()
            .width(px(110.0))
            .height(px(80.0))
            .radius(24.0)
            .bg(rgba(0x111827ff))
            .scroll_y()
            .scroll_offset(move || [0.0, (sc.get() as f32) * 6.0])
            .child((0..12).fold(boxed().column().padding(6.0).gap(4.0), |c, i| {
                c.child(boxed().height(px(22.0)).bg(rgba(if i % 2 == 0 { 0x3b82f6ff } else { 0xf43f5eff })).child(text(format!("row {i}")).size(11.0).color(rgba(0xffffffff))))
            }));
        let picture = canvas(90, 50, move |pm| {
            let k = sp.get() as usize;
            for (i, px_) in pm.rgba.chunks_exact_mut(4).enumerate() {
                let (x, y) = (i % 90, i / 90);
                let on = (x + y + k * 3) % 17 < 8;
                px_.copy_from_slice(&if on { [0x22, 0xd3, 0xee, 0xff] } else { [0x0f, 0x17, 0x2a, 0xff] });
            }
        })
        .width(px(90.0))
        .height(px(50.0));
        let flipping = boxed().width(px(120.0)).height(px(70.0)).children((
            boxed().absolute(0.0, 0.0).width(px(70.0)).height(px(50.0)).bg(rgba(0xef4444ff)).z(move || (sz.get() % 2) as i32),
            boxed().absolute(30.0, 20.0).width(px(70.0)).height(px(50.0)).bg(rgba(0x3b82f6ff)).z(move || ((sz.get() + 1) % 2) as i32),
        ));
        let blinking = boxed().width(px(60.0)).height(px(40.0)).bg(rgba(0xa855f7ff)).hidden(move || sh.get() % 3 == 0);
        let label = text(move || format!("frame {}", sl.get())).size(16.0).color(rgba(0xfafafaff));
        boxed().column().width(px(w as f32)).height(px(h as f32)).bg(rgba(0x0a0a0aff)).padding(10.0).gap(10.0).children((
            boxed().width(px(300.0)).height(px(80.0)).children((bars, glass)),
            mover,
            boxed().row().gap(12.0).children((rotating, filtered, faded, clip)),
            boxed().row().gap(12.0).children((picture, flipping, blinking, label)),
        )) as El
    })
    .expect("adapter");
    let sigs = cell.borrow().clone().unwrap();
    let mut run = Run::default();
    run.step(&mut app);
    // One effect changes per frame, three rounds; then one frame changes two at once, then all
    // of them are undone.
    for k in 1..=30u32 {
        app.in_root(|| sigs[k as usize % 10].set(k));
        run.step(&mut app);
    }
    app.in_root(|| {
        sigs[0].set(77);
        sigs[7].set(78);
    });
    run.step(&mut app);
    app.in_root(|| sigs.iter().for_each(|s| s.set(0)));
    run.step(&mut app);
    run
}

#[test]
fn test_effects_partial_equals_full() {
    let full = fresh(|| effects_run(false));
    let part = fresh(|| effects_run(true));
    assert_same("effects", 520, &full, &part);
    assert_exercised("effects", &part);
}

// ---- API contract ----------------------------------------------------------------------------

#[test]
fn test_partial_emission_is_off_by_default_and_frames_are_drawn_on_the_presented_target() {
    assert!(AppConfig::default().partial_emit.is_none());
    let mut app = App::new(config(128, 64, false), || vexart_rs::boxed().width(vexart_rs::px(128.0)).height(vexart_rs::px(64.0)).bg(vexart_rs::rgba(0x336699ff))).expect("adapter");
    let times = app.frame().unwrap().expect("first frame");
    assert_eq!(times.recomposed, None);
    assert_eq!(times.damaged_px, 0);
}

/// Frames whose damage is past the policy's threshold are painted straight onto the presented
/// target (no scene target, no recomposition), and the frame after one is a patch again, not a
/// whole recomposition. Across every transition between the two paths the presented target is
/// byte-identical to the mode off.
#[test]
fn test_whole_and_patched_frames_interleave_byte_identically() {
    use vexart_rs::{boxed, px, rgba, text};
    let (w, h) = (320u32, 200u32);
    let run = |partial: bool| {
        fresh(move || {
            let cell = std::cell::Cell::new(None::<(Signal<u32>, Signal<u32>)>);
            let mut app = App::new(config(w, h, partial), || {
                let (wash, tick) = (create_signal(0u32), create_signal(0u32));
                cell.set(Some((wash, tick)));
                boxed()
                    .column()
                    .width(px(w as f32))
                    .height(px(h as f32))
                    .bg(move || rgba(0x102030ff + wash.get() * 0x01010100))
                    .padding(8.0)
                    .child(boxed().width(px(90.0)).height(px(24.0)).bg(move || rgba(0xaa5500ff ^ (tick.get() * 0x00030100))).child(text(move || format!("n {}", tick.get())).size(14.0)))
            })
            .expect("adapter");
            let (wash, tick) = cell.get().unwrap();
            let mut run = Run::default();
            run.step(&mut app);
            // Small, small, whole-screen, small, small, whole, whole, small, whole, small.
            for (i, big) in [false, false, true, false, false, true, true, false, true, false].into_iter().enumerate() {
                app.in_root(|| if big { wash.set(i as u32 + 1) } else { tick.set(i as u32 + 1) });
                run.step(&mut app);
            }
            run
        })
    };
    let (full, part) = (run(false), run(true));
    assert_same("interleave", w, &full, &part);
    use Recomposed::{Damaged as D, Full as F};
    let expected: Vec<_> = [F, D, D, F, D, D, F, F, D, F, D].into_iter().map(Some).collect();
    assert_eq!(part.kinds, expected, "damaged: {:?}", part.damaged);
}

/// The environment decides for `AppConfig::from_env`: on by default behind the probe, `force`
/// without it, `0|false|off` opt out. `AppConfig::default()` never reads it. (The one test of
/// this binary that touches the environment.)
#[test]
fn test_from_env_turns_partial_emission_on_by_default() {
    let read = |value: Option<&str>| {
        match value {
            Some(value) => std::env::set_var("VEXART_PARTIAL_EMIT", value),
            None => std::env::remove_var("VEXART_PARTIAL_EMIT"),
        }
        (AppConfig::default().partial_emit, AppConfig::from_env().partial_emit)
    };
    let (default, unset) = read(None);
    assert!(default.is_none(), "the pure default stays off");
    assert_eq!(unset, Some(PartialEmit::default()), "unset: on, behind the probe");
    assert_eq!(read(Some("1")).1, Some(PartialEmit::default()));
    assert_eq!(read(Some("force")).1.map(|p| p.probe), Some(false));
    for off in ["0", "false", "off"] {
        let (default, opted_out) = read(Some(off));
        assert!(default.is_none() && opted_out.is_none(), "{off}");
    }
    std::env::remove_var("VEXART_PARTIAL_EMIT");
}

#[test]
fn test_a_frame_that_repaints_the_same_pixels_recomposes_nothing() {
    use vexart_rs::{boxed, px, rgba};
    let mut app = App::new(config(128, 64, true), || {
        // Hovering marks the box paint-dirty, but its hover colour is its colour.
        boxed().width(px(128.0)).height(px(64.0)).bg(rgba(0x336699ff)).hover_bg(rgba(0x336699ff))
    })
    .expect("adapter");
    assert_eq!(app.frame().unwrap().unwrap().recomposed, Some(Recomposed::Full));
    app.feed(b"\x1b[<35;20;20M");
    let second = app.frame().unwrap().expect("the hover made the frame paint-dirty");
    assert_eq!(second.recomposed, Some(Recomposed::Unchanged), "same footprint: nothing is redone");
    assert_eq!(second.payload_bytes, 0, "and nothing is sent");
}

// ---- what reaches the terminal ------------------------------------------------------------------

/// A sink the test can read back.
#[derive(Clone, Default)]
struct Capture(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Capture {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(data);
        Ok(data.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn test_partial_frames_send_patches_and_unchanged_frames_send_nothing() {
    use vexart_rs::{boxed, px, rgba, text};
    let capture = Capture::default();
    let mut app = App::new(
        AppConfig {
            width: 320,
            height: 240,
            transport: TransportMode::Direct,
            presentation: Presentation::Writer(Box::new(capture.clone())),
            partial_emit: Some(PartialEmit { probe: false, ..PartialEmit::default() }),
            ..AppConfig::default()
        },
        || {
            let n = create_signal(0u32);
            boxed()
                .column()
                .width(px(320.0))
                .height(px(240.0))
                .bg(rgba(0x101820ff))
                .padding(8.0)
                .child(text(move || format!("count {}", n.get())).size(16.0).color(rgba(0xffffffff)))
                .child(boxed().width(px(300.0)).height(px(160.0)).bg(rgba(0x224466ff)).hover_bg(rgba(0x224466ff)).on_press(move |_| n.set(n.get_untracked() + 1)))
        },
    )
    .expect("adapter");
    let taken = |capture: &Capture| std::mem::take(&mut *capture.0.lock().unwrap());
    let first = app.frame().unwrap().unwrap();
    assert_eq!(first.recomposed, Some(Recomposed::Full));
    let whole = taken(&capture);
    assert!(whole.windows(5).any(|w| w == b"a=T,f") || whole.windows(4).any(|w| w == b"a=T,"), "the first frame is a whole transmit");
    // A hover that changes no pixel: nothing is recomposed and nothing is written.
    app.feed(b"\x1b[<35;100;100M");
    let hover = app.frame().unwrap().expect("paint-dirty");
    assert_eq!(hover.recomposed, Some(Recomposed::Unchanged));
    assert!(taken(&capture).is_empty(), "an unchanged frame writes nothing");
    // A click changes the counter text: a patch of that region, far smaller than the frame.
    app.feed(b"\x1b[<0;100;100M\x1b[<0;100;100m");
    let click = app.frame().unwrap().expect("changed");
    assert_eq!(click.recomposed, Some(Recomposed::Damaged));
    let patch = taken(&capture);
    assert!(patch.windows(4).any(|w| w == b"a=f,"), "the change is sent as an animation-frame edit");
    assert!(!patch.windows(4).any(|w| w == b"a=T,"), "and not as a whole frame");
    assert!(patch.len() < whole.len() / 2, "the patch ({} bytes) is smaller than the whole frame ({} bytes)", patch.len(), whole.len());
}

// ---- the capability probe ------------------------------------------------------------------------

/// Run two frames behind the probe (no `force`): the second after a change, with the terminal's
/// `answer` fed in between (`None`: the terminal never answers). Returns what the first frame wrote,
/// and what the second wrote.
fn probe_flow(answer: Option<&'static str>) -> (Vec<u8>, Vec<u8>) {
    use vexart_rs::{boxed, px, rgba, text};
    fresh(move || {
        let capture = Capture::default();
        let signal = std::cell::RefCell::new(None);
        let mut app = App::new(
            AppConfig {
                width: 320,
                height: 240,
                transport: TransportMode::Direct,
                presentation: Presentation::Writer(Box::new(capture.clone())),
                partial_emit: Some(PartialEmit::default()),
                ..AppConfig::default()
            },
            || {
                let n = create_signal(0u32);
                *signal.borrow_mut() = Some(n);
                boxed()
                    .column()
                    .width(px(320.0))
                    .height(px(240.0))
                    .bg(rgba(0x101820ff))
                    .padding(8.0)
                    .child(text(move || format!("count {}", n.get())).size(16.0).color(rgba(0xffffffff)))
            },
        )
        .expect("adapter");
        let n = signal.borrow().expect("signal");
        let taken = |c: &Capture| std::mem::take(&mut *c.0.lock().unwrap());
        app.frame().unwrap();
        let first = taken(&capture);
        if let Some(status) = answer {
            // The terminal answers the probe image (the id the engine uses for it).
            let id = 0x5000_0000u32 + (std::process::id() % 0x0fff_ffff);
            app.feed(format!("\x1b_Gi={id}{status}\x1b\\").as_bytes());
        }
        taken(&capture);
        app.in_root(|| n.set(1));
        app.frame().unwrap();
        (first, taken(&capture))
    })
}

fn has(bytes: &[u8], needle: &[u8]) -> bool {
    bytes.windows(needle.len()).any(|w| w == needle)
}

#[test]
fn test_probe_unanswered_keeps_frames_whole() {
    let (first, second) = probe_flow(None);
    assert!(has(&first, b"a=f") && has(&first, b"r=1"), "the first emission carries the probe");
    assert!(has(&second, b"a=T,"), "no answer: the change goes out as a whole frame");
    assert!(!has(&second, b"a=f,"), "and not as a patch");
}

#[test]
fn test_probe_ok_reply_arms_patches() {
    let (_, second) = probe_flow(Some(";OK"));
    assert!(has(&second, b"a=f,"), "the reply reached the engine through App::feed: the change is a patch");
    assert!(!has(&second, b"a=T,"), "not a whole frame");
}

#[test]
fn test_probe_error_reply_keeps_frames_whole() {
    let (_, second) = probe_flow(Some(";EINVAL: no"));
    assert!(has(&second, b"a=T,"), "the terminal refused: whole frames");
    assert!(!has(&second, b"a=f,"));
}

// ---- scenarios the dashboard scenes do not reach --------------------------------------------------

/// Run `script` on a full and on a partial app of the same scene and compare after every step.
/// Returns the partial run for the caller's own assertions.
fn differential(name: &str, (w, h): (u32, u32), scene: impl Fn() -> vexart_rs::El + Send + Clone + 'static, script: fn(&mut App, &mut Run)) -> Run {
    let go = move |partial: bool| {
        let scene = scene.clone();
        fresh(move || {
            let mut app = App::new(config(w, h, partial), scene).expect("adapter");
            let mut run = Run::default();
            run.step(&mut app);
            script(&mut app, &mut run);
            run
        })
    };
    let full = go(false);
    let part = go(true);
    assert_same(name, w, &full, &part);
    part
}

fn kinds(run: &Run, k: Recomposed) -> usize {
    run.kinds.iter().filter(|&&x| x == Some(k)).count()
}

thread_local! {
    /// The image path signal of the scene under test and the path to set (each scenario runs on a
    /// thread of its own).
    static IMAGE_SRC: std::cell::RefCell<Option<(Signal<String>, String)>> = const { std::cell::RefCell::new(None) };
}

/// The image arrives between two frames, whichever way the decode thread is scheduled. Pointing
/// the image at its file only after the first frame, and applying the change, requesting the
/// decode and waiting for it without painting in between, makes the order a fact of the script:
/// the old form of this test requested the decode during the first frame, and a decode that
/// finished before that frame's own poll (a descheduled main thread under load) landed in the
/// first frame, leaving no later frame to recompose.
#[test]
fn test_async_image_decode_completing_repaints_its_box() {
    use vexart_rs::style::*;
    use vexart_rs::{boxed, image, px, rgba};
    // Left half red, right half blue.
    let path = format!("{}/partial-image.png", env!("CARGO_TARGET_TMPDIR"));
    let mut img = ::image::RgbaImage::new(48, 32);
    for (x, _, p) in img.enumerate_pixels_mut() {
        *p = if x < 24 { ::image::Rgba([255, 0, 0, 255]) } else { ::image::Rgba([0, 0, 255, 255]) };
    }
    img.save(&path).expect("write png");
    let part = differential(
        "async-image",
        (200, 120),
        move || {
            let src = create_signal(String::new());
            IMAGE_SRC.with(|c| *c.borrow_mut() = Some((src, path.clone())));
            boxed().row().width(px(200.0)).height(px(120.0)).bg(rgba(0x101820ff)).padding(10.0).child(image(move || src.get_clone()).width(px(48.0)).height(px(32.0)).align_self(Align::Start))
        },
        |app, run| {
            // Settle the empty image first, then point it at the file.
            assert!(app.wait_media(5000), "nothing outstanding before the change");
            run.step(app);
            let (src, path) = IMAGE_SRC.with(|c| c.borrow().clone()).expect("scene built");
            app.in_root(|| src.set(path));
            app.update();
            // Waits on the decode itself (no wall-clock sleep); 30 s only bounds a hang.
            assert!(app.wait_media(30_000), "decode finished");
            run.step(app);
            run.step(app);
        },
    );
    let arrival = part.kinds.len() - 2;
    assert_eq!(part.kinds[arrival], Some(Recomposed::Damaged), "the arrival of the image recomposes only its box: {:?}", part.kinds);
    let last = part.frames.last().unwrap();
    let o = (20 * 200 + 20) * 4;
    assert_eq!(&last[o..o + 4], &[255, 0, 0, 255], "the image is on screen");
}

#[test]
fn test_text_input_caret_blink() {
    use vexart_rs::style::*;
    use vexart_rs::styled::input;
    use vexart_rs::{boxed, px, rgba, timers};
    let part = differential(
        "caret-blink",
        (240, 80),
        || boxed().width(px(240.0)).height(px(80.0)).bg(rgba(0x0a0a0aff)).padding(10.0).child(input(create_signal("abc".to_owned())).width(px(160.0))),
        |app, run| {
            // Focus the field, type, then let the blink timer fire both ways a few times.
            app.feed(&interactive::sgr(0, 30, 24, true));
            app.feed(&interactive::sgr(0, 30, 24, false));
            run.step(app);
            app.feed(b"d");
            run.step(app);
            for k in 1..=6u32 {
                app.in_root(|| timers::run_due(std::time::Instant::now() + std::time::Duration::from_millis(540) * k));
                run.step(app);
            }
        },
    );
    assert!(kinds(&part, Recomposed::Damaged) >= 4, "a blink repaints only the caret: {:?}", part.kinds);
    assert!(part.damaged.iter().all(|&px| px < 160 * 80 * 4), "never the whole field area as damage: {:?}", part.damaged);
}

// ---- a backdrop filter in a clipped box --------------------------------------------------------------

/// A big glass panel inside a clipping scroll box that shows only its left 96 px, over a bar inside
/// the clip and a bar just outside it (under the hidden part of the panel, which the blur reaches). Signals: the outside bar's
/// colour, the inside bar's colour, the scroll offset. Returns the frames and the signals' effect:
/// the run, and for each step the number of pixels of the clipped box that changed.
fn glass_clip_run(partial: bool, blur: f32, bar_x: f32, clip_w: f32) -> (Run, Vec<usize>) {
    use vexart_rs::style::*;
    use vexart_rs::{boxed, px, rgba, El};
    let (w, h) = (300u32, 100u32);
    let cell = std::cell::RefCell::new(None::<Vec<Signal<u32>>>);
    let mut app = App::new(config(w, h, partial), || {
        let sigs: Vec<Signal<u32>> = (0..3).map(|_| create_signal(0u32)).collect();
        let (out, inside, scroll) = (sigs[0], sigs[1], sigs[2]);
        *cell.borrow_mut() = Some(sigs);
        let bar_out = boxed().absolute(bar_x, 0.0).width(px(100.0)).height(px(100.0)).bg(move || rgba(if out.get() % 2 == 0 { 0xff0000ff } else { 0x0000ffff }));
        let bar_in = boxed().absolute(0.0, 0.0).width(px(48.0)).height(px(100.0)).bg(move || rgba(if inside.get() % 2 == 0 { 0x00ff00ff } else { 0xffff00ff }));
        let clipbox = boxed().absolute(0.0, 0.0).width(px(clip_w)).height(px(100.0)).clip().scroll_y().scroll_offset(move || [0.0, (scroll.get() as f32) * 12.0]).child(
            boxed().column().width(px(300.0)).height(px(300.0)).child(boxed().width(px(300.0)).height(px(100.0)).bg(rgba(0xffffff10)).backdrop_blur(blur)),
        );
        boxed().width(px(300.0)).height(px(100.0)).bg(rgba(0x202020ff)).children((bar_out, bar_in, clipbox)) as El
    })
    .expect("adapter");
    let sigs = cell.borrow().clone().unwrap();
    let mut run = Run::default();
    let mut changed = Vec::new();
    run.step(&mut app);
    // Outside bar, inside bar, both, scroll, outside bar again.
    for k in 1..=5u32 {
        match k {
            1 => app.in_root(|| sigs[0].set(1)),
            2 => app.in_root(|| sigs[1].set(1)),
            3 => app.in_root(|| {
                sigs[0].set(2);
                sigs[1].set(2);
            }),
            4 => app.in_root(|| sigs[2].set(3)),
            _ => app.in_root(|| sigs[0].set(3)),
        }
        run.step(&mut app);
        let (a, b) = (&run.frames[run.frames.len() - 2], &run.frames[run.frames.len() - 1]);
        changed.push((0..(w * h) as usize).filter(|&p| p as u32 % w < clip_w as u32 && a[p * 4..p * 4 + 4] != b[p * 4..p * 4 + 4]).count());
    }
    (run, changed)
}

#[test]
fn test_backdrop_in_a_clipped_box_follows_changes_under_it_inside_and_outside_the_clip() {
    // (blur, x of the outside bar, width of the clipping box). The filter copies and blurs its whole
    // panel (300 px wide) and the clip shows only the left `clip` px, so a bar next to the clip that
    // is itself in other tiles than the visible part still changes what the visible part shows.
    let mut seen_outside = 0;
    for (blur, bar_x, clip) in [(8.0f32, 96.0f32, 96.0f32), (60.0, 96.0, 96.0), (60.0, 130.0, 96.0), (60.0, 70.0, 40.0), (120.0, 70.0, 40.0)] {
        let (full, changed) = fresh(move || glass_clip_run(false, blur, bar_x, clip));
        let (part, _) = fresh(move || glass_clip_run(true, blur, bar_x, clip));
        let name = format!("glass-in-clip blur {blur} bar {bar_x} clip {clip}");
        assert_same(&name, 300, &full, &part);
        // The bar inside the clip changes what the panel blurs: the box visibly changes.
        assert!(changed[1] > 0 && changed[2] > 0, "{name}: a change under the visible part shows in the box: {changed:?}");
        seen_outside += usize::from(changed[0] > 0 && changed[4] > 0);
    }
    assert!(seen_outside >= 3, "the scenes where the outside bar reaches the visible part were exercised: {seen_outside}");
}

// ---- text that is taller or wider than its box ------------------------------------------------

/// Text whose lines wrap past the bottom of a box that is shorter than them (a fixed or stretched
/// height) is drawn there: the damage of a change to that text has to reach the pixels of its
/// lines, not only those of its box.
fn overflow_run(partial: Option<PartialEmit>) -> Run {
    let (w, h) = (200u32, 180u32);
    let words = create_cell();
    let mut app = App::new(config_with(w, h, partial), || {
        let t = create_signal(0u32);
        words.set(Some(t));
        // 18 px high and 60 wide: the text wraps into five lines, the last three below the box and
        // beyond its footprint of a box plus glyph padding (y < 64), in a tile row of their own.
        let overflowing = text(move || format!("wrapping words that overflow the box, version {}", t.get()))
            .absolute(10.0, 20.0)
            .width(60.0)
            .height(18.0)
            .color(rgba(0xffffffff))
            .size(12.0);
        boxed().width(w as f32).height(h as f32).bg(rgba(0x101010ff)).children((overflowing,))
    })
    .expect("adapter");
    let t = words.get().expect("signal");
    let mut run = Run::default();
    run.step(&mut app);
    for n in 1..=6u32 {
        app.in_root(|| t.set(n));
        run.step(&mut app);
        run.step(&mut app);
    }
    run
}

fn create_cell() -> std::cell::Cell<Option<Signal<u32>>> {
    std::cell::Cell::new(None)
}

#[test]
fn test_text_taller_than_its_box_is_damaged_where_its_lines_are() {
    let full = fresh(|| overflow_run(None));
    let forced = fresh(|| overflow_run(Some(always_patch())));
    assert_same("overflowing text", 200, &full, &forced);
    assert_exercised("overflowing text", &forced);
}

// ---- randomised scenes -----------------------------------------------------------------------

/// A small deterministic generator (xorshift64*): the scenes must be the same on every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    /// Uniform in `[0, 1)`.
    fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.unit()
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() >> 33) as usize % n
    }
    fn chance(&mut self, p: f32) -> bool {
        self.unit() < p
    }
    /// A colour word (`0xRRGGBBAA`) with alpha from `lo` to 255.
    fn color(&mut self, lo: u32) -> u32 {
        let rgb = (self.next() >> 20) as u32 & 0xffffff00;
        rgb | (lo + (self.next() >> 50) as u32 % (256 - lo))
    }
}

const WORDS: [&str; 10] = ["Pipeline", "render", "x", "wrapping words", "supercalifragilistic", "gjpqy", "Wmwm", "item 42", "ffi", "long line of log output"];

/// Everything one random element draws, as plain data so a step can change any of it.
#[derive(Clone, Debug)]
struct Spec {
    kind: usize,
    x: f32,
    y: f32,
    w: f32,
    /// 0 is `auto`.
    h: f32,
    color: u32,
    radius: f32,
    border: f32,
    shadow: Option<(f32, f32, f32, u32)>,
    glow: Option<(f32, u32)>,
    gradient: bool,
    opacity: f32,
    text: String,
    size: f32,
    line_height: f32,
    italic: bool,
    align: usize,
    wrap: usize,
    angle: f32,
    scale: f32,
    blur: f32,
    /// Position and size of the content of a clip / transform / group box, inside it.
    inner: [f32; 4],
}

const KINDS: usize = 7;

impl Spec {
    fn random(r: &mut Rng, w: f32, h: f32) -> Spec {
        let kind = r.below(KINDS);
        Spec {
            kind,
            x: r.range(-20.0, w - 10.0),
            y: r.range(-20.0, h - 10.0),
            w: r.range(2.0, w * 0.6),
            h: if r.chance(0.2) { 0.0 } else { r.range(2.0, h * 0.5) },
            color: r.color(40),
            radius: if r.chance(0.5) { r.range(0.0, 30.0) } else { 0.0 },
            border: if r.chance(0.3) { r.range(0.5, 5.0) } else { 0.0 },
            shadow: r.chance(0.3).then(|| (r.range(-12.0, 12.0), r.range(-12.0, 12.0), r.range(0.0, 24.0), r.color(30) | 0x0)),
            glow: r.chance(0.15).then(|| (r.range(2.0, 24.0), r.color(60))),
            gradient: r.chance(0.2),
            opacity: if r.chance(0.3) { r.range(0.2, 0.95) } else { 1.0 },
            text: (0..1 + r.below(5)).map(|_| WORDS[r.below(WORDS.len())]).collect::<Vec<_>>().join(" "),
            size: r.range(8.0, 26.0),
            line_height: if r.chance(0.3) { r.range(4.0, 40.0) } else { 0.0 },
            italic: r.chance(0.3),
            align: r.below(3),
            wrap: r.below(4),
            angle: r.range(-40.0, 40.0),
            scale: r.range(0.5, 1.6),
            blur: r.range(0.0, 14.0),
            inner: [r.range(-30.0, 40.0), r.range(-30.0, 40.0), r.range(4.0, 120.0), r.range(4.0, 80.0)],
        }
    }

    /// Change one aspect of the element, or all of it.
    fn mutate(&mut self, r: &mut Rng, w: f32, h: f32) {
        let fresh = Spec::random(r, w, h);
        match r.below(12) {
            0 | 1 => (self.x, self.y) = (self.x + r.range(-40.0, 40.0), self.y + r.range(-40.0, 40.0)),
            2 => (self.w, self.h) = (fresh.w, fresh.h),
            3 => self.color = fresh.color,
            4 => (self.radius, self.border, self.gradient) = (fresh.radius, fresh.border, fresh.gradient),
            5 => (self.shadow, self.glow) = (fresh.shadow, fresh.glow),
            6 => self.opacity = fresh.opacity,
            7 => self.text = fresh.text,
            8 => (self.size, self.line_height, self.italic, self.align, self.wrap) = (fresh.size, fresh.line_height, fresh.italic, fresh.align, fresh.wrap),
            9 => (self.angle, self.scale, self.blur) = (fresh.angle, fresh.scale, fresh.blur),
            10 => self.inner = fresh.inner,
            _ => *self = fresh,
        }
    }
}

/// The element of a spec, every property read from the signal so a step that sets it changes it.
fn element(s: Signal<Spec>) -> vexart_rs::El {
    use vexart_core::BackdropFilter;
    let outer = |el: vexart_rs::El| {
        el.absolute(0.0, 0.0)
            .margins(move || [s.get_clone().y, 0.0, 0.0, s.get_clone().x])
            .width(move || Dim::Px(s.get_clone().w))
            .height(move || if s.get_clone().h > 0.0 { Dim::Px(s.get_clone().h) } else { Dim::Auto })
    };
    let styled = |el: vexart_rs::El| {
        el.bg(move || rgba(s.get_clone().color))
            .radius(move || s.get_clone().radius)
            .border(move || Border { width: s.get_clone().border, color: rgba(s.get_clone().color ^ 0x5a5a5a00) })
            .shadow(move || s.get_clone().shadow.map(|(dx, dy, blur, color)| BoxShadow { dx, dy, blur, color: rgba(color) }))
            .glow(move || s.get_clone().glow.map(|(radius, color)| Glow { radius, color: rgba(color), intensity: 60.0 }))
            .gradient(move || s.get_clone().gradient.then(|| LinearGradient { from: rgba(s.get_clone().color), to: rgba(s.get_clone().color ^ 0xff00ff00), angle: 35.0 }))
    };
    let text_inside = move || {
        text(move || s.get_clone().text)
            .color(rgba(0xf0f0f0ff))
            .size(move || s.get_clone().size)
            .line_height(move || s.get_clone().line_height)
            .italic(move || s.get_clone().italic)
            .text_align(move || [TextAlign::Left, TextAlign::Center, TextAlign::Right][s.get_clone().align])
    };
    let inner = move |content: vexart_rs::El| {
        content
            .absolute(0.0, 0.0)
            .margins(move || [s.get_clone().inner[1], 0.0, 0.0, s.get_clone().inner[0]])
            .width(move || Dim::Px(s.get_clone().inner[2]))
            .height(move || Dim::Px(s.get_clone().inner[3]))
    };
    match s.get_clone_untracked().kind {
        // A plain box with every kind of decoration.
        0 => outer(styled(boxed()).opacity(move || s.get_clone().opacity)),
        // Text; its box may be narrower or shorter than its lines.
        1 => outer(
            text_inside()
                .nowrap(move || s.get_clone().wrap == 1)
                .ellipsis(move || s.get_clone().wrap == 2)
                .max_lines(move || if s.get_clone().wrap == 3 { 2 } else { 0 })
                .bg(move || rgba(s.get_clone().color & 0xffffff30)),
        ),
        // A clipping box (rounded: a surface) with content that reaches outside it.
        2 => outer(styled(boxed()).clip()).child(inner(styled(boxed()).bg(rgba(0xe0a030c0))).child(text_inside())),
        // A transformed box and its content.
        3 => outer(styled(boxed()).transform(move || Some(Transform { rotate: s.get_clone().angle, scale: [s.get_clone().scale; 2], translate: [s.get_clone().inner[0] * 0.2, 0.0], ..Transform::default() })))
            .child(inner(boxed().bg(rgba(0x30a0e0b0))).child(text_inside())),
        // A backdrop blur over whatever is below it.
        4 => outer(styled(boxed()).backdrop(move || Some(BackdropFilter { blur: s.get_clone().blur, ..BackdropFilter::IDENTITY }))),
        // Group opacity: the subtree fades as one.
        5 => outer(styled(boxed()).opacity(move || s.get_clone().opacity.min(0.9))).child(inner(boxed().bg(rgba(0xff4060ff))).child(text_inside())),
        // A surface filter.
        _ => outer(styled(boxed()).filter(move || Some(BackdropFilter { blur: s.get_clone().blur * 0.5, brightness: 1.2, ..BackdropFilter::IDENTITY }))).child(inner(boxed().bg(rgba(0x40e080ff))).child(text_inside())),
    }
}

/// One random scene of `count` elements on a `w` x `h` target, changed for `steps` steps.
fn random_run(seed: u64, w: u32, h: u32, count: usize, steps: usize, partial: Option<PartialEmit>) -> Run {
    random_run_then(seed, w, h, count, steps, partial, None)
}

/// `random_run`, then one more step that applies `tweak` to the element of the given index.
fn random_run_then(seed: u64, w: u32, h: u32, count: usize, steps: usize, partial: Option<PartialEmit>, tweak: Option<(usize, &dyn Fn(&mut Spec))>) -> Run {
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let (fw, fh) = (w as f32, h as f32);
    let specs: Vec<Spec> = (0..count).map(|_| Spec::random(&mut rng, fw, fh)).collect();
    let signals = std::cell::RefCell::new(Vec::<Signal<Spec>>::new());
    let mut app = App::new(config_with(w, h, partial), || {
        let sigs: Vec<Signal<Spec>> = specs.iter().cloned().map(create_signal).collect();
        let els: Vec<vexart_rs::El> = sigs.iter().map(|&s| element(s)).collect();
        *signals.borrow_mut() = sigs;
        boxed().width(w as f32).height(h as f32).bg(rgba(0x181c24ff)).children(els)
    })
    .expect("adapter");
    let signals = signals.into_inner();
    let mut run = Run::default();
    run.step(&mut app);
    for _ in 0..steps {
        let touched = rng.below(4);
        let picks: Vec<usize> = (0..touched).map(|_| rng.below(count)).collect();
        app.in_root(|| {
            for &i in &picks {
                let mut spec = signals[i].get_clone_untracked();
                spec.mutate(&mut rng, fw, fh);
                signals[i].set(spec);
            }
        });
        run.step(&mut app);
    }
    if let Some((i, change)) = tweak {
        app.in_root(|| {
            let mut spec = signals[i].get_clone_untracked();
            change(&mut spec);
            signals[i].set(spec);
        });
        run.step(&mut app);
    }
    run
}

/// A filtered surface as the generator makes them (kind 6): a box at (`left`, `top`), `w` wide and
/// `h` tall (0 for the height of its content) with rounded corners of `radius`, a border and a
/// fill, filtered with `blur` (the filter radius is half of it), and in it an absolutely placed
/// block with `text` at `inner = [left, top, w, h]`, which may reach outside of the box.
#[derive(Clone, Copy)]
struct Surface {
    at: [f32; 2],
    size: [f32; 2],
    radius: f32,
    blur: f32,
    inner: [f32; 4],
    text_size: f32,
}

impl Surface {
    fn el(self, w: Signal<f32>, h: Signal<f32>, inner: Signal<[f32; 4]>, text: Signal<String>) -> vexart_rs::El {
        use vexart_core::BackdropFilter;
        boxed()
            .absolute(0.0, 0.0)
            .margins([self.at[1], 0.0, 0.0, self.at[0]])
            .width(move || Dim::Px(w.get()))
            .height(move || if h.get() > 0.0 { Dim::Px(h.get()) } else { Dim::Auto })
            .bg(rgba(0x3a6aa0ff))
            .radius(self.radius)
            .border(Border { width: 1.0, color: rgba(0x60a0e0ff) })
            .filter(Some(BackdropFilter { blur: self.blur * 0.5, brightness: 1.2, ..BackdropFilter::IDENTITY }))
            .child(
                boxed()
                    .absolute(0.0, 0.0)
                    .margins(move || [inner.get()[1], 0.0, 0.0, inner.get()[0]])
                    .width(move || Dim::Px(inner.get()[2]))
                    .height(move || Dim::Px(inner.get()[3]))
                    .bg(rgba(0x40e080ff))
                    .child(text_signal(text, self.text_size)),
            )
    }
}

fn text_signal(t: Signal<String>, size: f32) -> vexart_rs::El {
    text(move || t.get_clone()).color(rgba(0xf0f0f0ff)).size(size)
}

/// The pixels of a filtered surface depend on that surface alone, not on which others are filtered
/// with it. Six surface filters share a batch (one atlas for their blur passes); the last one, off
/// to the right, changes size and content, so the atlas changes shape and every other surface is
/// placed differently in it. Nothing left of x = 400 is the last one's, so nothing there may change
/// with it, not by a level. The blur passes once sampled the atlas through a sampler, which rounds
/// the sub-texel position of atlas coordinates: where an image sat in the atlas, and how big the
/// atlas was, moved the weight of a fetch by a level or two in a few pixels, outside every rectangle
/// of damage (a partial frame kept the old ones; a random scene found it). The values are those of
/// such a scene, kept literal: with the sampler fetch this reproduces it (checked by putting it
/// back), and a few in a hundred random scenes of this shape do.
#[test]
fn test_a_surface_filter_does_not_change_when_another_in_its_batch_changes_size() {
    let (w, h) = (700u32, 400u32);
    let run = fresh(move || {
        let grow = std::cell::Cell::new(None);
        let mut app = App::new(config_with(w, h, None), || {
            let fixed = |s: Surface, text: &str| s.el(create_signal(s.size[0]), create_signal(s.size[1]), create_signal(s.inner), create_signal(text.to_string()));
            let last = Surface { at: [450.0, 20.0], size: [75.93202, 98.19609], radius: 5.0, blur: 10.194508, inner: [32.584595, -13.804134, 85.18877, 60.750034], text_size: 12.0 };
            let (lw, lh, li) = (create_signal(last.size[0]), create_signal(last.size[1]), create_signal(last.inner));
            grow.set(Some((lw, lh, li)));
            boxed().width(w as f32).height(h as f32).bg(rgba(0x181c24ff)).children(vec![
                fixed(Surface { at: [21.720448, 10.0], size: [68.6293, 101.31714], radius: 11.791387, blur: 8.702948, inner: [39.44892, -21.173918, 107.90838, 30.277225], text_size: 11.629874 }, "wrapping words"),
                fixed(Surface { at: [112.82678, 70.0], size: [196.44156, 51.236057], radius: 0.0, blur: 4.7514467, inner: [6.7873383, 20.648014, 63.941505, 55.7099], text_size: 8.650549 }, "x"),
                fixed(Surface { at: [64.10675, 130.0], size: [101.37439, 77.26975], radius: 7.224073, blur: 5.0402546, inner: [20.206142, -7.916401, 99.51513, 31.488096], text_size: 22.698986 }, "long line of log output"),
                fixed(Surface { at: [39.718624, 190.0], size: [138.63135, 95.07372], radius: 2.16194, blur: 5.7165184, inner: [13.605591, 34.663383, 84.47106, 78.13815], text_size: 22.066319 }, "render"),
                fixed(Surface { at: [45.34267, 250.0], size: [254.19789, 50.849533], radius: 3.09863, blur: 9.849894, inner: [0.34277153, 26.102493, 103.057, 36.089436], text_size: 20.192337 }, "Wmwm"),
                last.el(lw, lh, li, create_signal("gjpqy supercalifragilistic".to_string())),
            ])
        })
        .expect("adapter");
        let (lw, lh, li) = grow.get().expect("signals");
        let mut run = Run::default();
        run.step(&mut app);
        app.in_root(|| {
            lw.set(225.49562);
            lh.set(21.814838);
            li.set([-12.489582, -6.945572, 62.400383, 21.209301]);
        });
        run.step(&mut app);
        run
    });
    let (before, after) = (&run.frames[0], &run.frames[1]);
    assert!(before != after, "the surface that changes size did change");
    let differing: Vec<(usize, usize)> = (0..w as usize * h as usize).filter(|&p| (p % w as usize) < 400 && before[p * 4..p * 4 + 4] != after[p * 4..p * 4 + 4]).map(|p| (p % w as usize, p / w as usize)).collect();
    assert!(differing.is_empty(), "{} pixels of the other surfaces changed with it, the first at {:?}", differing.len(), differing.first());
}

/// For many seeded scenes and sizes, odd ones included, the output with patches forced on is the
/// output of whole frames at every step: nothing a draw can reach lies outside the damage the
/// frontend reports for it. Each scene is a pile of random elements (decorated boxes, text that
/// wraps, overflows or is cut, clips, transforms, group opacity, backdrop and surface filters at
/// fractional positions) and every step changes up to three of them.
#[test]
fn test_random_scenes_with_patches_forced_equal_full() {
    let sizes = [(333u32, 251u32), (480, 300), (641, 389), (97, 131)];
    let (mut damaged, mut frames) = (0, 0);
    // `VEXART_PROP_SEEDS=500` for a longer search.
    let seeds = std::env::var("VEXART_PROP_SEEDS").ok().and_then(|v| v.parse().ok()).unwrap_or(10u64);
    // `VEXART_PROP_SEED=95` runs that seed alone.
    let only = std::env::var("VEXART_PROP_SEED").ok().and_then(|v| v.parse::<u64>().ok());
    for seed in only.map_or(1..=seeds, |s| s..=s) {
        for (k, &(w, h)) in sizes.iter().enumerate() {
            let count = 6 + (seed as usize + k) % 9;
            let full = fresh(move || random_run(seed, w, h, count, 12, None));
            let forced = fresh(move || random_run(seed, w, h, count, 12, Some(always_patch())));
            assert_same(&format!("random scene seed {seed} {w}x{h}"), w, &full, &forced);
            damaged += forced.kinds.iter().filter(|&&k| k == Some(Recomposed::Damaged)).count();
            frames += forced.kinds.len();
        }
    }
    assert!(damaged * 4 >= frames, "the scenes must exercise patches: {damaged} of {frames} frames recomposed only their damage");
}
