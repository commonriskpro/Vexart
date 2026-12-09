//! Helpers shared by the process-level tests: a temp directory, a pty to run `vexart` on, and a
//! tiny fixture app that behaves like a terminal app without needing a GPU.
#![allow(dead_code)]

use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

pub const VEXART: &str = env!("CARGO_BIN_EXE_vexart");

/// A directory removed on drop.
pub struct Temp(pub PathBuf);

impl Temp {
    pub fn new(tag: &str) -> Temp {
        // The counter keeps concurrent tests apart: a clock alone ticks too coarsely for that.
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let serial = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("vexart-cli-{tag}-{}-{serial}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn contains(hay: &[u8], needle: &[u8]) -> bool {
    find(hay, needle).is_some()
}

pub fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

pub fn alive(pid: i32) -> bool {
    unsafe { libc::kill(pid, 0) == 0 }
}

/// A child on a fresh pty, its controlling terminal (160x50 cells).
pub struct Pty {
    pub master: i32,
    pub child: Child,
    pub out: Vec<u8>,
    answered: usize,
    pub respond: bool,
}

impl Pty {
    pub fn spawn(program: &str, args: &[&str], dir: &Path, env: &[(&str, &str)]) -> Pty {
        let (mut master, mut slave) = (0, 0);
        let ws = libc::winsize { ws_row: 50, ws_col: 160, ws_xpixel: 1280, ws_ypixel: 800 };
        let rc = unsafe { libc::openpty(&mut master, &mut slave, std::ptr::null_mut(), std::ptr::null_mut(), &ws as *const _ as *mut _) };
        assert_eq!(rc, 0, "openpty");
        let dup = |fd: i32| unsafe { OwnedFd::from_raw_fd(libc::dup(fd)) };
        let mut cmd = Command::new(program);
        cmd.args(args).current_dir(dir).stdin(Stdio::from(dup(slave))).stdout(Stdio::from(dup(slave))).stderr(Stdio::from(dup(slave)));
        for (k, v) in env {
            cmd.env(k, v);
        }
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                libc::ioctl(0, libc::TIOCSCTTY as _, 0);
                Ok(())
            });
        }
        let child = cmd.spawn().expect("spawn");
        unsafe {
            libc::close(slave);
            let fl = libc::fcntl(master, libc::F_GETFL);
            libc::fcntl(master, libc::F_SETFL, fl | libc::O_NONBLOCK);
        }
        Pty { master, child, out: Vec::new(), answered: 0, respond: false }
    }

    pub fn write(&self, bytes: &[u8]) {
        unsafe { libc::write(self.master, bytes.as_ptr() as *const _, bytes.len()) };
    }

    /// Read what the child wrote so far.
    pub fn pump(&mut self) {
        let mut buf = [0u8; 65536];
        let mut fds = [libc::pollfd { fd: self.master, events: libc::POLLIN, revents: 0 }];
        unsafe { libc::poll(fds.as_mut_ptr(), 1, 20) };
        loop {
            let n = unsafe { libc::read(self.master, buf.as_mut_ptr() as *mut _, buf.len()) };
            if n <= 0 {
                break;
            }
            self.out.extend_from_slice(&buf[..n as usize]);
        }
        if self.respond {
            self.answer_queries();
        }
    }

    /// Play a Kitty-capable terminal: answer the queries `vexart doctor` sends.
    fn answer_queries(&mut self) {
        let fresh = self.out[self.answered..].to_vec();
        if !contains(&fresh, b"\x1b[5n") {
            return; // wait for the whole round: the status request ends each one
        }
        self.answered = self.out.len();
        let mut reply = Vec::new();
        if contains(&fresh, b"a=q") {
            reply.extend_from_slice(b"\x1b_Gi=31;OK\x1b\\");
        }
        if let Some(at) = find(&fresh, b"a=f,") {
            let rest = &fresh[at..];
            if let Some(i) = find(rest, b",i=") {
                let digits: Vec<u8> = rest[i + 3..].iter().copied().take_while(u8::is_ascii_digit).collect();
                reply.extend_from_slice(format!("\x1b_Gi={};OK\x1b\\", String::from_utf8_lossy(&digits)).as_bytes());
            }
        }
        if contains(&fresh, b"?1016$p") {
            reply.extend_from_slice(b"\x1b[?1016;2$y");
        }
        reply.extend_from_slice(b"\x1b[0n");
        self.write(&reply);
    }

    pub fn wait_for(&mut self, needle: &str, secs: u64) {
        self.wait_for_after(needle, 0, secs);
    }

    /// Wait for `needle` to appear at or after byte `from`; returns its offset.
    pub fn wait_for_after(&mut self, needle: &str, from: usize, secs: u64) -> usize {
        let deadline = Instant::now() + Duration::from_secs(secs);
        loop {
            if let Some(at) = find(&self.out[from.min(self.out.len())..], needle.as_bytes()) {
                return from + at;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {needle:?}; output so far:\n{}", String::from_utf8_lossy(&self.out));
            self.pump();
        }
    }

    pub fn finish(&mut self, secs: u64) -> ExitStatus {
        let deadline = Instant::now() + Duration::from_secs(secs);
        loop {
            self.pump();
            if let Some(status) = self.child.try_wait().expect("try_wait") {
                for _ in 0..5 {
                    self.pump();
                }
                return status;
            }
            assert!(Instant::now() < deadline, "the child did not exit; output so far:\n{}", String::from_utf8_lossy(&self.out));
        }
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.out).into_owned()
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        // SIGTERM first: `vexart dev` stops its app and the app's group on it, so a failed test
        // leaves no process behind. The kill is for a child that is stuck.
        unsafe { libc::kill(self.child.id() as i32, libc::SIGTERM) };
        let deadline = Instant::now() + Duration::from_secs(5);
        while self.child.try_wait().ok().flatten().is_none() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        unsafe { libc::close(self.master) };
    }
}

