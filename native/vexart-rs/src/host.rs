//! Requests from application code to the terminal that are not pixels: the clipboard (OSC 52,
//! like the TypeScript engine's `writeClipboard`, wrapped for tmux passthrough) and the window
//! title. They are queued per app (single-threaded, like the reactive runtime; see `ctx` (the per-app context)) and
//! written by the run loop after the frame, or read by tests through `take` inside `App::in_root`.

use std::cell::RefCell;

/// The host requests of one app.
#[derive(Default)]
pub(crate) struct State {
    out: RefCell<Vec<u8>>,
    quit: std::cell::Cell<bool>,
}

static OUT: crate::ctx::Field<RefCell<Vec<u8>>> = crate::ctx::Field(|c| &c.host.out);
static QUIT: crate::ctx::Field<std::cell::Cell<bool>> = crate::ctx::Field(|c| &c.host.quit);

/// Ask the run loop to stop after the current frame (from any handler or timer).
pub fn request_quit() {
    QUIT.with(|q| q.set(true));
}

/// Whether `request_quit` was called.
pub fn quit_requested() -> bool {
    QUIT.with(|q| q.get())
}

fn base64(data: &[u8], out: &mut Vec<u8>) {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    for c in data.chunks(3) {
        let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        out.push(T[(n >> 18) as usize & 63]);
        out.push(T[(n >> 12) as usize & 63]);
        out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] } else { b'=' });
        out.push(if c.len() > 2 { T[n as usize & 63] } else { b'=' });
    }
}

fn push_sequence(seq: &[u8]) {
    OUT.with_borrow_mut(|out| {
        if std::env::var_os("TMUX").is_some() {
            // tmux ignores OSC 52 from applications; passthrough hands it to the outer terminal.
            out.extend_from_slice(b"\x1bPtmux;");
            for &b in seq {
                if b == 0x1b {
                    out.push(0x1b);
                }
                out.push(b);
            }
            out.extend_from_slice(b"\x1b\\");
        } else {
            out.extend_from_slice(seq);
        }
    });
}

/// Put `text` on the system clipboard (OSC 52).
pub fn copy_to_clipboard(text: &str) {
    let mut seq = b"\x1b]52;c;".to_vec();
    base64(text.as_bytes(), &mut seq);
    seq.push(7);
    push_sequence(&seq);
}

/// Set the terminal window title.
pub fn set_title(title: &str) {
    let mut seq = b"\x1b]2;".to_vec();
    seq.extend(title.bytes().filter(|b| *b >= 0x20));
    seq.push(7);
    push_sequence(&seq);
}

/// The queued bytes, leaving the queue empty.
pub fn take() -> Vec<u8> {
    OUT.with_borrow_mut(std::mem::take)
}

/// Whether anything is queued.
pub fn pending() -> bool {
    OUT.with_borrow(|o| !o.is_empty())
}

/// Write the queue to the terminal (stdout) if there is anything in it.
pub fn flush() {
    if !pending() {
        return;
    }
    let bytes = take();
    let mut done = 0;
    while done < bytes.len() {
        let n = unsafe { libc::write(1, bytes[done..].as_ptr().cast(), bytes.len() - done) };
        if n <= 0 {
            break;
        }
        done += n as usize;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_clipboard_sequence_is_osc52_base64() {
        let scope = crate::reactive::Scope::new(|| {});
        let _scope = scope.enter();
        take();
        copy_to_clipboard("hello");
        assert_eq!(take(), b"\x1b]52;c;aGVsbG8=\x07".to_vec());
        copy_to_clipboard("a");
        assert_eq!(take(), b"\x1b]52;c;YQ==\x07".to_vec());
    }
}
