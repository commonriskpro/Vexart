//! The `interactive` example as a real child process under a pty: what the terminal is left
//! with after a normal exit, a panic, SIGINT, SIGTERM and SIGHUP, and the refusal to run when
//! stdout is not a terminal. Needs a GPU (the example renders), hence the `gpu-tests` feature
//! for the pty cases; the refusal case does not touch the GPU.

use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// `target/<profile>`: the parent of the `deps` (classic layout) or `build` (cargo's newer
/// build-dir layout) directory that holds this test executable.
fn profile_dir() -> std::path::PathBuf {
    let exe = std::env::current_exe().expect("test exe");
    let marker = exe.ancestors().find(|a| a.file_name().is_some_and(|n| n == "deps" || n == "build")).expect("target/<profile>/{deps,build}");
    marker.parent().expect("target/<profile>").to_path_buf()
}

/// `target/<profile>/examples/<name>`, found from the test executable's own path.
fn example(name: &str) -> std::path::PathBuf {
    let profile = profile_dir();
    let path = profile.join("examples").join(name);
    // `cargo test` builds examples only for a whole-package run: build them here (once) when a
    // single test target was asked for.
    static BUILD: std::sync::Once = std::sync::Once::new();
    BUILD.call_once(|| {
        let mut cargo = Command::new(env!("CARGO"));
        cargo.args(["build", "-p", "vexart-rs", "--example", "interactive", "--example", "counter"]);
        // The profile this test binary was built with (`release`, `fast`), so the example lands next to it.
        let name = profile.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if name != "debug" {
            cargo.args(["--profile", &name]);
        }
        assert!(cargo.status().expect("cargo build").success(), "building the examples");
    });
    assert!(path.exists(), "example binary {path:?} was not built");
    path
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

fn count(hay: &[u8], needle: &[u8]) -> usize {
    hay.windows(needle.len()).filter(|w| *w == needle).count()
}

/// A child on a fresh pty (its controlling terminal, 160x50 cells of 8x16 pixels).
struct Pty {
    master: i32,
    child: Child,
    out: Vec<u8>,
}

impl Pty {
    fn spawn(args: &[&str]) -> Pty {
        let (mut master, mut slave) = (0, 0);
        let ws = libc::winsize { ws_row: 50, ws_col: 160, ws_xpixel: 1280, ws_ypixel: 800 };
        let rc = unsafe { libc::openpty(&mut master, &mut slave, std::ptr::null_mut(), std::ptr::null_mut(), &ws as *const _ as *mut _) };
        assert_eq!(rc, 0, "openpty");
        let dup = |fd: i32| unsafe { OwnedFd::from_raw_fd(libc::dup(fd)) };
        let mut cmd = Command::new(example("interactive"));
        cmd.args(args).stdin(Stdio::from(dup(slave))).stdout(Stdio::from(dup(slave))).stderr(Stdio::from(dup(slave)));
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                libc::ioctl(0, libc::TIOCSCTTY as _, 0);
                Ok(())
            });
        }
        let child = cmd.spawn().expect("spawn interactive");
        unsafe { libc::close(slave) };
        unsafe {
            let fl = libc::fcntl(master, libc::F_GETFL);
            libc::fcntl(master, libc::F_SETFL, fl | libc::O_NONBLOCK);
        }
        Pty { master, child, out: Vec::new() }
    }

    /// Read what the child wrote so far; returns false at end of output.
    fn pump(&mut self) -> bool {
        let mut buf = [0u8; 65536];
        let mut fds = [libc::pollfd { fd: self.master, events: libc::POLLIN, revents: 0 }];
        unsafe { libc::poll(fds.as_mut_ptr(), 1, 20) };
        loop {
            let n = unsafe { libc::read(self.master, buf.as_mut_ptr() as *mut _, buf.len()) };
            if n > 0 {
                self.out.extend_from_slice(&buf[..n as usize]);
                continue;
            }
            return n < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::WouldBlock;
        }
    }

    fn wait_for(&mut self, needle: &[u8], secs: u64) {
        let deadline = Instant::now() + Duration::from_secs(secs);
        while !contains(&self.out, needle) {
            assert!(Instant::now() < deadline, "timed out waiting for {:?}; got {} bytes", String::from_utf8_lossy(needle), self.out.len());
            self.pump();
        }
    }

    /// Wait for the child to exit and collect the rest of its output.
    fn finish(&mut self, secs: u64) -> std::process::ExitStatus {
        let deadline = Instant::now() + Duration::from_secs(secs);
        loop {
            self.pump();
            if let Some(status) = self.child.try_wait().expect("try_wait") {
                for _ in 0..5 {
                    self.pump();
                }
                return status;
            }
            assert!(Instant::now() < deadline, "child did not exit");
        }
    }

    fn signal(&self, sig: i32) {
        unsafe { libc::kill(self.child.id() as i32, sig) };
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        unsafe { libc::close(self.master) };
    }
}

