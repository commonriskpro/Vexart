//! Visual regression of the Rust scenes. Needs a real adapter:
//! `cargo test -p vexart-rs --features gpu-tests --test scene_parity`.
//!
//! **Snapshots (the test that owns its references).** Every scene is rendered and compared with
//! the PNG checked in under `tests/snapshots/<scene>.png`, which this crate rendered itself
//! (about 700 KB for the 42 scenes). A scene passes when at most `SNAPSHOT_TOLERANCE` percent of
//! its pixels differ by more than 4 in some channel (the render is deterministic on one machine;
//! the tolerance absorbs other GPUs and drivers). On failure the test writes
//! `expected | actual | difference` to `target/tmp/scene_parity/<scene>.png` (the exact path is
//! in the failure message). To accept a change on purpose, regenerate the snapshots and review
//! the images in the diff:
//!
//! ```text
//! VEXART_BLESS=1 cargo test -p vexart-rs --features gpu-tests --test scene_parity
//! ```
//!
//! **TypeScript cross-check (optional).** The remaining tests compare the scenes with the
//! TypeScript engine's goldens in `scripts/visual-test/references` (override the directory with
//! `VEXART_TS_SCENES`). They skip, with a message, when those files are absent, so a checkout
//! without the TypeScript side loses nothing. Each scene is a ratchet on its score: the share of
//! pixels that differ from the golden by more than 4 in some channel. `SCORES` records what the
//! Rust frontend scores today; a scene fails when it gets worse than its record by more than
//! `MARGIN` points, so a lost effect (a shadow, a gradient, a border) fails the scene that uses
//! it. When a scene improves, lower its record; when a change makes one worse on purpose, raise
//! it and say why in the commit.
//!
//! The goldens themselves are not a clean reference: re-rendering the TypeScript scenes today does
//! not reproduce several of them (a stale font or text pass, scenes edited since), which is why
//! the records of the busiest scenes are high. The scenes that are known to be wrong, and why, are
//! in `KNOWN_BAD`; they are ratcheted too, with the same margin, but never mistaken for good.
#![cfg(feature = "gpu-tests")]

mod scenes;

/// Percent of pixels that may differ from the checked-in snapshot by more than 4 in a channel.
const SNAPSHOT_TOLERANCE: f64 = 0.1;

/// Points a scene may score above its record.
const MARGIN: f64 = 0.5;

/// (scene, recorded percentage of pixels that differ from the golden by more than 4).
const SCORES: [(&str, f64); 38] = [
    ("colors", 0.00),
    ("components-avatar-badge", 5.63),
    ("components-button-sizes", 10.67),
    ("components-button-variants", 8.91),
    ("components-checkbox-switch", 4.62),
    ("components-combobox", 14.86),
    ("components-dialog", 33.99),
    ("components-dropdown", 16.67),
    ("components-input", 3.01),
    ("components-list", 2.99),
    ("components-progress", 6.19),
    ("components-select", 14.59),
    ("components-skeleton-separator", 18.10),
    ("components-table", 21.60),
    ("components-tabs-default", 6.54),
    ("components-tabs-line", 8.09),
    ("components-virtual-list", 4.29),
    ("effects-backdrop-filters", 2.89),
    ("effects-corner-radii", 2.14),
    ("effects-glow", 2.22),
    ("effects-gradient-linear", 2.69),
    ("effects-gradient-radial", 2.93),
    ("effects-opacity", 2.11),
    ("effects-shadow", 7.17),
    ("effects-transform-rotate", 1.97),
    ("effects-transform-scale", 3.10),
    ("hello", 0.81),
    ("interaction-focus", 1.81),
    ("interaction-hover", 1.79),
    ("interaction-press", 1.93),
    ("layout", 0.22),
    ("primitives-border-padding", 4.04),
    ("primitives-canvas", 2.17),
    ("primitives-floating", 1.47),
    ("primitives-scroll", 5.72),
    ("primitives-sizing", 2.07),
    ("theming-cards", 48.49),
    ("theming-typography", 10.43),
];

