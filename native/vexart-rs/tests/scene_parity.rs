//! The Rust equivalents of the TypeScript visual-test scenes against the checked-in goldens
//! (`scripts/visual-test/references`). Needs a real adapter:
//! `cargo test -p vexart-rs --features gpu-tests --test scene_parity`.
//!
//! The goldens are not a clean reference: re-rendering the TypeScript scenes today does not
//! reproduce many of them (a stale font or text pass, scenes edited since). So the tolerance of a
//! scene is what the TypeScript engine itself scores against its golden, `TS_OVER4`, the share of
//! pixels differing by more than 4 in some channel, plus `MARGIN` points. That bounds the Rust
//! frontend by the engine's own drift: a layout, colour or effect error moves far more pixels than
//! that. Scenes whose tree is degenerate (TypeScript lets text shrink to nothing in an
//! overflowing row, taffy keeps its minimum content) have their own, larger margin below.
#![cfg(feature = "gpu-tests")]

mod scenes;

/// (scene, percentage of pixels the TypeScript render differs from its golden by).
const TS_OVER4: [(&str, f64); 41] = [
    ("app-framework", 52.05),
    ("colors", 0.0),
    ("components-avatar-badge", 5.63),
    ("components-button-sizes", 10.63),
    ("components-button-variants", 8.90),
    ("components-checkbox-switch", 4.39),
    ("components-combobox", 14.86),
    ("components-dialog", 35.66),
    ("components-dropdown", 14.69),
    ("components-input", 3.01),
    ("components-list", 2.99),
    ("components-progress", 6.20),
    ("components-radio-slider", 3.49),
    ("components-select", 14.60),
    ("components-skeleton-separator", 18.10),
    ("components-table", 21.60),
    ("components-tabs-default", 6.54),
    ("components-tabs-line", 8.09),
    ("components-virtual-list", 3.23),
    // The TypeScript render of today draws three thin lines instead of the glass panels (35.5%
    // off its golden); the golden is the right picture, so the tolerance is the plain margin.
    ("effects-backdrop-blur", 0.0),
    ("effects-backdrop-filters", 2.89),
    ("effects-corner-radii", 2.14),
    ("effects-glow", 2.02),
    ("effects-gradient-linear", 2.69),
    ("effects-gradient-radial", 2.93),
    ("effects-opacity", 2.19),
    ("effects-shadow", 6.60),
    ("effects-transform-rotate", 1.89),
    ("effects-transform-scale", 2.53),
    ("hello", 0.81),
    ("interaction-focus", 1.81),
    ("interaction-hover", 1.79),
    ("interaction-press", 1.93),
    ("layout", 0.22),
    ("primitives-border-padding", 4.04),
    ("primitives-canvas", 2.17),
    ("primitives-floating", 1.44),
    ("primitives-scroll", 2.53),
    ("primitives-sizing", 2.02),
    ("theming-cards", 48.44),
    ("theming-typography", 10.42),
];

const MARGIN: f64 = 4.0;

/// Scenes with a margin of their own, and why.
fn margin(name: &str) -> f64 {
    match name {
        // The page is a row whose children overflow: TypeScript shrinks the buttons' text to zero
        // width, taffy stops at the minimum content.
        "app-framework" => 14.0,
        // The same overflow in the slider rows: the value label is gone in TypeScript.
        "components-radio-slider" => 8.0,
        _ => MARGIN,
    }
}

#[test]
fn test_scenes_stay_within_the_typescript_engines_own_drift_of_the_goldens() {
    let mut failures = Vec::new();
    for (name, ts) in TS_OVER4 {
        let (w, h, pixels, _) = scenes::render(name).unwrap_or_else(|| panic!("scene {name} missing"));
        let (rw, rh, golden) = scenes::reference(name).unwrap_or_else(|| panic!("golden {name} missing"));
        assert_eq!((w, h), (rw, rh), "{name}: size");
        let (mean, over) = scenes::diff(&pixels, &golden, 4);
        println!("{name:34} mean {mean:6.3}  over4 {over:6.2}%  (TypeScript {ts:.2}%)");
        if over > ts + margin(name) {
            failures.push(format!("{name}: {over:.2}% of pixels differ, the TypeScript render's own drift is {ts:.2}%"));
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
