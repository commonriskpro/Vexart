//! Child processes as jobs: each in its own process group and, on a terminal, in the foreground
//! of it, the way a shell runs a command.
//!
//! Own group, so that stopping one signals the whole tree (cargo, the app, whatever the app
//! spawned) and leaves nothing behind. Foreground, so that the terminal's Ctrl+C reaches only the
//! job (the app decides what it means) and the job may change the terminal modes (an app that
//! enters raw mode from a background group would be stopped by SIGTTOU).

use std::io;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Child, Command, ExitStatus};
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::{Duration, Instant};

/// The last SIGINT, SIGTERM or SIGHUP delivered to this process (0: none).
static SIGNAL: AtomicI32 = AtomicI32::new(0);

extern "C" fn on_signal(sig: libc::c_int) {
    SIGNAL.store(sig, Ordering::SeqCst);
}

/// Handle SIGINT, SIGTERM and SIGHUP by recording them (see [`signalled`]), and ignore the
/// terminal-access signals so this process can take the foreground back after a job.
pub fn install_signals() {
    // SAFETY: `on_signal` only stores to an atomic.
    unsafe {
        for sig in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
            libc::signal(sig, on_signal as *const () as libc::sighandler_t);
        }
        libc::signal(libc::SIGTTOU, libc::SIG_IGN);
        libc::signal(libc::SIGTTIN, libc::SIG_IGN);
    }
}

/// The signal this process was asked to stop with, if any.
pub fn signalled() -> Option<i32> {
    match SIGNAL.load(Ordering::SeqCst) {
        0 => None,
        sig => Some(sig),
    }
}

/// The controlling terminal as `dev` found it.
pub struct Tty {
    saved: Option<libc::termios>,
}

impl Tty {
    pub fn capture() -> Tty {
        // SAFETY: `termios` is plain data; `tcgetattr` fills it or fails.
        let saved = unsafe {
            let mut t: libc::termios = std::mem::zeroed();
            (libc::isatty(0) == 1 && libc::tcgetattr(0, &mut t) == 0).then_some(t)
        };
        Tty { saved }
    }

    pub fn is_tty(&self) -> bool {
        self.saved.is_some()
    }

    /// Take the foreground back and put the input modes back as they were.
    pub fn reclaim(&self) {
        let Some(saved) = &self.saved else { return };
        // SAFETY: plain syscalls on fd 0; SIGTTOU is ignored so they cannot stop this process.
        unsafe {
            libc::tcsetpgrp(0, libc::getpgrp());
            libc::tcsetattr(0, libc::TCSADRAIN, saved);
        }
    }
}

/// What an app that restored the terminal itself exits with: success, or 128 plus SIGHUP,
/// SIGINT or SIGTERM (the frontend's handlers restore, then exit with that).
pub fn left_terminal_restored(status: ExitStatus) -> bool {
    matches!(status.code(), Some(0 | 129 | 130 | 143))
}

/// Whether the exit means "the user asked to quit" (as opposed to a crash).
pub fn quit_code(status: ExitStatus) -> Option<i32> {
    match (status.code(), status.signal()) {
        (Some(code @ (0 | 129 | 130 | 143)), _) => Some(code),
        (_, Some(sig @ (libc::SIGINT | libc::SIGTERM | libc::SIGHUP))) => Some(128 + sig),
        _ => None,
    }
}

/// A running child and its process group.
pub struct Job {
    child: Child,
    pgid: i32,
}

impl Job {
    pub fn spawn(mut cmd: Command, foreground: bool) -> io::Result<Job> {
        // SAFETY: only async-signal-safe calls between fork and exec.
        unsafe {
            cmd.pre_exec(move || {
                libc::setpgid(0, 0);
                if foreground {
                    libc::signal(libc::SIGTTOU, libc::SIG_IGN);
                    libc::tcsetpgrp(0, libc::getpid());
                }
                // Dispositions set to ignore survive exec: give the job the defaults.
                libc::signal(libc::SIGTTOU, libc::SIG_DFL);
                libc::signal(libc::SIGTTIN, libc::SIG_DFL);
                Ok(())
            });
        }
        let child = cmd.spawn()?;
        let pgid = child.id() as i32;
        // The same call the child makes, so neither side races the other.
        // SAFETY: plain syscalls.
        unsafe {
            libc::setpgid(pgid, pgid);
            if foreground {
                libc::tcsetpgrp(0, pgid);
            }
        }
        Ok(Job { child, pgid })
    }

    pub fn try_wait(&mut self) -> Option<ExitStatus> {
        self.child.try_wait().ok().flatten()
    }

    fn signal_group(&self, sig: i32) {
        // SAFETY: signalling the group this job created.
        unsafe { libc::killpg(self.pgid, sig) };
    }

    fn wait_for(&mut self, limit: Duration) -> Option<ExitStatus> {
        let deadline = Instant::now() + limit;
        loop {
            if let Some(status) = self.try_wait() {
                return Some(status);
            }
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Ask the whole group to terminate; after `grace`, kill it. Whatever the group's leader did,
    /// no member outlives this call. Returns the leader's status.
    pub fn stop(mut self, grace: Duration) -> ExitStatus {
        let status = match self.try_wait() {
            Some(status) => status,
            None => {
                self.signal_group(libc::SIGTERM);
                match self.wait_for(grace) {
                    Some(status) => status,
                    None => {
                        self.signal_group(libc::SIGKILL);
                        self.child.wait().unwrap_or_else(|_| ExitStatus::from_raw(0))
                    }
                }
            }
        };
        // The leader is gone; members that ignored SIGTERM, or were left behind, are not.
        self.kill_leftovers();
        status
    }

    /// SIGKILL what is left of the group once its leader has exited.
    pub fn kill_leftovers(&self) {
        // SAFETY: signal 0 only probes; the group id is held by any remaining member, so it
        // cannot name an unrelated group.
        if unsafe { libc::killpg(self.pgid, 0) } == 0 {
            self.signal_group(libc::SIGKILL);
        }
    }
}
