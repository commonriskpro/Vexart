//! Frame requests: run a callback at the start of the next frame, like `requestAnimationFrame`.
//!
//! Anything that changes over time and wants to be sampled once per frame (a transition, a
//! spring, a scripted animation) asks for a frame, and asks again from its callback for as long
//! as it is not done. The app has no clock of its own for this: [`runtime::run`](crate::runtime::run)
//! sees that a frame is requested, starts it on the pacing grid (see [`FramePacing`](crate::FramePacing)),
//! runs the callbacks with the frame's start instant, and paints what they changed. With nothing
//! requested nothing is scheduled and the loop sleeps in `poll(2)`.
//!
//! Callbacks receive the frame's instant and should derive their state from it (elapsed time, not
//! a count of ticks), so a late or skipped frame shows the right value instead of a slow one.
//!
//! Requests made while the callbacks of a frame run belong to the next frame, never to the one in
//! progress, so a callback that always asks again cannot hold a frame open.
//!
//! Code that drives [`App::frame`](crate::App::frame) itself gets the same behaviour: that call
//! runs the pending callbacks first. A test can run them explicitly with
//! [`App::run_frame_callbacks`](crate::App::run_frame_callbacks).

use std::cell::RefCell;
use std::collections::VecDeque;
use std::time::Instant;

/// Handle of a frame request, for [`cancel_frame`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameId(u64);

struct Request {
    id: u64,
    callback: Box<dyn FnOnce(Instant)>,
}

#[derive(Default)]
pub(crate) struct Frames {
    /// Asked for since the last frame started: the next frame runs them.
    pending: Vec<Request>,
    /// The batch the running frame has not called yet (a cancel removes from here too).
    running: VecDeque<Request>,
    next: u64,
}

static FRAMES: crate::ctx::Field<RefCell<Frames>> = crate::ctx::Field(|c| &c.frames);

/// Run `f` at the start of the next frame, with that frame's instant (on the app's thread, inside
/// its reactive root). It runs once; ask again from inside it to keep going.
pub fn request_frame(f: impl FnOnce(Instant) + 'static) -> FrameId {
    let mut callback: Box<dyn FnOnce(Instant)> = Box::new(f);
    // A callback made inside an error boundary reports its panics there (see `error`).
    if let Some(b) = crate::error::guard_for_new_closure() {
        let inner = callback;
        callback = Box::new(move |now| {
            crate::error::guarded(&b, crate::error::Source::Update, move || inner(now));
        });
    }
    FRAMES.with(|f| {
        let mut f = f.borrow_mut();
        f.next += 1;
        let id = f.next;
        f.pending.push(Request { id, callback });
        FrameId(id)
    })
}

/// Withdraw a frame request (a no-op if it already ran or was cancelled).
pub fn cancel_frame(id: FrameId) {
    FRAMES.with(|f| {
        let mut f = f.borrow_mut();
        f.pending.retain(|r| r.id != id.0);
        f.running.retain(|r| r.id != id.0);
    });
}

/// Number of frame requests waiting for the next frame.
pub fn pending_count() -> usize {
    FRAMES.with(|f| f.borrow().pending.len())
}

/// Call every request made so far, with `now`; requests they make wait for the next frame. Returns
/// how many ran. The run loop and [`App::frame`](crate::App::frame) do this at the start of a
/// frame; call it yourself only to step an app by hand.
pub fn run_pending(now: Instant) -> usize {
    FRAMES.with(|f| {
        let mut f = f.borrow_mut();
        let batch = std::mem::take(&mut f.pending);
        f.running.extend(batch);
    });
    let mut ran = 0;
    loop {
        let Some(request) = FRAMES.with(|f| f.borrow_mut().running.pop_front()) else { return ran };
        ran += 1;
        (request.callback)(now);
    }
}
