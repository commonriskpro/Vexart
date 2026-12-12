//! Animated values: `create_transition` (eased, fixed duration) and `create_spring` (physics),
//! the counterparts of the TypeScript engine's primitives of the same names.
//!
//! An animation is a signal that moves toward a target. The signal's writes mark exactly the
//! nodes bound to it, so an animation costs one node update per frame. An animation has no clock
//! of its own: while a value is moving it asks for the next frame (see [`frames`](crate::frames))
//! and samples time-based progress when that frame starts, on the run loop's pacing grid. It stops
//! asking the moment the value settles, so an idle app schedules nothing and wakes for nothing.

use crate::reactive::{create_signal, on_cleanup, ReadSignal, Signal};
use crate::frames::{cancel_frame, request_frame, FrameId};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Easing curves over `t` in 0..1 (same set as the TypeScript `easing`).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Easing {
    /// Constant rate.
    Linear,
    /// Starts slow, accelerates (quadratic).
    EaseIn,
    /// Starts fast, decelerates (quadratic).
    EaseOut,
    /// Slow at both ends (quadratic); the default.
    #[default]
    EaseInOut,
    /// Cubic ease in.
    EaseInCubic,
    /// Cubic ease out.
    EaseOutCubic,
    /// Cubic ease in and out.
    EaseInOutCubic,
    /// Quartic ease in.
    EaseInQuart,
    /// Quartic ease out.
    EaseOutQuart,
    /// Quartic ease in and out.
    EaseInOutQuart,
    /// Overshoots the target slightly, then settles.
    EaseOutBack,
    /// Oscillates around the target before settling.
    EaseOutElastic,
    /// CSS-style cubic bezier through (0,0), (x1,y1), (x2,y2), (1,1).
    CubicBezier(f32, f32, f32, f32),
}

impl Easing {
    /// The eased progress for linear progress `t` (clamped to 0..1).
    pub fn apply(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Easing::Linear => t,
            Easing::EaseIn => t * t,
            Easing::EaseOut => 1.0 - (1.0 - t) * (1.0 - t),
            Easing::EaseInOut => {
                if t < 0.5 {
                    2.0 * t * t
                } else {
                    1.0 - (-2.0 * t + 2.0).powi(2) / 2.0
                }
            }
            Easing::EaseInCubic => t * t * t,
            Easing::EaseOutCubic => 1.0 - (1.0 - t).powi(3),
            Easing::EaseInOutCubic => {
                if t < 0.5 {
                    4.0 * t * t * t
                } else {
                    1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
                }
            }
            Easing::EaseInQuart => t.powi(4),
            Easing::EaseOutQuart => 1.0 - (1.0 - t).powi(4),
            Easing::EaseInOutQuart => {
                if t < 0.5 {
                    8.0 * t.powi(4)
                } else {
                    1.0 - (-2.0 * t + 2.0).powi(4) / 2.0
                }
            }
            Easing::EaseOutBack => {
                let c = 1.70158 + 1.0;
                1.0 + c * (t - 1.0).powi(3) + 1.70158 * (t - 1.0).powi(2)
            }
            Easing::EaseOutElastic => {
                if t == 0.0 || t == 1.0 {
                    t
                } else {
                    2f32.powf(-10.0 * t) * ((t * 10.0 - 0.75) * (2.0 * std::f32::consts::PI / 3.0)).sin() + 1.0
                }
            }
            Easing::CubicBezier(x1, y1, x2, y2) => {
                let point = |t: f32, p1: f32, p2: f32| {
                    let it = 1.0 - t;
                    3.0 * it * it * t * p1 + 3.0 * it * t * t * p2 + t * t * t
                };
                let slope = |t: f32, p1: f32, p2: f32| {
                    let it = 1.0 - t;
                    3.0 * it * it * p1 + 6.0 * it * t * (p2 - p1) + 3.0 * t * t * (1.0 - p2)
                };
                let mut guess = t;
                for _ in 0..8 {
                    let x = point(guess, x1, x2) - t;
                    if x.abs() < 0.001 {
                        break;
                    }
                    let dx = slope(guess, x1, x2);
                    if dx.abs() < 0.0001 {
                        break;
                    }
                    guess -= x / dx;
                }
                point(guess, y1, y2)
            }
        }
    }
}

/// Timing of a tween: how long, with which curve, after which delay.
#[derive(Clone, Copy, Debug)]
pub struct TransitionConfig {
    /// Length of the tween (default 300 ms).
    pub duration: Duration,
    /// Curve applied to the progress (default `EaseInOut`).
    pub easing: Easing,
    /// Wait before the tween starts.
    pub delay: Duration,
}

impl Default for TransitionConfig {
    fn default() -> Self {
        Self { duration: Duration::from_millis(300), easing: Easing::EaseInOut, delay: Duration::ZERO }
    }
}

