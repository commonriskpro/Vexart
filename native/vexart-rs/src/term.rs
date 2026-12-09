//! Terminal lifecycle: raw stdin, hidden cursor, pixel size from ioctl, clean restore on
//! drop, on signals and on panic. Only used with `Presentation::Stdout`.

use std::cell::Cell;
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};

static ACTIVE: AtomicBool = AtomicBool::new(false);
static mut SAVED: Option<libc::termios> = None;

thread_local! {
    /// The current thread is inside [`contain`]: a panic here is caught and reported to the app
    /// thread, it must not tear the terminal down.
    static CONTAINED: Cell<bool> = const { Cell::new(false) };
}

/// Run `f` and turn a panic into an `Err` with its message. The panic hook leaves the terminal
/// alone while `f` runs on this thread: worker threads (image decode, background tasks) report the
/// failure to the app, which keeps running and drawing.
pub(crate) fn contain<T>(f: impl FnOnce() -> T) -> Result<T, String> {
    catch(f).map_err(|text| format!("panicked: {text}"))
}

/// [`contain`] with the bare panic message as the error.
pub(crate) fn catch<T>(f: impl FnOnce() -> T) -> Result<T, String> {
    let outer = CONTAINED.with(|c| c.replace(true));
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    CONTAINED.with(|c| c.set(outer));
    result.map_err(|payload| {
        let text = payload.downcast_ref::<&str>().map(|s| (*s).to_owned()).or_else(|| payload.downcast_ref::<String>().cloned());
        text.unwrap_or_else(|| "(no message)".to_owned())
    })
}

fn contained() -> bool {
    CONTAINED.with(Cell::get)
}

/// Inside a tmux pane: `TMUX` set and a `screen`/`tmux` TERM (a terminal started from a pane
/// inherits `TMUX` but restores its own TERM). `env` looks a variable up (empty counts as unset).
pub fn in_tmux(env: &dyn Fn(&str) -> Option<String>) -> bool {
    env("TMUX").is_some() && env("TERM").is_some_and(|t| t.starts_with("screen") || t.starts_with("tmux"))
}

/// Terminal size: character cells and pixels (pixels are 0 when the terminal does not report them).
#[derive(Debug, Clone, Copy)]
pub struct TermSize {
    /// Width in character cells.
    pub cols: u16,
    /// Height in character cells.
    pub rows: u16,
    /// Width in pixels (0 when unreported).
    pub px_width: u32,
    /// Height in pixels (0 when unreported).
    pub px_height: u32,
}

/// The terminal size, or `None` when no standard stream is a terminal.
pub fn size() -> Option<TermSize> {
    let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
    for fd in [1, 0, 2] {
        if unsafe { libc::ioctl(fd, libc::TIOCGWINSZ, &mut ws) } == 0 && ws.ws_col > 0 {
            return Some(TermSize { cols: ws.ws_col, rows: ws.ws_row, px_width: ws.ws_xpixel as u32, px_height: ws.ws_ypixel as u32 });
        }
    }
    None
}

/// Which mouse reporting to ask the terminal for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseMode {
    /// No mouse reporting.
    Off,
    /// SGR cell coordinates (1006) with any-motion tracking (1003).
    Cells,
    /// SGR-Pixel coordinates (1016) with any-motion tracking, like the TypeScript engine.
    Pixels,
}

/// What to enable on the terminal while the app runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TermOptions {
    /// Mouse reporting mode.
    pub mouse: MouseMode,
    /// Focus in/out reports (1004).
    pub focus: bool,
    /// Bracketed paste (2004).
    pub paste: bool,
    /// Kitty keyboard protocol, flag 1 ("disambiguate"); tmux gets its own extended-keys mode.
    pub kitty_keys: bool,
    /// Running under tmux (wraps escape sequences and uses its extended-keys mode).
    pub tmux: bool,
}

impl TermOptions {
    /// Alternate screen, hidden cursor and raw input only (what the benchmark example uses).
    pub const MINIMAL: TermOptions = TermOptions { mouse: MouseMode::Off, focus: false, paste: false, kitty_keys: false, tmux: false };

    /// Everything an interactive app wants; `tmux` is read from the environment.
    pub fn interactive() -> TermOptions {
        TermOptions {
            mouse: MouseMode::Pixels,
            focus: true,
            paste: true,
            kitty_keys: true,
            tmux: std::env::var_os("TMUX").is_some(),
        }
    }

