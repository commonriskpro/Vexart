//! Terminal setup and restore through a pty: what is written on entry and exit, and that the
//! line discipline goes raw and comes back. (Real emulators are not available here: the
//! sequences are checked byte for byte, not interpreted.)

use vexart_rs::term::{MouseMode, TermGuard, TermOptions};

fn open_pty() -> (i32, i32) {
    let (mut master, mut slave) = (0, 0);
    let rc = unsafe { libc::openpty(&mut master, &mut slave, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) };
    assert_eq!(rc, 0, "openpty");
    // Reads on the master must not block when empty.
    unsafe {
        let fl = libc::fcntl(master, libc::F_GETFL);
        libc::fcntl(master, libc::F_SETFL, fl | libc::O_NONBLOCK);
    }
    (master, slave)
}

fn drain(master: i32) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buf = [0u8; 1024];
    loop {
        let n = unsafe { libc::read(master, buf.as_mut_ptr() as *mut _, buf.len()) };
        if n <= 0 {
            return out;
        }
        out.extend_from_slice(&buf[..n as usize]);
    }
}

fn lflag(fd: i32) -> libc::tcflag_t {
    let mut t: libc::termios = unsafe { std::mem::zeroed() };
    assert_eq!(unsafe { libc::tcgetattr(fd, &mut t) }, 0);
    // PENDIN is a transient kernel flag set by any mode change.
    t.c_lflag & !libc::PENDIN
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

#[test]
fn test_enter_and_restore_sequences_and_line_discipline() {
    let (master, slave) = open_pty();
    let cooked = lflag(slave);
    assert!(cooked & libc::ICANON != 0 && cooked & libc::ECHO != 0);

    let opts = TermOptions { tmux: false, ..TermOptions::interactive() };
    assert_eq!(opts.mouse, MouseMode::Pixels);
    let guard = TermGuard::enter_on(slave, slave, opts, false);
    let entered = drain(master);
    for seq in [&b"\x1b[?1049h"[..], b"\x1b[?25l", b"\x1b[?1003h\x1b[?1016h", b"\x1b[?1004h", b"\x1b[?2004h", b"\x1b[>1u"] {
        assert!(contains(&entered, seq), "missing {:?} in {:?}", String::from_utf8_lossy(seq), String::from_utf8_lossy(&entered));
    }
    let raw = lflag(slave);
    assert_eq!(raw & (libc::ICANON | libc::ECHO | libc::ISIG), 0, "raw mode: no line editing, echo or signal keys");

    drop(guard);
    let left = drain(master);
    // Undone in reverse order: keyboard, paste, focus, mouse, then images, cursor, screen.
    let order: Vec<usize> = [&b"\x1b[<u"[..], b"\x1b[?2004l", b"\x1b[?1004l", b"\x1b[?1016l\x1b[?1003l", b"\x1b_Ga=d,d=A,q=2", b"\x1b[?25h", b"\x1b[?1049l"]
        .iter()
        .map(|s| left.windows(s.len()).position(|w| w == *s).unwrap_or_else(|| panic!("missing {:?} in {:?}", String::from_utf8_lossy(s), String::from_utf8_lossy(&left))))
        .collect();
    assert!(order.windows(2).all(|p| p[0] < p[1]), "reverse order: {order:?}");
    assert_eq!(lflag(slave), cooked, "line discipline restored");
    // Restoring twice is harmless (the panic hook and the guard can both run).
    drop(TermGuard::enter_on(slave, slave, TermOptions::MINIMAL, false));
    let again = drain(master);
    assert!(contains(&again, b"\x1b[?1049h") && contains(&again, b"\x1b[?1049l"));
    assert_eq!(lflag(slave), cooked);
    unsafe {
        libc::close(master);
        libc::close(slave);
    }
}

#[test]
fn test_option_sets_are_symmetric() {
    for opts in [
        TermOptions::MINIMAL,
        TermOptions::interactive(),
        TermOptions { mouse: MouseMode::Cells, tmux: true, ..TermOptions::interactive() },
    ] {
        let (enter, leave) = (opts.enter_sequence(), opts.leave_sequence());
        let count = |seq: &[u8], pat: &[u8]| seq.windows(pat.len()).filter(|w| *w == pat).count();
        // Every mode switched on is switched off.
        for (on, off) in [(&b"?1003h"[..], &b"?1003l"[..]), (b"?1004h", b"?1004l"), (b"?2004h", b"?2004l"), (b"?1049h", b"?1049l")] {
            assert_eq!(count(&enter, on), count(&leave, off), "{opts:?}: {on:?}");
        }
        assert_eq!(count(&enter, b">1u"), count(&leave, b"<u"));
        assert_eq!(count(&enter, b">4;1m"), count(&leave, b">4;0m"));
    }
}
