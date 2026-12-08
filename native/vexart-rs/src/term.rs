//! Terminal lifecycle: raw stdin, hidden cursor, pixel size from ioctl, clean restore on
//! drop, on signals and on panic. Only used with `Presentation::Stdout`.

use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};

static ACTIVE: AtomicBool = AtomicBool::new(false);
static mut SAVED: Option<libc::termios> = None;

/// Terminal size: character cells and pixels (pixels are 0 when the terminal does not report them).
#[derive(Debug, Clone, Copy)]
pub struct TermSize {
    pub cols: u16,
    pub rows: u16,
    pub px_width: u32,
    pub px_height: u32,
}

pub fn size() -> Option<TermSize> {
    let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
    for fd in [1, 0, 2] {
        if unsafe { libc::ioctl(fd, libc::TIOCGWINSZ, &mut ws) } == 0 && ws.ws_col > 0 {
            return Some(TermSize { cols: ws.ws_col, rows: ws.ws_row, px_width: ws.ws_xpixel as u32, px_height: ws.ws_ypixel as u32 });
        }
    }
    None
}

const RESTORE: &[u8] = b"\x1b_Ga=d,d=A,q=2\x1b\\\x1b[?25h\x1b[?1049l";

fn restore() {
    if !ACTIVE.swap(false, Ordering::SeqCst) {
        return;
    }
    let mut out = std::io::stdout();
    let _ = out.write_all(RESTORE);
    let _ = out.flush();
    // SAFETY: SAVED is written once in `enter` before ACTIVE is set.
    unsafe {
        if let Some(saved) = (*std::ptr::addr_of!(SAVED)).as_ref() {
            libc::tcsetattr(0, libc::TCSANOW, saved);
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
        if unsafe { libc::isatty(0) } == 1 {
            let mut t: libc::termios = unsafe { std::mem::zeroed() };
            if unsafe { libc::tcgetattr(0, &mut t) } == 0 {
                unsafe { *std::ptr::addr_of_mut!(SAVED) = Some(t) };
                unsafe { libc::cfmakeraw(&mut t) };
                unsafe { libc::tcsetattr(0, libc::TCSANOW, &t) };
            }
        }
        ACTIVE.store(true, Ordering::SeqCst);
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore();
            previous(info);
        }));
        for sig in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
            unsafe { libc::signal(sig, on_signal as *const () as libc::sighandler_t) };
        }
        let mut out = std::io::stdout();
        let _ = out.write_all(b"\x1b[?1049h\x1b[?25l\x1b[2J\x1b[H");
        let _ = out.flush();
        TermGuard(())
    }
}

impl Drop for TermGuard {
    fn drop(&mut self) {
        restore();
    }
}

/// Send the DSR status query (`ESC [ 5 n`) and block until the terminal answers `ESC [ 0 n`.
/// A terminal replies only after parsing everything sent before, so the elapsed time is the
/// time until the consumer finished the frame. Returns false on EOF or timeout.
pub fn dsr_roundtrip(timeout_ms: i32) -> bool {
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