/// Parameters of a damped spring.
#[derive(Clone, Copy, Debug)]
pub struct SpringConfig {
    /// Spring constant: higher pulls harder toward the target.
    pub stiffness: f32,
    /// Damping coefficient: higher settles with less oscillation.
    pub damping: f32,
    /// Mass of the animated value: higher is slower to move and to stop.
    pub mass: f32,
    /// Settled when both the velocity and the distance to the target are below this.
    pub precision: f32,
}

impl Default for SpringConfig {
    fn default() -> Self {
        Self { stiffness: 170.0, damping: 26.0, mass: 1.0, precision: 0.01 }
    }
}

enum Physics {
    Transition { cfg: TransitionConfig, from: f32, start: Instant },
    Spring { cfg: SpringConfig, velocity: f32, last: Instant },
}

struct State {
    physics: Physics,
    target: f32,
    current: f32,
    /// The frame request that will advance the value (`Some` while it is moving).
    frame: Option<FrameId>,
}

/// An animated number: read it like a signal (`get` is tracked), move it with `set`.
#[derive(Clone)]
pub struct Animation {
    value: Signal<f32>,
    state: Rc<RefCell<State>>,
}

impl Animation {
    /// The current value (tracked: effects and bound properties that read it follow the animation).
    pub fn get(&self) -> f32 {
        self.value.get()
    }

    /// The current value without tracking.
    pub fn get_untracked(&self) -> f32 {
        self.value.get_untracked()
    }

    /// The value as a read-only signal.
    pub fn signal(&self) -> ReadSignal<f32> {
        *self.value
    }

    /// Where the animation is heading.
    pub fn target(&self) -> f32 {
        self.state.borrow().target
    }

    /// Whether the value is still moving (a frame request is outstanding).
    pub fn is_animating(&self) -> bool {
        self.state.borrow().frame.is_some()
    }

    /// Move toward `target` from wherever the value is now (velocity is kept for springs).
    pub fn set(&self, target: f32) {
        let mut s = self.state.borrow_mut();
        if s.target == target && s.frame.is_some() {
            return;
        }
        if s.target == target && s.current == target {
            return;
        }
        s.target = target;
        let now = Instant::now();
        let current = s.current;
        match &mut s.physics {
            Physics::Transition { cfg, from, start } => {
                *from = current;
                *start = now + cfg.delay;
            }
            Physics::Spring { last, .. } => *last = now,
        }
        if s.frame.is_none() {
            s.frame = Some(self.request_tick());
        }
    }

    /// Ask for the next frame, to advance the value at its start.
    fn request_tick(&self) -> FrameId {
        let me = self.clone();
        request_frame(move |now| me.tick(now))
    }

    /// Stop where it is.
    pub fn stop(&self) {
        let mut s = self.state.borrow_mut();
        if let Some(f) = s.frame.take() {
            cancel_frame(f);
        }
        if let Physics::Spring { velocity, .. } = &mut s.physics {
            *velocity = 0.0;
        }
        s.target = s.current;
    }

    /// Advance to the frame that starts at `now`; ask for the next one unless settled.
    fn tick(&self, now: Instant) {
        let value = {
            let mut s = self.state.borrow_mut();
            // The request that called this is spent.
            s.frame = None;
            let target = s.target;
            let current = s.current;
            let (value, done) = match &mut s.physics {
                Physics::Transition { cfg, from, start } => {
                    if now < *start {
                        (current, false)
                    } else {
                        let elapsed = now.saturating_duration_since(*start);
                        if elapsed >= cfg.duration {
                            (target, true)
                        } else {
                            let t = cfg.easing.apply(elapsed.as_secs_f32() / cfg.duration.as_secs_f32());
                            (*from + (target - *from) * t, false)
                        }
                    }
                }
                Physics::Spring { cfg, velocity, last } => {
                    let dt = (now.saturating_duration_since(*last).as_secs_f32()).min(0.064);
                    *last = now;
                    let accel = (-cfg.stiffness * (current - target) - cfg.damping * *velocity) / cfg.mass;
                    *velocity += accel * dt;
                    let next = current + *velocity * dt;
                    if velocity.abs() < cfg.precision && (next - target).abs() < cfg.precision {
                        *velocity = 0.0;
                        (target, true)
                    } else {
                        (next, false)
                    }
                }
            };
            s.current = value;
            if !done {
                s.frame = Some(self.request_tick());
            }
            value
        };
        self.value.set(value);
    }
}

fn make(initial: f32, physics: Physics) -> Animation {
    let value = create_signal(initial);
    let state = Rc::new(RefCell::new(State { physics, target: initial, current: initial, frame: None }));
    let anim = Animation { value, state };
    let owner = anim.clone();
    on_cleanup(move || owner.stop());
    anim
}

/// A value that glides to each new target over a fixed duration along an easing curve.
pub fn create_transition(initial: f32, cfg: TransitionConfig) -> Animation {
    make(initial, Physics::Transition { cfg, from: initial, start: Instant::now() })
}

/// A value that follows its target like a damped spring.
pub fn create_spring(initial: f32, cfg: SpringConfig) -> Animation {
    make(initial, Physics::Spring { cfg, velocity: 0.0, last: Instant::now() })
}