const ENTER: &[u8] = b"\x1b[?1049h";
/// The tail `leave_sequence` ends with: delete images, show the cursor, leave the alternate screen.
const LEAVE_TAIL: &[u8] = b"\x1b_Ga=d,d=A,q=2\x1b\\\x1b[?25h\x1b[?1049l";

fn started() -> Pty {
    let mut pty = Pty::spawn(&[]);
    pty.wait_for(ENTER, 30);
    // The first frame is a Kitty graphics command.
    pty.wait_for(b"\x1b_G", 30);
    pty
}

fn assert_restored(pty: &Pty) {
    assert!(contains(&pty.out, LEAVE_TAIL), "leave sequence missing at exit");
    assert_eq!(count(&pty.out, b"\x1b[?1049l"), 1, "the alternate screen is left exactly once");
    assert!(pty.out.ends_with(LEAVE_TAIL) || contains(&pty.out[pty.out.len().saturating_sub(4096)..], LEAVE_TAIL), "nothing but trailing output after the leave sequence");
}

#[cfg(feature = "gpu-tests")]
#[test]
fn test_normal_exit_restores_the_terminal() {
    let mut pty = started();
    // Raw mode turns Ctrl+C into a byte the app treats as quit.
    unsafe { libc::write(pty.master, b"\x03".as_ptr() as *const _, 1) };
    let status = pty.finish(30);
    assert!(status.success(), "exit status {status:?}");
    assert_restored(&pty);
}

#[cfg(feature = "gpu-tests")]
#[test]
fn test_panic_restores_the_terminal() {
    let mut pty = Pty::spawn(&["--panic-after", "400"]);
    let status = pty.finish(60);
    assert!(!status.success(), "a panic must not exit with success");
    // The release profile unwinds: an uncontained panic exits with the panic status, not SIGABRT.
    assert_eq!(status.code(), Some(101), "exit status {status:?} (signal {:?})", status.signal());
    assert!(contains(&pty.out, ENTER));
    assert_restored(&pty);
}

/// A panic inside an `error_boundary` is contained in the release binary too (the profile
/// unwinds): reported, the app keeps running, and the terminal is not restored by the panic hook.
/// Then a normal quit restores it once.
#[cfg(feature = "gpu-tests")]
#[test]
fn test_a_contained_panic_keeps_the_app_running_and_leaves_the_terminal_alone() {
    let mut pty = Pty::spawn(&["--contained-panic-after", "300"]);
    pty.wait_for(ENTER, 30);
    pty.wait_for(b"CONTAINED-PANIC deliberate panic inside a boundary (panicked: true)", 30);
    // The app is still running and still on the alternate screen: nothing was restored.
    let deadline = Instant::now() + Duration::from_millis(700);
    while Instant::now() < deadline {
        pty.pump();
    }
    assert!(pty.child.try_wait().expect("try_wait").is_none(), "the app survived the panic");
    assert!(!contains(&pty.out, b"\x1b[?1049l"), "the panic hook must not restore the terminal for a contained panic");
    unsafe { libc::write(pty.master, b"\x03".as_ptr() as *const _, 1) };
    let status = pty.finish(30);
    assert!(status.success(), "exit status {status:?}");
    assert_restored(&pty);
}

#[cfg(feature = "gpu-tests")]
fn signal_case(sig: i32) {
    let mut pty = started();
    pty.signal(sig);
    let status = pty.finish(30);
    // The handler restores the terminal and exits with 128 + signal.
    assert_eq!(status.code(), Some(128 + sig), "exit status {status:?} (signal {:?})", status.signal());
    assert_restored(&pty);
}

#[cfg(feature = "gpu-tests")]
#[test]
fn test_sigint_restores_the_terminal() {
    signal_case(libc::SIGINT);
}

#[cfg(feature = "gpu-tests")]
#[test]
fn test_sigterm_restores_the_terminal() {
    signal_case(libc::SIGTERM);
}

#[cfg(feature = "gpu-tests")]
#[test]
fn test_sighup_restores_the_terminal() {
    signal_case(libc::SIGHUP);
}

/// `counter` with stdout not a terminal: it must refuse before touching the GPU, say why, and
/// write no escape sequence to the pipe.
#[test]
fn test_non_tty_stdout_is_refused() {
    let out = Command::new(example("counter")).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).output().expect("run counter");
    assert!(!out.status.success(), "must refuse");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("NotATerminal") || err.contains("not a terminal"), "stderr: {err}");
    assert!(out.stdout.is_empty(), "nothing may be written to a non-terminal stdout: {} bytes", out.stdout.len());
}
