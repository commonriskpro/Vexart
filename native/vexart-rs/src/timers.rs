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
    /// The `run_due` pass that last ran this timer: a timer runs at most once per pass.
    pass: u64,
    callback: Box<dyn FnMut()>,
}

#[derive(Default)]
pub(crate) struct Timers {
    list: Vec<Timer>,
    next: u64,
    /// Counter of `run_due` passes.
    passes: u64,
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
        t.list.push(Timer { id, due: Instant::now() + after, every, pass: 0, callback });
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

/// Run `f` every `period` (the first run is one period from now). A zero period is due at every
/// pass of [`run_due`] (once per turn of the run loop, which then does not sleep).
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

/// Run every timer that is due at `now`, each at most once: a pass never runs a timer twice (an
/// interval whose period is zero, or shorter than the pass takes, is due again at once) nor one
/// that a callback created during it (a `set_timeout` of zero from a timer callback). Both wait for
/// the next pass, so no period can keep a pass from ending. Callbacks may add or clear timers.
/// Returns how many ran.
pub fn run_due(now: Instant) -> usize {
    let (pass, horizon) = TIMERS.with(|t| {
        let mut t = t.borrow_mut();
        t.passes += 1;
        (t.passes, t.next)
    });
    let mut ran = 0;
    loop {
        let due = TIMERS.with(|t| {
            let mut t = t.borrow_mut();
            let at = t.list.iter().position(|x| x.due <= now && x.pass != pass && x.id <= horizon)?;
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
            timer.pass = pass;
            TIMERS.with(|t| t.borrow_mut().list.push(timer));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;

    /// Timers live in the current app's context, so the tests run inside one.
    fn in_app(f: impl FnOnce()) {
        let config = crate::AppConfig {
            width: 10,
            height: 10,
            gpu: vexart_core::Gpu::Lazy,
            transport: vexart_core::TransportMode::Direct,
            presentation: crate::Presentation::Discard,
            ..crate::AppConfig::default()
        };
        let app = crate::App::new(config, crate::boxed).expect("a lazy app");
        app.in_root(f);
    }

    #[test]
    fn a_zero_period_interval_runs_once_per_pass() {
        in_app(|| {
            let runs = Rc::new(Cell::new(0));
            let r = runs.clone();
            set_interval(Duration::ZERO, move || r.set(r.get() + 1));
            let now = Instant::now() + Duration::from_millis(1);
            assert_eq!(run_due(now), 1);
            assert_eq!(runs.get(), 1);
            assert_eq!(run_due(now), 1, "due again at the next pass");
            assert_eq!(runs.get(), 2);
            assert_eq!(timer_count(), 1);
        });
    }

    #[test]
    fn a_timer_created_by_a_callback_waits_for_the_next_pass() {
        in_app(|| {
            let runs = Rc::new(Cell::new(0));
            let r = runs.clone();
            set_timeout(Duration::ZERO, move || {
                let r2 = r.clone();
                set_timeout(Duration::ZERO, move || r2.set(r2.get() + 1));
            });
            let now = Instant::now() + Duration::from_millis(1);
            assert_eq!(run_due(now), 1);
            assert_eq!(runs.get(), 0);
            assert_eq!(run_due(now), 1);
            assert_eq!(runs.get(), 1);
        });
    }

    #[test]
    fn a_zero_period_interval_can_clear_itself() {
        in_app(|| {
            let id = Rc::new(Cell::new(None));
            let id2 = id.clone();
            id.set(Some(set_interval(Duration::ZERO, move || clear_timer(id2.get().expect("set below")))));
            assert_eq!(run_due(Instant::now() + Duration::from_millis(1)), 1);
            assert_eq!(timer_count(), 0);
        });
    }
}
