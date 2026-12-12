//! The interactive run loop: no async runtime, no polling interval.
//!
//! One thread blocks in `poll(2)` on stdin and a resize pipe, with the earliest timer deadline
//! as the timeout (infinite when there are no timers). A wake-up reads whatever is available
//! (coalescing bursts such as mouse motion into one frame), dispatches it, runs due timers,
//! and runs a frame only if something became dirty or a frame was requested (animations, see
//! [`frames`](crate::frames)). With no input, no timers and no animation the process sleeps in the
//! kernel and uses no CPU.
//!
//! Frames are paced (see [`FramePacing`](crate::FramePacing)): the loop settles the app on every wake, so it knows
//! exactly when a frame is wanted, and paints only when the previous frame's start plus one
//! interval has passed. A dirty app that is too early does not sleep blindly: the remaining wait
//! joins the `poll(2)` timeout, so input, resizes and task results keep being drained (and
//! coalesced into the frame) while it waits, and nothing spins.

use crate::app::App;
use crate::input::MouseCoords;
use crate::pacing::Pacer;
use crate::term::{self, MouseMode, TermGuard, TermOptions};
use crate::timers;
use std::time::{Duration, Instant};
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
    drive(app, Some(winch))
}

/// Run `app` with no terminal until it quits: no input is read, nothing is written to stdout, the
/// frame size is the app's own. Timers, background tasks and image decodes are serviced like in
/// [`run`], and with the `devtools` feature the devtools socket is too (`VEXART_DEVTOOLS`), which is
/// how a scripted client drives an app that has no terminal.
pub fn run_headless(app: &mut App) -> Result<()> {
    drive(app, None)
}

/// The loop behind [`run`] and [`run_headless`]. `terminal` is the resize pipe when stdin is a terminal.
fn drive(app: &mut App, terminal: Option<i32>) -> Result<()> {
    let winch = terminal.unwrap_or(-1);
    let stdin = if terminal.is_some() { 0 } else { -1 };
    #[cfg(feature = "devtools")]
    let mut dev = crate::devtools::Devtools::from_env();
    #[cfg(feature = "hot-restart")]
    let state_fd = crate::persist::activate();
    let mut buf = vec![0u8; 64 * 1024];
    let mut fds: Vec<libc::pollfd> = Vec::with_capacity(8);
    let mut pacer = Pacer::new(app.frame_pacing());
    // A frame is wanted and pacing holds it back until this instant.
    let mut held_until: Option<Instant> = None;
    loop {
        let now = Instant::now();
        // While a frame is held there is nothing to find out: the app is dirty and stays dirty
        // until it is painted, so settling (applying changes, running layout) on every wake of a
        // flood of timers or input would only repeat work the frame at the deadline does once.
        let holding = held_until.is_some_and(|t| now < t);
        let frame = if holding {
            None
        } else {
            held_until = None;
            // A requested frame (an animation is running) starts on the pacing grid, however
            // long ago the last frame was: until it may start, nothing else is worth settling.
            let requested = app.frame_requested();
            let wait = if requested { pacer.request_wait(now) } else { Duration::ZERO };
            if !wait.is_zero() {
                held_until = Some(now + wait);
                None
            } else {
                if requested {
                    pacer.callbacks_started(now);
                    app.run_frame_callbacks(now);
                }
                match app.settle() {
                    None => None,
                    Some(settled) => {
                        // A requested frame has started already; any other dirty frame asks the pacer.
                        let wait = if requested { Duration::ZERO } else { pacer.wait(now) };
                        if wait.is_zero() {
                            if !requested {
                                pacer.frame_started(now);
                            }
                            Some(app.paint_settled(settled)?)
                        } else {
                            held_until = Some(now + wait);
                            None
                        }
                    }
                }
            }
        };
        #[cfg(feature = "devtools")]
        if let Some(d) = dev.as_mut() {
            d.after_frame(app, frame, held_until.is_some());
        }
        #[cfg(not(feature = "devtools"))]
        let _ = frame;
        if terminal.is_some() {
            app.flush_host();
        } else {
            app.discard_host();
        }
        if app.quit_requested() {
            return Ok(());
        }
        let now = Instant::now();
        // The nearest of the next timer, the next animated-image frame, the moment pacing allows
        // the frame that is waiting, the frame an animation has requested (and the devtools
        // waits). With none of them the loop blocks until input.
        let requested = app.frame_requested().then(|| pacer.request_wait(now));
        let due = [app.next_timer_in(now), app.next_animation_in(now), held_until.map(|t| t.saturating_duration_since(now)), requested].into_iter().flatten().min();
        #[cfg(feature = "devtools")]
        let due = [due, dev.as_ref().and_then(|d| d.timeout_hint(now))].into_iter().flatten().min();
        let timeout = match due {
            // Round up so a timer is never early.
            Some(d) => (d.as_micros().div_ceil(1000)).min(i32::MAX as u128) as i32,
            None => -1,
        };
        // A negative fd is ignored by poll(2), so unused slots cost nothing. A finished image decode
        // is picked up by the next `settle`, which also drains its pipe: while a frame is held that
        // is not for a while, and a readable pipe nobody drains would make `poll` return at once.
        fds.clear();
        fds.extend([
            libc::pollfd { fd: stdin, events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: winch, events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: if held_until.is_some() { -1 } else { app.media_fd() }, events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: app.tasks_wake_fd(), events: libc::POLLIN, revents: 0 },
        ]);
        #[cfg(feature = "hot-restart")]
        fds.push(libc::pollfd { fd: state_fd, events: libc::POLLIN, revents: 0 });
        #[cfg(feature = "devtools")]
        if let Some(d) = dev.as_ref() {
            d.push_fds(&mut fds);
        }
        let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout) };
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
        #[cfg(feature = "hot-restart")]
        if fds[4].revents & libc::POLLIN != 0 {
            app.in_root(crate::persist::service);
        }
        if app.next_timer_in(Instant::now()).is_some_and(|d| d.is_zero()) {
            app.in_root(|| timers::run_due(Instant::now()));
        }
        #[cfg(feature = "devtools")]
        if let Some(d) = dev.as_mut() {
            d.service(app);
        }
        if terminal.is_some() && app.take_resize_request() {
            if let Some((w, h, _, _)) = term_pixels() {
                app.resize(w, h)?;
            }
        }
    }
}