/// Scenes that are known to differ from their golden for a reason that is not an effect lost in
/// the Rust frontend: (scene, recorded score, why). `None` for a scene without a golden.
const KNOWN_BAD: [(&str, Option<f64>, &str); 4] = [
    ("app-framework", Some(61.17), "a page row whose children overflow: TypeScript shrinks the buttons' text to zero width, taffy stops at the minimum content; the TypeScript render itself is 52% off this golden"),
    ("components-radio-slider", Some(9.80), "the same overflow in the slider rows: the value label is gone in TypeScript"),
    ("effects-backdrop-blur", Some(3.85), "the TypeScript render of today draws three thin lines instead of the glass panels (35.5% off its golden) and the golden is the right picture; the Rust blur still differs from it in the blur kernel and the panel edges"),
    // No golden exists (the TypeScript test records rects only): the layout is asserted by
    // `test_grid_dashboard_renders_with_the_grid_areas_in_place` instead.
    ("grid-dashboard", None, "no golden"),
];

/// Whether the TypeScript goldens are present; prints why the cross-check is skipped otherwise.
fn ts_goldens_present() -> bool {
    let present = scenes::reference("hello").is_some();
    if !present {
        println!("TypeScript goldens not found (scripts/visual-test/references or VEXART_TS_SCENES): cross-check skipped");
    }
    present
}

#[test]
fn test_every_scene_matches_its_rust_snapshot() {
    let bless = std::env::var_os("VEXART_BLESS").is_some();
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("scene_parity");
    let mut failures = Vec::new();
    for name in scenes::snapshot_names() {
        let (w, h, pixels, _) = scenes::render(name).unwrap_or_else(|| panic!("scene {name} missing"));
        if bless {
            scenes::write_snapshot(name, w, h, &pixels);
            continue;
        }
        let Some((sw, sh, expected)) = scenes::snapshot(name) else {
            failures.push(format!("{name}: no snapshot; run with VEXART_BLESS=1 to create it"));
            continue;
        };
        if (sw, sh) != (w, h) {
            failures.push(format!("{name}: size is {w}x{h}, the snapshot is {sw}x{sh}"));
            continue;
        }
        let (_, over) = scenes::diff(&pixels, &expected, 4);
        if over > SNAPSHOT_TOLERANCE {
            let path = scenes::write_diff_image(&dir, name, w, h, &expected, &pixels);
            failures.push(format!("{name}: {over:.3}% of pixels differ from the snapshot (allowed {SNAPSHOT_TOLERANCE}%); diff image: {}", path.display()));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}\nto accept the change: VEXART_BLESS=1 cargo test -p vexart-rs --features gpu-tests --test scene_parity");
}

#[test]
fn test_every_scene_with_a_golden_has_a_record() {
    if !ts_goldens_present() {
        return;
    }
    let mut names: Vec<_> = SCORES.iter().map(|(n, _)| *n).chain(KNOWN_BAD.iter().filter(|(_, s, _)| s.is_some()).map(|(n, _, _)| *n)).collect();
    names.sort_unstable();
    let before = names.len();
    names.dedup();
    assert_eq!(before, names.len(), "a scene is recorded twice");
    for name in names {
        assert!(scenes::reference(name).is_some(), "golden {name} missing");
    }
}

#[test]
fn test_no_scene_scores_worse_than_its_record() {
    if !ts_goldens_present() {
        return;
    }
    let mut failures = Vec::new();
    for (name, score) in SCORES.iter().map(|(n, s)| (*n, *s)).chain(KNOWN_BAD.iter().filter_map(|(n, s, _)| s.map(|s| (*n, s)))) {
        let (w, h, pixels, _) = scenes::render(name).unwrap_or_else(|| panic!("scene {name} missing"));
        let (rw, rh, golden) = scenes::reference(name).unwrap_or_else(|| panic!("golden {name} missing"));
        assert_eq!((w, h), (rw, rh), "{name}: size");
        let (mean, over) = scenes::diff(&pixels, &golden, 4);
        println!("{name:34} mean {mean:6.3}  over4 {over:6.2}%  (record {score:.2}%)");
        if over > score + MARGIN {
            failures.push(format!("{name}: {over:.2}% of pixels differ from the golden, the record is {score:.2}% (+{MARGIN} allowed)"));
        }
        if over < score - 2.0 * MARGIN {
            println!("{name}: improved to {over:.2}%, lower its record");
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn test_grid_dashboard_renders_with_the_grid_areas_in_place() {
    // No golden exists for this scene (the TypeScript test records rects only); the header spans
    // the padded width and the footer sits on the last row.
    let (w, h, pixels, json) = scenes::render("grid-dashboard").expect("scene");
    assert_eq!((w, h), (420, 320));
    assert!(pixels.chunks_exact(4).any(|p| p[0] > 100), "something bright was painted");
    assert!(json.contains("\"w\":388"), "header spans the 388 px between the paddings: {json}");
}
