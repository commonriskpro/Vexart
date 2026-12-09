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
#![cfg(feature = "gpu-tests")]

mod scenes;

/// Percent of pixels that may differ from the checked-in snapshot by more than 4 in a channel.
const SNAPSHOT_TOLERANCE: f64 = 0.1;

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
fn test_grid_dashboard_renders_with_the_grid_areas_in_place() {
    // The header spans the padded width and the footer sits on the last row.
    let (w, h, pixels, json) = scenes::render("grid-dashboard").expect("scene");
    assert_eq!((w, h), (420, 320));
    assert!(pixels.chunks_exact(4).any(|p| p[0] > 100), "something bright was painted");
    assert!(json.contains("\"w\":388"), "header spans the 388 px between the paddings: {json}");
}
