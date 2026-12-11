//! Frame pacing for the run loop: how often [`runtime::run`](crate::runtime::run) may start a frame.
//!
//! An app that stays dirty (an animation, a timer that writes a signal on every tick, a flood of
//! input) would otherwise render back to back, far faster than any display refreshes. The
//! `Pacer` is the whole scheduling rule, kept apart from the loop so it is a pure function of
//! instants: given the current time it says how long a frame must still wait.
//!
//! The rule: a frame starts no earlier than the previous frame's start plus one interval. A frame
//! that becomes due after the app was idle for longer than an interval starts immediately, so
//! pacing adds no input latency to the first frame. A frame that overran its interval is followed
//! by one that starts immediately, never by a burst that tries to catch up.

use std::num::NonZeroU32;
use std::time::{Duration, Instant};

/// A frame rate in frames per second. Zero is unrepresentable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FrameRate(NonZeroU32);

impl FrameRate {
    /// 60 frames per second, the default cap.
    pub const HZ_60: FrameRate = FrameRate(NonZeroU32::new(60).unwrap());
    /// 120 frames per second.
    pub const HZ_120: FrameRate = FrameRate(NonZeroU32::new(120).unwrap());

    /// A rate of `fps` frames per second.
    pub const fn new(fps: NonZeroU32) -> FrameRate {
        FrameRate(fps)
    }

    /// The rate as frames per second.
    pub const fn fps(self) -> NonZeroU32 {
        self.0
    }

    /// Time between two frame starts at this rate.
    pub fn interval(self) -> Duration {
        Duration::from_secs(1) / self.0.get()
    }
}

/// How the run loop paces the frames of an app that stays dirty.
///
/// Pacing lives in [`runtime::run`](crate::runtime::run) and
/// [`runtime::run_headless`](crate::runtime::run_headless). [`App::frame`](crate::App::frame)
/// is not paced: whoever calls it directly decides when a frame runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FramePacing {
    /// Start at most this many frames per second. The default is [`FrameRate::HZ_60`].
    Capped(FrameRate),
    /// Render whenever something is dirty, as fast as the loop turns. For benchmarks: the only
    /// brake is the presentation backpressure (the SHM ring).
    Uncapped,
}

impl FramePacing {
    /// A cap of `fps` frames per second.
    pub const fn fps(fps: NonZeroU32) -> FramePacing {
        FramePacing::Capped(FrameRate::new(fps))
    }
}

impl Default for FramePacing {
    fn default() -> Self {
        FramePacing::Capped(FrameRate::HZ_60)
    }
}

/// Granularity of the loop's sleep. `poll(2)` takes whole milliseconds and the loop rounds a
/// deadline up, so a frame can start up to this much after the instant it was allowed to.
const SLEEP_GRANULARITY: Duration = Duration::from_millis(1);

/// The scheduling state of the run loop: when the next frame is allowed to start.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Pacer {
    /// `None` when uncapped.
    interval: Option<Duration>,
    /// Earliest start of the next frame; `None` before the first frame.
    allowed: Option<Instant>,
}

impl Pacer {
    pub(crate) fn new(pacing: FramePacing) -> Pacer {
        let interval = match pacing {
            FramePacing::Capped(rate) => Some(rate.interval()),
            FramePacing::Uncapped => None,
        };
        Pacer { interval, allowed: None }
    }

    /// How long a frame that wants to start at `now` must still wait (zero: start it).
    pub(crate) fn wait(&self, now: Instant) -> Duration {
        match self.allowed {
            Some(at) if self.interval.is_some() => at.saturating_duration_since(now),
            _ => Duration::ZERO,
        }
    }

