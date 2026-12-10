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
use vexart_core::{PartialEmit, Recomposed, TransportMode};
use vexart_rs::reactive::{create_signal, Signal};
use vexart_rs::{App, AppConfig, Presentation};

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
    AppConfig {
        width: w,
        height: h,
        transport: TransportMode::Direct,
        presentation: Presentation::Discard,
        // No terminal answers a probe here; the recomposition does not depend on it.
        partial_emit: partial.then_some(PartialEmit { probe: false, ..PartialEmit::default() }),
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
    if name == "heavy-bg" || name == "long-list" {
        // These scenes change most of the screen every frame: whole frames are the right answer.
        return;
    }
    assert!(count(Recomposed::Damaged) > 0, "{name}: no frame recomposed only its damage ({} full, {} unchanged)", count(Recomposed::Full), count(Recomposed::Unchanged));
    assert!(count(Recomposed::Full) >= 1, "{name}: the first frame is whole");
}

// ---- dashboard -------------------------------------------------------------------------------

fn dashboard_run(partial: bool, scene: &str, steps: usize) -> Run {
    use dashboard::*;
    let (w, h) = (960u32, 540u32);
    let tick_cell = std::cell::Cell::new(None::<Signal<u32>>);
    let lines_cell = std::cell::RefCell::new(Vec::<Signal<String>>::new());
    let mut app = App::new(config(w, h, partial), || match scene {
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
    for scene in ["dashboard", "text-heavy", "heavy-bg", "long-list"] {
        let full = fresh(move || dashboard_run(false, scene, 10));
        let part = fresh(move || dashboard_run(true, scene, 10));
        assert_same(scene, 960, &full, &part);
        assert_exercised(scene, &part);
    }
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