    /// The bytes written on entry.
    pub fn enter_sequence(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"\x1b[?1049h\x1b[?25l\x1b[2J\x1b[H");
        match self.mouse {
            MouseMode::Off => {}
            MouseMode::Cells => out.extend_from_slice(b"\x1b[?1003h\x1b[?1006h"),
            MouseMode::Pixels => out.extend_from_slice(b"\x1b[?1003h\x1b[?1016h"),
        }
        if self.focus {
            out.extend_from_slice(b"\x1b[?1004h");
        }
        if self.paste {
            out.extend_from_slice(b"\x1b[?2004h");
        }
        if self.tmux {
            out.extend_from_slice(b"\x1b[>4;1m");
        } else if self.kitty_keys {
            out.extend_from_slice(b"\x1b[>1u");
        }
        out
    }

    /// The bytes written on exit, undoing `enter_sequence` in reverse.
    pub fn leave_sequence(&self) -> Vec<u8> {
        let mut out = Vec::new();
        if self.tmux {
            out.extend_from_slice(b"\x1b[>4;0m");
        } else if self.kitty_keys {
            out.extend_from_slice(b"\x1b[<u");
        }
        if self.paste {
            out.extend_from_slice(b"\x1b[?2004l");
        }
        if self.focus {
            out.extend_from_slice(b"\x1b[?1004l");
        }
        match self.mouse {
            MouseMode::Off => {}
            MouseMode::Cells => out.extend_from_slice(b"\x1b[?1006l\x1b[?1003l"),
            MouseMode::Pixels => out.extend_from_slice(b"\x1b[?1016l\x1b[?1003l"),
        }
        out.extend_from_slice(b"\x1b_Ga=d,d=A,q=2\x1b\\\x1b[?25h\x1b[?1049l");
        out
    }
}

const LEAVE_CAP: usize = 256;
static mut LEAVE_BUF: [u8; LEAVE_CAP] = [0; LEAVE_CAP];
static LEAVE_LEN: AtomicUsize = AtomicUsize::new(0);
static OUT_FD: AtomicI32 = AtomicI32::new(1);
static IN_FD: AtomicI32 = AtomicI32::new(0);

/// Undo the terminal setup. Only async-signal-safe calls (`write`, `tcsetattr`), so it can run
/// from a signal handler and from the panic hook.
fn restore() {
    if !ACTIVE.swap(false, Ordering::SeqCst) {
        return;
    }
    let out = OUT_FD.load(Ordering::SeqCst);
    let len = LEAVE_LEN.load(Ordering::SeqCst).min(LEAVE_CAP);
    // SAFETY: LEAVE_BUF and SAVED are written once in `enter_on` before ACTIVE is set.
    unsafe {
        let buf = std::ptr::addr_of!(LEAVE_BUF) as *const u8;
        libc::write(out, buf as *const libc::c_void, len);
        if let Some(saved) = (*std::ptr::addr_of!(SAVED)).as_ref() {
            libc::tcsetattr(IN_FD.load(Ordering::SeqCst), libc::TCSANOW, saved);
        }
    }
}

extern "C" fn on_signal(sig: libc::c_int) {
    restore();
    unsafe { libc::_exit(128 + sig) };
}

/// Restores the terminal when dropped. Also installed as a panic hook and signal handler.
pub struct TermGuard(());

impl TermGuard {
    /// Alternate screen, hidden cursor, raw stdin (when it is a tty).
    pub fn enter() -> TermGuard {
        Self::enter_with(TermOptions::MINIMAL)
    }

    /// Set the terminal up on stdin/stdout as `opts` says, and install restore hooks.
    pub fn enter_with(opts: TermOptions) -> TermGuard {
        Self::enter_on(0, 1, opts, true)
    }

    /// `enter_with` on explicit descriptors (a pty in tests). `hooks` installs the panic hook
    /// and the SIGINT/SIGTERM/SIGHUP handlers.
    pub fn enter_on(in_fd: i32, out_fd: i32, opts: TermOptions, hooks: bool) -> TermGuard {
        IN_FD.store(in_fd, Ordering::SeqCst);
        OUT_FD.store(out_fd, Ordering::SeqCst);
        if unsafe { libc::isatty(in_fd) } == 1 {
            let mut t: libc::termios = unsafe { std::mem::zeroed() };
            if unsafe { libc::tcgetattr(in_fd, &mut t) } == 0 {
                unsafe { *std::ptr::addr_of_mut!(SAVED) = Some(t) };
                unsafe { libc::cfmakeraw(&mut t) };
                unsafe { libc::tcsetattr(in_fd, libc::TCSANOW, &t) };
            }
        }
        let leave = opts.leave_sequence();
        let n = leave.len().min(LEAVE_CAP);
        // SAFETY: nothing reads LEAVE_BUF until ACTIVE is true, set just below.
        unsafe { std::ptr::copy_nonoverlapping(leave.as_ptr(), std::ptr::addr_of_mut!(LEAVE_BUF) as *mut u8, n) };
        LEAVE_LEN.store(n, Ordering::SeqCst);
        ACTIVE.store(true, Ordering::SeqCst);
        if hooks {
            let previous = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |info| {
                if contained() {
                    return;
                }
                restore();
                previous(info);
            }));
            for sig in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
                unsafe { libc::signal(sig, on_signal as *const () as libc::sighandler_t) };
            }
        }
        let seq = opts.enter_sequence();
        unsafe { libc::write(out_fd, seq.as_ptr() as *const libc::c_void, seq.len()) };
        TermGuard(())
    }
}