    /// Record that a frame starts at `now`.
    ///
    /// The next start is one interval after the instant this one was allowed, not after the instant
    /// it began, as long as it began within [`SLEEP_GRANULARITY`] of that: the rounding of the
    /// sleep must not stretch every interval, or the loop would settle below its rate (16.7 ms
    /// slept as 17 ms is 58.8 fps; 8.3 ms slept as 9 ms is 111 fps instead of 120). A frame that
    /// began later than that (the app was idle, or the previous frame overran) restarts the
    /// schedule from `now`, so there is no burst to catch up.
    pub(crate) fn frame_started(&mut self, now: Instant) {
        let Some(interval) = self.interval else { return };
        self.allowed = Some(match self.allowed {
            Some(at) if now.saturating_duration_since(at) <= SLEEP_GRANULARITY => at + interval,
            _ => now + interval,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn pacer(fps: u32) -> Pacer {
        Pacer::new(FramePacing::fps(NonZeroU32::new(fps).expect("non-zero")))
    }

    #[test]
    fn interval_is_the_reciprocal_of_the_rate() {
        assert_eq!(FrameRate::HZ_60.interval(), Duration::from_secs(1) / 60);
        assert_eq!(FrameRate::HZ_120.interval(), Duration::from_secs(1) / 120);
        assert_eq!(FrameRate::new(NonZeroU32::MIN).interval(), Duration::from_secs(1));
    }

    #[test]
    fn default_is_60_fps() {
        assert_eq!(FramePacing::default(), FramePacing::Capped(FrameRate::HZ_60));
    }

    #[test]
    fn the_first_frame_starts_at_once() {
        let t0 = Instant::now();
        assert_eq!(pacer(60).wait(t0), Duration::ZERO);
    }

    #[test]
    fn a_dirty_frame_too_early_waits_for_the_remainder() {
        let t0 = Instant::now();
        let mut p = pacer(100);
        p.frame_started(t0);
        assert_eq!(p.wait(t0), ms(10));
        assert_eq!(p.wait(t0 + ms(4)), ms(6));
        assert_eq!(p.wait(t0 + ms(10)), Duration::ZERO);
        assert_eq!(p.wait(t0 + ms(25)), Duration::ZERO);
    }

    #[test]
    fn the_first_frame_after_idle_is_not_delayed_and_restarts_the_schedule() {
        let t0 = Instant::now();
        let mut p = pacer(100);
        p.frame_started(t0);
        // Idle for far longer than an interval.
        let later = t0 + ms(500);
        assert_eq!(p.wait(later), Duration::ZERO);
        p.frame_started(later);
        // The next frame is one interval after the one that just started, not after the old grid.
        assert_eq!(p.wait(later), ms(10));
        assert_eq!(p.wait(later + ms(3)), ms(7));
    }

    #[test]
    fn an_overrunning_frame_is_followed_by_one_immediately_and_then_by_no_burst() {
        let t0 = Instant::now();
        let mut p = pacer(100);
        p.frame_started(t0);
        // The frame took 35 ms; the next one is due at once.
        let t1 = t0 + ms(35);
        assert_eq!(p.wait(t1), Duration::ZERO);
        p.frame_started(t1);
        // No catching up: one full interval from the late start, not three frames back to back.
        assert_eq!(p.wait(t1), ms(10));
    }

    #[test]
    fn a_start_late_by_sleep_rounding_keeps_the_grid() {
        // 120 fps is 8.33 ms; a sleep rounded up to 9 ms starts every frame 0.67 ms late. Over a
        // second of such frames the schedule must still hold 120, not 111.
        let t0 = Instant::now();
        let mut p = pacer(120);
        p.frame_started(t0);
        let mut now = t0;
        let mut frames = 1;
        while now < t0 + Duration::from_secs(1) {
            // The loop sleeps until the deadline rounded up to a whole millisecond.
            let wait = p.wait(now);
            now += Duration::from_millis(wait.as_micros().div_ceil(1000) as u64);
            if !p.wait(now).is_zero() {
                continue;
            }
            p.frame_started(now);
            frames += 1;
        }
        assert!((119..=121).contains(&frames), "{frames} frames in a second");
    }

    #[test]
    fn a_steady_overload_never_runs_faster_than_the_rate() {
        // Frames that take 12 ms at a 10 ms interval: each starts as soon as the previous ends.
        let t0 = Instant::now();
        let mut p = pacer(100);
        let mut now = t0;
        for _ in 0..10 {
            assert_eq!(p.wait(now), Duration::ZERO);
            p.frame_started(now);
            now += ms(12);
        }
        assert_eq!(now - t0, ms(120));
    }

    #[test]
    fn uncapped_never_waits() {
        let t0 = Instant::now();
        let mut p = Pacer::new(FramePacing::Uncapped);
        for _ in 0..3 {
            assert_eq!(p.wait(t0), Duration::ZERO);
            p.frame_started(t0);
        }
    }
}
