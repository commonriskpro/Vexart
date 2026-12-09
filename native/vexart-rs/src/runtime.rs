//! The interactive run loop: no async runtime, no polling interval.
//!
//! One thread blocks in `poll(2)` on stdin and a resize pipe, with the earliest timer deadline
//! as the timeout (infinite when there are no timers). A wake-up reads whatever is available
//! (coalescing bursts such as mouse motion into one frame), dispatches it, runs due timers,
//! and runs a frame only if something became dirty. With no input and no timers the process
//! sleeps in the kernel and uses no CPU.

use crate::app::App;
use crate::input::MouseCoords;
use crate::term::{self, MouseMode, TermGuard, TermOptions};
use crate::timers;
use std::time::Instant;
use vexart_core::Result;

/// Terminal size in pixels, falling back to a nominal cell size when the terminal reports none.
pub fn term_pixels() -> Option<(u32, u32, f32, f32)> {
    let s = term::size()?;
    let (w, h) = if s.px_width > 0 && s.px_height > 0 { (s.px_width, s.px_height) } else { (s.cols as u32 * 9, s.rows as u32 * 18) };
    Some((w, h, w as f32 / s.cols as f32, h as f32 / s.rows as f32))
}

/// Run `app` on the terminal until quit (Ctrl+C when unhandled, `App::request_quit`, or EOF on
/// stdin). Sets the terminal up as `opts` says and restores it on return, panic and signals.
pub fn run(app: &mut App, opts: TermOptions) -> Result<()> {
    let _guard = TermGuard::enter_with(opts);
    let winch = term::watch_resize();
    if let Some((w, h, cw, ch)) = term_pixels() {
        app.resize(w, h)?;
        app.set_cell_size(cw, ch);
        if opts.mouse == MouseMode::Cells {
            app.parser.coords = MouseCoords::Cells { cell_w: cw, cell_h: ch };
        }
    }
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        app.frame()?;
        crate::host::flush();
        if app.quit_requested() || crate::host::quit_requested() {
            return Ok(());
        }
        let now = Instant::now();
        // The nearer of the next timer and the next animation frame.
        let due = [timers::next_deadline(now), app.next_animation_in(now)].into_iter().flatten().min();
        let timeout = match due {
            // Round up so a timer is never early.
            Some(d) => (d.as_micros().div_ceil(1000)).min(i32::MAX as u128) as i32,
            None => -1,
        };
        let mut fds = [
            libc::pollfd { fd: 0, events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: winch, events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: app.media_fd(), events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: crate::tasks::wake_fd(), events: libc::POLLIN, revents: 0 },
        ];
        // A negative fd is ignored by poll(2), so unused slots cost nothing.
        let n = unsafe { libc::poll(fds.as_mut_ptr(), 4, timeout) };
        if n < 0 {
            // EINTR (a signal): just loop.
            continue;
        }
        if fds[1].revents & libc::POLLIN != 0 {
            let mut sink = [0u8; 64];
            while unsafe { libc::read(winch, sink.as_mut_ptr() as *mut _, sink.len()) } > 0 {}
            if let Some((w, h, _, _)) = term_pixels() {
                app.resize(w, h)?;
            }
        }
        if fds[0].revents & (libc::POLLIN | libc::POLLHUP) != 0 {
            // Drain what is readable now: a burst becomes one frame.
            for _ in 0..16 {
                let got = unsafe { libc::read(0, buf.as_mut_ptr() as *mut _, buf.len()) };
                if got == 0 {
                    return Ok(());
                }
                if got < 0 {
                    break;
                }
                app.feed(&buf[..got as usize]);
                let mut more = libc::pollfd { fd: 0, events: libc::POLLIN, revents: 0 };
                if unsafe { libc::poll(&mut more, 1, 0) } <= 0 || more.revents & libc::POLLIN == 0 {
                    break;
                }
            }
        }
        if fds[3].revents & libc::POLLIN != 0 {
            // Finished background tasks deliver their results inside the reactive root.
            app.in_root(crate::tasks::run_ready);
        }
        if timers::next_deadline(Instant::now()).is_some_and(|d| d.is_zero()) {
            app.in_root(|| timers::run_due(Instant::now()));
        }
        if app.take_resize_request() {
            if let Some((w, h, _, _)) = term_pixels() {
                app.resize(w, h)?;
            }
        }
    }
}
