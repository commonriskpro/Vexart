//! `vexart new`: scaffold into a temp directory and check that the result compiles against the
//! local `vexart-rs`.

mod common;

use common::*;
use std::process::Command;

fn new(args: &[&str], dir: &std::path::Path) -> std::process::Output {
    Command::new(VEXART).arg("new").args(args).current_dir(dir).output().expect("run vexart new")
}

#[test]
fn a_scaffolded_app_depends_on_the_local_crate_and_compiles() {
    let temp = Temp::new("new");
    let out = new(&["demo-app"], &temp.0);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let app = temp.0.join("demo-app");
    let manifest = std::fs::read_to_string(app.join("Cargo.toml")).unwrap();
    assert!(manifest.contains("name = \"demo-app\""), "{manifest}");
    assert!(manifest.contains("vexart-rs = { path = "), "{manifest}");
    assert!(manifest.contains("#   vexart-rs = { version = "), "the way back to crates.io is shown:\n{manifest}");
    assert!(std::fs::read_to_string(app.join("src/main.rs")).unwrap().contains("AppOptions::new(\"demo-app\")"));
    assert_eq!(std::fs::read_to_string(app.join(".gitignore")).unwrap(), "/target\n");
    let readme = std::fs::read_to_string(app.join("README.md")).unwrap();
    assert!(readme.starts_with("# demo-app") && readme.contains("vexart dev") && readme.contains("cargo test") && !readme.contains("{{"), "{readme}");
    assert!(std::fs::read_to_string(app.join("src/main.rs")).unwrap().contains("AppConfig::headless"), "the project ships a headless test");

    // Resolve with the workspace's lock file so the check needs no network, and build into the
    // repository's own target directory (the dependencies are already compiled there).
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    std::fs::copy(root.join("Cargo.lock"), app.join("Cargo.lock")).unwrap();
    // The `vexart` binary sits directly in `target/<profile>/`; this test binary does not (newer
    // cargo layouts keep test executables under `target/<profile>/build/`).
    let profile_dir = std::path::Path::new(VEXART).parent().unwrap().to_path_buf();
    let mut check = Command::new(env!("CARGO"));
    check.args(["check", "--offline"]).current_dir(&app).env("CARGO_TARGET_DIR", profile_dir.parent().unwrap());
    // The same profile as this test binary (`release`, `fast`), so the compiled dependencies are reused.
    let profile = profile_dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if profile == "fast" {
        // A custom profile exists per workspace: define the same one in the scaffolded project.
        let mut text = std::fs::read_to_string(app.join("Cargo.toml")).unwrap();
        text.push_str("\n[profile.fast]\ninherits = \"release\"\nlto = false\ncodegen-units = 16\ndebug = false\nincremental = false\nstrip = \"none\"\n");
        std::fs::write(app.join("Cargo.toml"), text).unwrap();
    }
    if profile != "debug" {
        check.args(["--profile", &profile]);
    }
    let out = check.output().expect("cargo check");
    assert!(out.status.success(), "the scaffolded app does not compile:\n{}", String::from_utf8_lossy(&out.stderr));

    // And its own test passes: a new user starts from a green `cargo test`.
    let mut test = Command::new(env!("CARGO"));
    test.args(["test", "--offline"]).current_dir(&app).env("CARGO_TARGET_DIR", profile_dir.parent().unwrap());
    if profile != "debug" {
        test.args(["--profile", &profile]);
    }
    let out = test.output().expect("cargo test");
    assert!(out.status.success(), "the scaffolded app's test fails:\n{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
}

#[test]
fn registry_and_git_sources_are_written_as_asked_and_bad_input_is_refused() {
    let temp = Temp::new("new-sources");
    assert!(new(&["a", "--version", "0.3"], &temp.0).status.success());
    let manifest = std::fs::read_to_string(temp.0.join("a/Cargo.toml")).unwrap();
    assert!(manifest.contains("vexart-rs = { version = \"0.3\", features = [\"styled\", \"framework\"] }"), "{manifest}");
    assert!(new(&["b", "--git", "https://example.com/v.git", "--branch", "main"], &temp.0).status.success());
    assert!(std::fs::read_to_string(temp.0.join("b/Cargo.toml")).unwrap().contains("git = \"https://example.com/v.git\", branch = \"main\""));

    let again = new(&["a"], &temp.0);
    assert_eq!(again.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&again.stderr).contains("already exists"));
    assert_eq!(new(&["1bad"], &temp.0).status.code(), Some(2));
    assert_eq!(new(&["c", "--path", "/definitely/not/here"], &temp.0).status.code(), Some(2));
    assert!(!temp.0.join("c").exists(), "nothing is written when the arguments are refused");
}

#[test]
fn create_is_an_alias_and_build_is_explained() {
    let temp = Temp::new("new-alias");
    let out = Command::new(VEXART).args(["create", "x", "--version", "0.1"]).current_dir(&temp.0).output().unwrap();
    assert!(out.status.success());
    let build = Command::new(VEXART).arg("build").output().unwrap();
    assert_eq!(build.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&build.stderr).contains("cargo build --release"));
    let help = Command::new(VEXART).arg("--help").output().unwrap();
    assert!(String::from_utf8_lossy(&help.stdout).contains("There is no `build` command"));
}
