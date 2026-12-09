//! `vexart dev` as a real process on a pty, watching a tiny fixture app: restart on change, the
//! terminal restored before compiler errors, recovery after the fix, debouncing, and Ctrl+C
//! leaving neither the app nor its children behind.

mod common;

use common::*;

const LEAVE: &str = "\x1b[?1049l";

#[test]
fn a_change_restarts_the_app_and_restores_the_terminal_in_between() {
    let fixture = Fixture::new("v1");
    let mut dev = fixture.dev();
    dev.wait_for("FIXTURE-v1", 120);
    let (first, first_child) = pids(&dev, "v1");
    let mark = dev.out.len();

    fixture.write(&fixture_source("v2"));
    let at = dev.wait_for_after("FIXTURE-v2", mark, 120);
    let leave = find(&dev.out[mark..at], LEAVE.as_bytes());
    assert!(leave.is_some(), "the alternate screen was left between the two runs:\n{}", dev.text());
    wait_dead(first, "the first app");
    wait_dead(first_child, "the first app's child process");
    let (second, second_child) = pids(&dev, "v2");
    assert_ne!(first, second);

    dev.write(b"\x03");
    assert_eq!(exit_code(dev.finish(30)), 130);
    wait_dead(second, "the second app");
    wait_dead(second_child, "the second app's child process");
}

#[test]
fn compiler_errors_are_shown_on_a_restored_terminal_and_the_fix_relaunches() {
    let fixture = Fixture::new("v1");
    let mut dev = fixture.dev();
    dev.wait_for("FIXTURE-v1", 120);
    let mark = dev.out.len();

    fixture.write("fn main( {\n");
    let error = dev.wait_for_after("error", mark, 120);
    let leave = find(&dev.out[mark..error], LEAVE.as_bytes());
    assert!(leave.is_some(), "the terminal was restored before the compiler output:\n{}", dev.text());
    dev.wait_for_after("waiting for changes", error, 30);

    // Still watching: a second broken save is reported again, then the fix runs.
    let mark = dev.out.len();
    fixture.write("fn main() { let x: u32 = \"no\"; }\n");
    dev.wait_for_after("mismatched types", mark, 120);
    fixture.write(&fixture_source("v3"));
    dev.wait_for_after("FIXTURE-v3", mark, 120);
    let (pid, child) = pids(&dev, "v3");

    dev.write(b"\x03");
    assert_eq!(exit_code(dev.finish(30)), 130);
    wait_dead(pid, "the app");
    wait_dead(child, "the app's child process");
}

#[test]
fn ctrl_c_while_waiting_after_a_failed_build_quits() {
    let fixture = Fixture::new("v1");
    fixture.write("fn main( {\n");
    let mut dev = fixture.dev();
    dev.wait_for("waiting for changes", 120);
    dev.write(b"\x03");
    assert_eq!(exit_code(dev.finish(30)), 130);
}

#[test]
fn a_burst_of_saves_causes_one_restart() {
    let fixture = Fixture::new("v1");
    let mut dev = fixture.dev();
    dev.wait_for("FIXTURE-v1", 120);
    let mark = dev.out.len();
    for version in ["v2", "v3", "v4"] {
        fixture.write(&fixture_source(version));
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    dev.wait_for_after("FIXTURE-v4", mark, 120);
    let text = String::from_utf8_lossy(&dev.out[mark..]).into_owned();
    assert!(!text.contains("FIXTURE-v2") && !text.contains("FIXTURE-v3"), "the intermediate saves were never built:\n{text}");
    dev.write(b"\x03");
    assert_eq!(exit_code(dev.finish(30)), 130);
}

#[test]
fn an_app_that_ignores_sigterm_is_killed_after_the_grace_period_with_its_children_and_the_terminal_reset() {
    // The fixture replaces itself with a shell that ignores SIGTERM (so the group leader will not
    // go quietly), keeps the mouse mode on, and has children of its own.
    let fixture = Fixture::new("v1");
    fixture.write(
        r#"fn main() {
    use std::os::unix::process::CommandExt;
    let script = "trap '' TERM; printf '\\033[?1049h\\033[?1003hSTUBBORN\\n'; sleep 300 & echo CHILD=$!; while :; do sleep 1; done";
    let error = std::process::Command::new("sh").args(["-c", script]).exec();
    panic!("{error}");
}
"#,
    );
    let mut dev = fixture.dev();
    dev.wait_for("CHILD=", 120);
    let text = dev.text();
    let child: i32 = text.split("CHILD=").nth(1).unwrap().split(|c: char| !c.is_ascii_digit()).next().unwrap().parse().unwrap();
    let mark = dev.out.len();
    fixture.write("fn main( {\n");
    let error = dev.wait_for_after("error", mark, 120);
    assert!(find(&dev.out[mark..error], b"\x1b[?1003l").is_some(), "mouse reporting was switched off after the kill:\n{}", dev.text());
    assert!(find(&dev.out[mark..error], LEAVE.as_bytes()).is_some());
    wait_dead(child, "the stubborn app's child process");
    dev.write(b"\x03");
    assert_eq!(exit_code(dev.finish(30)), 130);
}

#[test]
fn sigterm_to_dev_stops_the_app_and_exits() {
    let fixture = Fixture::new("v1");
    let mut dev = fixture.dev();
    dev.wait_for("FIXTURE-v1", 120);
    let (pid, child) = pids(&dev, "v1");
    unsafe { libc::kill(dev.child.id() as i32, libc::SIGTERM) };
    assert_eq!(exit_code(dev.finish(30)), 143);
    wait_dead(pid, "the app");
    wait_dead(child, "the app's child process");
    assert!(contains(&dev.out, LEAVE.as_bytes()), "the terminal was restored");
}
