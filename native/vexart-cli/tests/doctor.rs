//! `vexart doctor`: off a terminal it reports the environment and the machine and skips the
//! probes; on a pty with a terminal emulator that answers, the probes come out as answered.

mod common;

use common::*;

fn doctor_off_terminal() -> (i32, String) {
    let out = std::process::Command::new(VEXART).arg("doctor").stdin(std::process::Stdio::null()).output().expect("run doctor");
    (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stdout).into_owned())
}

#[test]
fn off_a_terminal_the_probes_are_skipped_and_the_machine_is_reported() {
    let (code, text) = doctor_off_terminal();
    for needle in ["Terminal (inferred from the environment)", "kitty graphics     skipped (not a terminal)", "partial emission   skipped", "sgr-pixel mouse    skipped", "shared memory", "gpu "] {
        assert!(text.contains(needle), "missing {needle:?} in:\n{text}");
    }
    assert!(text.contains("shared memory      ok"), "a segment can be created here:\n{text}");
    // Exit status 1 exactly when the report says problems were found (no GPU on this machine).
    assert_eq!(code == 1, text.contains("problem(s) found"), "{text}");
    assert!(code == 0 || code == 1, "{text}");
}

#[test]
fn a_terminal_that_answers_gets_its_probes_reported_as_supported() {
    let dir = Temp::new("doctor");
    let mut pty = Pty::spawn(VEXART, &["doctor", "--timeout", "5000"], &dir.0, &[("TERM", "xterm-kitty")]);
    pty.respond = true;
    let status = pty.finish(60);
    let text = pty.text();
    assert!(matches!(status.code(), Some(0 | 1)), "{text}");
    assert!(text.contains("kitty graphics     yes"), "{text}");
    assert!(text.contains("sgr-pixel mouse    yes (mode 1016 is recognised, currently reset)"), "{text}");
    if text.contains("gpu                NO") {
        return; // no adapter on this machine: the partial-emission probe needs one
    }
    assert!(text.contains("partial emission   armed"), "{text}");
}

#[test]
fn a_terminal_that_is_silent_is_reported_without_hanging() {
    let dir = Temp::new("doctor-silent");
    let mut pty = Pty::spawn(VEXART, &["doctor", "--timeout", "300"], &dir.0, &[("TERM", "xterm-256color")]);
    let status = pty.finish(60);
    let text = pty.text();
    assert_eq!(status.code(), Some(1), "{text}");
    assert!(text.contains("kitty graphics     no (the terminal did not answer a status request"), "{text}");
}
