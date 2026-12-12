//! Frame pacing for the run loop: how often [`runtime::run`](crate::runtime::run) may start a frame.
//!
//! An app that stays dirty (an animation, a timer that writes a signal on every tick, a flood of
//! input) would otherwise render back to back, far faster than any display refreshes. The
//! `Pacer` is the whole scheduling rule, kept apart from the loop so it is a pure function of
//! instants: given the current time it says how long a frame must still wait.
//!
//! The rule: a frame starts no earlier than the previous frame's start plus one interval, on a
//! fixed grid: a frame that starts a little late (sleep rounding, load) does not shift the grid,
//! so the rate holds. A frame that becomes due after the app was idle, or that started a whole
//! interval late or more, starts immediately and restarts the grid from there, so pacing adds no
//! input latency to the first frame and never leads to a burst that tries to catch up.
//!
//! Animations ask for frames instead of running a clock of their own (see
//! [`frames`](crate::frames)): the loop runs their callbacks at a frame start on this same grid.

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

/// Period of the frame clock when frames are [`Uncapped`](FramePacing::Uncapped): requested frames
/// (see [`frames`](crate::frames); animations are the user) are still spaced this far apart, so
/// an animation does not turn the loop into a spin. It is the 60 Hz the animation tick always had.
const UNCAPPED_REQUEST_INTERVAL: Duration = Duration::from_micros(16_667);

/// The scheduling state of the run loop: when the next frame is allowed to start.
///
/// There is one grid of start instants. Under a cap it paces every frame, whatever made it
/// wanted. Uncapped it paces only the frames that were *requested* (they are the ones that would
/// spin); a frame that is merely dirty is never held back.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Pacer {
    capped: bool,
    interval: Duration,
    /// Earliest start of the next frame; `None` before the first one.
    allowed: Option<Instant>,
}

impl Pacer {
    pub(crate) fn new(pacing: FramePacing) -> Pacer {
        match pacing {
            FramePacing::Capped(rate) => Pacer { capped: true, interval: rate.interval(), allowed: None },
            FramePacing::Uncapped => Pacer { capped: false, interval: UNCAPPED_REQUEST_INTERVAL, allowed: None },
        }
    }

    fn grid_wait(&self, now: Instant) -> Duration {
        self.allowed.map_or(Duration::ZERO, |at| at.saturating_duration_since(now))
    }

    /// How long a frame that is wanted because something is dirty must still wait at `now`
    /// (zero: start it). Never waits when uncapped.
    pub(crate) fn wait(&self, now: Instant) -> Duration {
        if self.capped {
            self.grid_wait(now)
        } else {
            Duration::ZERO
        }
    }

    /// How long a requested frame (frame callbacks are pending) must still wait at `now`. Unlike
    /// [`wait`](Pacer::wait) it also paces an uncapped loop, at [`UNCAPPED_REQUEST_INTERVAL`].
    pub(crate) fn request_wait(&self, now: Instant) -> Duration {
        self.grid_wait(now)
    }

    /// Record that a dirty frame starts at `now`. Uncapped it records nothing.
    pub(crate) fn frame_started(&mut self, now: Instant) {
        if self.capped {
            self.callbacks_started(now);
        }
    }

    /// Record that a requested frame starts at `now` (its callbacks run, and it paints if they
    /// dirtied anything). The frame then needs no `frame_started`.
    ///
    /// The next start is one interval after the instant this one was allowed, not after the instant
    /// it began, as long as it began less than a whole interval after that: the rounding of the
    /// sleep (`poll(2)` takes whole milliseconds) and ordinary scheduling latency must not stretch
    /// every interval, or the loop would settle below its rate (16.7 ms slept as 17 ms is 58.8 fps)
    /// and, with another source of wakes beating against the grid, lose frames to every resync. A
    /// frame that began a whole interval late or more (the app was idle, or the previous frame
    /// overran) restarts the schedule from `now`: there is no burst to catch up.
    pub(crate) fn callbacks_started(&mut self, now: Instant) {
        self.allowed = Some(match self.allowed {
            Some(at) if now.saturating_duration_since(at) < self.interval => at + self.interval,
            _ => now + self.interval,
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
    fn a_start_less_than_an_interval_late_keeps_the_grid_and_a_full_interval_late_restarts_it() {
        let t0 = Instant::now();
        let mut p = pacer(100);
        p.frame_started(t0);
        // 9 ms late (interval 10): the grid holds, the next frame is due at t0 + 20.
        p.frame_started(t0 + ms(19));
        assert_eq!(p.wait(t0 + ms(19)), ms(1));
        // Exactly a whole interval late (due 20, started 30): restart from the late start.
        p.frame_started(t0 + ms(30));
        assert_eq!(p.wait(t0 + ms(30)), ms(10));
    }

    #[test]
    fn a_continuous_frame_requester_sustains_the_rate_under_scheduling_jitter() {
        // Wakes 0..6 ms after the deadline, in a repeating pattern: every frame is within one
        // interval of its slot, so the grid never resyncs and 100 fps is 100 frames a second.
        let t0 = Instant::now();
        let mut p = pacer(100);
        let mut now = t0;
        let mut frames = 0;
        let late = [0u64, 3, 6, 1, 5, 2, 4];
        while now < t0 + Duration::from_secs(1) {
            let wait = p.request_wait(now);
            now += wait + ms(late[frames % late.len()]);
            p.callbacks_started(now);
            frames += 1;
        }
        assert!((99..=101).contains(&frames), "{frames} frames in a second");
    }

    #[test]
    fn uncapped_paces_requested_frames_at_60_hz_and_never_holds_a_dirty_one() {
        let t0 = Instant::now();
        let mut p = Pacer::new(FramePacing::Uncapped);
        p.frame_started(t0);
        assert_eq!(p.request_wait(t0), Duration::ZERO, "a dirty frame does not move the request grid");
        p.callbacks_started(t0);
        assert_eq!(p.wait(t0), Duration::ZERO);
        assert_eq!(p.request_wait(t0), UNCAPPED_REQUEST_INTERVAL);
        assert_eq!(p.request_wait(t0 + UNCAPPED_REQUEST_INTERVAL), Duration::ZERO);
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
