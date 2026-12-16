//! Without the `devtools` feature none of the server is compiled in: an app built without it carries
//! no trace of the socket (the environment variable that turns it on is not even in the binary),
//! while the same app built with it does (so the check is not vacuous).

use std::process::Command;

/// `target/<profile>`: the parent of the `deps` (classic layout) or `build` (cargo's newer
/// build-dir layout) directory that holds this test executable.
fn profile_dir() -> std::path::PathBuf {
    let exe = std::env::current_exe().expect("test exe");
    let marker = exe.ancestors().find(|a| a.file_name().is_some_and(|n| n == "deps" || n == "build")).expect("target/<profile>/{deps,build}");
    marker.parent().expect("target/<profile>").to_path_buf()
}

/// Build `example` (optionally with `devtools`) and return its bytes.
fn build(example: &str, features: Option<&str>) -> Vec<u8> {
    let profile = profile_dir();
    let mut cargo = Command::new(env!("CARGO"));
    cargo.args(["build", "-p", "vexart-rs", "--example", example]);
    if let Some(f) = features {
        cargo.args(["--features", f]);
    }
    // The profile this test binary was built with (`release`, `fast`), so the example lands next to it.
    let name = profile.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if name != "debug" {
        cargo.args(["--profile", &name]);
    }
    assert!(cargo.status().unwrap().success(), "building {example}");
    std::fs::read(profile.join("examples").join(example)).unwrap()
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

#[test]
fn an_app_built_without_the_feature_has_no_devtools_code() {
    // Both builds happen in one test: they share the example's output path, so they must not interleave.
    let without = build("counter", None);
    assert!(!contains(&without, b"VEXART_DEVTOOLS"), "no devtools code without the feature");
    let with = build("devtools_app", Some("devtools"));
    assert!(contains(&with, b"VEXART_DEVTOOLS"), "the feature compiles the server in");
    // The check above must not be an accident of one binary being a different program.
    assert!(!contains(&without, b"vexart-devtools-socket") && !contains(&without, b"vexart: devtools not started"));
}
