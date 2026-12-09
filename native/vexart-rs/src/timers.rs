//! One-shot and repeating timers for the run loop. Timers have no thread of their own: the
//! loop sleeps in `poll(2)` until the earliest deadline, so an app with no timers and no input
//! sleeps forever (zero CPU).

use std::cell::RefCell;
use std::time::{Duration, Instant};

/// Handle of a timer, for `clear_timer`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimerId(u64);

struct Timer {
    id: u64,
    due: Instant,
    every: Option<Duration>,
    callback: Box<dyn FnMut()>,
}

#[derive(Default)]
pub(crate) struct Timers {
    list: Vec<Timer>,
    next: u64,
    /// Timers whose callback is running right now (they are out of `list` meanwhile) and the
    /// ones among them cleared by their own callback or by another timer.
    running: Vec<u64>,
    cleared: Vec<u64>,
}

static TIMERS: crate::ctx::Field<RefCell<Timers>> = crate::ctx::Field(|c| &c.timers);

fn add(after: Duration, every: Option<Duration>, mut callback: Box<dyn FnMut()>) -> TimerId {
    // A timer made inside an error boundary reports its panics there (see `error`).
    if let Some(b) = crate::error::guard_for_new_closure() {
        let mut inner = callback;
        callback = Box::new(move || {
            crate::error::guarded(&b, crate::error::Source::Update, &mut inner);
        });
    }
    TIMERS.with(|t| {
        let mut t = t.borrow_mut();
        t.next += 1;
        let id = t.next;
        t.list.push(Timer { id, due: Instant::now() + after, every, callback });
        TimerId(id)
    })
}

/// Run `f` once, `after` from now, on the app's thread (inside its reactive root).
pub fn set_timeout(after: Duration, f: impl FnOnce() + 'static) -> TimerId {
    let mut f = Some(f);
    add(after, None, Box::new(move || {
        if let Some(f) = f.take() {
            f()
        }
    }))
}

/// Run `f` every `period` (the first run is one period from now).
pub fn set_interval(period: Duration, f: impl FnMut() + 'static) -> TimerId {
    add(period, Some(period), Box::new(f))
}

/// Cancel a timer (a no-op if it already fired or was cleared).
pub fn clear_timer(id: TimerId) {
    TIMERS.with(|t| {
        let mut t = t.borrow_mut();
        t.list.retain(|x| x.id != id.0);
        if t.running.contains(&id.0) {
            t.cleared.push(id.0);
        }
    });
}

/// Number of live timers.
pub fn timer_count() -> usize {
    TIMERS.with(|t| t.borrow().list.len())
}

/// Time until the earliest timer is due (`None` when there is no timer).
pub fn next_deadline(now: Instant) -> Option<Duration> {
    TIMERS.with(|t| t.borrow().list.iter().map(|x| x.due.saturating_duration_since(now)).min())
}

/// Run every timer that is due at `now`. Callbacks may add or clear timers. Returns how many ran.
pub fn run_due(now: Instant) -> usize {
    let mut ran = 0;
    loop {
        let due = TIMERS.with(|t| {
            let mut t = t.borrow_mut();
            let at = t.list.iter().position(|x| x.due <= now)?;
            let timer = t.list.remove(at);
            t.running.push(timer.id);
            Some(timer)
        });
        let Some(mut timer) = due else { return ran };
        ran += 1;
        (timer.callback)();
        let cleared = TIMERS.with(|t| {
            let mut t = t.borrow_mut();
            t.running.retain(|&r| r != timer.id);
            let was = t.cleared.contains(&timer.id);
            t.cleared.retain(|&c| c != timer.id);
            was
        });
        if let (Some(period), false) = (timer.every, cleared) {
            // Next run after this one finished; skip missed periods instead of bursting.
            let next = timer.due + period;
            timer.due = if next > now { next } else { now + period };
            TIMERS.with(|t| t.borrow_mut().list.push(timer));
        }
    }
}