pub fn exit_code(status: ExitStatus) -> i32 {
    status.code().unwrap_or_else(|| 128 + status.signal().unwrap_or(0))
}

const FIXTURE_MANIFEST: &str = "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n";

/// A terminal app in miniature: enters the alternate screen and a mouse mode (as the frontend
/// does), prints a marker line with its pid, spawns a `sleep` child in its group, and idles.
/// Std only, so it builds in a second and needs no GPU. It leaves the terminal as it found it
/// only if it is allowed to exit by itself, which it never does: whoever stops it must restore.
pub fn fixture_source(version: &str) -> String {
    format!(
        r#"fn main() {{
    use std::io::Write;
    let sleeper = std::process::Command::new("sleep").arg("300").spawn().expect("sleep");
    let mut out = std::io::stdout();
    write!(out, "\x1b[?1049h\x1b[?1003h\x1b[?1016hFIXTURE-{version} pid={{}} child={{}}\n", std::process::id(), sleeper.id()).unwrap();
    out.flush().unwrap();
    loop {{
        std::thread::sleep(std::time::Duration::from_millis(100));
    }}
}}
"#
    )
}

pub struct Fixture {
    pub dir: Temp,
}

impl Fixture {
    pub fn new(version: &str) -> Fixture {
        let dir = Temp::new("fixture");
        std::fs::create_dir_all(dir.0.join("src")).unwrap();
        std::fs::write(dir.0.join("Cargo.toml"), FIXTURE_MANIFEST).unwrap();
        let fixture = Fixture { dir };
        fixture.write(&fixture_source(version));
        fixture
    }

    pub fn write(&self, source: &str) {
        std::fs::write(self.dir.0.join("src/main.rs"), source).unwrap();
    }

    pub fn path(&self) -> &Path {
        &self.dir.0
    }

    /// `vexart dev` on a pty in the fixture directory, building into a target directory of its own.
    pub fn dev(&self) -> Pty {
        let target = self.dir.0.join("target");
        Pty::spawn(VEXART, &["dev", "--debounce", "150"], &self.dir.0, &[("CARGO_TARGET_DIR", target.to_str().unwrap()), ("TERM", "xterm-256color")])
    }
}

/// The pids a fixture printed after `from`: `(pid, child)` of its latest marker line for `version`.
pub fn pids(pty: &Pty, version: &str) -> (i32, i32) {
    let text = pty.text();
    let line = text.lines().rev().find(|l| l.contains(&format!("FIXTURE-{version} "))).expect("marker line");
    let number = |key: &str| line.split(key).nth(1).unwrap().split(|c: char| !c.is_ascii_digit()).next().unwrap().parse::<i32>().unwrap();
    (number("pid="), number("child="))
}

/// Wait until `pid` is gone (the kernel may take a moment to reap a killed group).
pub fn wait_dead(pid: i32, what: &str) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while alive(pid) {
        assert!(Instant::now() < deadline, "{what} (pid {pid}) is still alive: an orphan");
        std::thread::sleep(Duration::from_millis(20));
    }
}