impl Drop for TermGuard {
    fn drop(&mut self) {
        restore();
    }
}

static WINCH_FD: AtomicI32 = AtomicI32::new(-1);

extern "C" fn on_winch(_: libc::c_int) {
    let fd = WINCH_FD.load(Ordering::Relaxed);
    if fd >= 0 {
        let b = 1u8;
        unsafe { libc::write(fd, &b as *const u8 as *const libc::c_void, 1) };
    }
}

/// Start reporting terminal resizes: returns the read end of a non-blocking pipe that
/// receives one byte per SIGWINCH (poll it together with stdin).
pub fn watch_resize() -> i32 {
    let mut fds = [0i32; 2];
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return -1;
    }
    for fd in fds {
        unsafe {
            let fl = libc::fcntl(fd, libc::F_GETFL);
            libc::fcntl(fd, libc::F_SETFL, fl | libc::O_NONBLOCK);
            libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
        }
    }
    WINCH_FD.store(fds[1], Ordering::Relaxed);
    unsafe { libc::signal(libc::SIGWINCH, on_winch as *const () as libc::sighandler_t) };
    fds[0]
}

/// Send the DSR status query (`ESC [ 5 n`) and block until the terminal answers `ESC [ 0 n`.
/// A terminal replies only after parsing everything sent before, so the elapsed time is the
/// time until the consumer finished the frame. Returns false on EOF or timeout. Whatever else
/// the terminal sent in the meantime is dropped; see [`dsr_roundtrip_observing`].
pub fn dsr_roundtrip(timeout_ms: i32) -> bool {
    dsr_roundtrip_observing(timeout_ms, &mut Vec::new())
}

/// [`dsr_roundtrip`], keeping every byte it read in `input` (the status reply included), so
/// that a caller driving frames without the run loop can still hand the terminal's other
/// answers (the partial-emission probe reply, say) to
/// [`Context::observe_terminal_input`](vexart_core::Context::observe_terminal_input).
pub fn dsr_roundtrip_observing(timeout_ms: i32, input: &mut Vec<u8>) -> bool {
    let mut out = std::io::stdout();
    if out.write_all(b"\x1b[5n").and_then(|_| out.flush()).is_err() {
        return false;
    }
    let mut seen = [0u8; 4];
    let mut have = 0usize;
    loop {
        let mut pfd = libc::pollfd { fd: 0, events: libc::POLLIN, revents: 0 };
        if unsafe { libc::poll(&mut pfd, 1, timeout_ms) } <= 0 {
            return false;
        }
        let mut byte = 0u8;
        if unsafe { libc::read(0, &mut byte as *mut u8 as *mut _, 1) } != 1 {
            return false;
        }
        input.push(byte);
        if have == 4 {
            seen.copy_within(1.., 0);
            have = 3;
        }
        seen[have] = byte;
        have += 1;
        if have == 4 && seen == *b"\x1b[0n" || (have >= 4 && seen[..4] == *b"\x1b[0n") {
            return true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pending(fd: i32) -> usize {
        let mut n = 0i32;
        unsafe { libc::ioctl(fd, libc::FIONREAD, &mut n) };
        n as usize
    }

    #[test]
    fn test_a_contained_panic_leaves_the_terminal_alone_and_an_uncontained_one_restores_it() {
        let mut fds = [0i32; 2];
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        let guard = TermGuard::enter_on(-1, fds[1], TermOptions::MINIMAL, true);
        let entered = pending(fds[0]);
        assert!(entered > 0, "the enter sequence was written");

        let err = std::thread::spawn(|| contain(|| -> u32 { panic!("worker failed") })).join().expect("contained").expect_err("reported");
        assert!(err.contains("worker failed"), "{err}");
        assert_eq!(pending(fds[0]), entered, "the terminal was not restored by a contained panic");
        assert!(ACTIVE.load(Ordering::SeqCst), "still active");

        // Outside `contain`, the hook restores the terminal.
        let _ = std::thread::spawn(|| panic!("main loop failed")).join();
        assert!(pending(fds[0]) > entered, "the leave sequence was written");
        assert!(!ACTIVE.load(Ordering::SeqCst));
        drop(guard);
        unsafe {
            libc::close(fds[0]);
            libc::close(fds[1]);
        }
    }
}
