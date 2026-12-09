//! A particle system for ambient canvas effects: the counterpart of the TypeScript
//! `createParticleSystem`. State is kept in flat arrays (one per field) and respawned in place, so
//! stepping and drawing allocate nothing.
//!
//! Random numbers come from a seeded generator (`seed` in the config), so a system started from
//! the same config behaves the same way on every run, which the TypeScript `Math.random` version
//! cannot offer.
//!
//! ```
//! use vexart_rs::canvas::CanvasContext;
//! use vexart_rs::particles::{ParticleConfig, ParticleSystem};
//!
//! let mut system = ParticleSystem::new(ParticleConfig { count: 50, ..ParticleConfig::new([0.0, 0.0, 200.0, 100.0]) });
//! system.tick(1.0 / 60.0);
//! let mut ctx = CanvasContext::new();
//! system.draw(&mut ctx);
//! assert_eq!(system.count(), 50);
//! assert!(!ctx.commands().is_empty());
//! ```

use crate::canvas::{CanvasContext, ShapeStyle};
use vexart_core::Color;

/// A `min`..`max` range.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Range {
    /// Lower end.
    pub min: f64,
    /// Upper end.
    pub max: f64,
}

impl Range {
    /// The range from `min` to `max`.
    pub const fn new(min: f64, max: f64) -> Self {
        Self { min, max }
    }
}

/// What a [`ParticleSystem`] simulates.
#[derive(Debug, Clone, PartialEq)]
pub struct ParticleConfig {
    /// Number of particles.
    pub count: usize,
    /// Spawn and wrap bounds: `[x, y, width, height]`.
    pub bounds: [f64; 4],
    /// Radius in pixels (default 1 to 3).
    pub radius: Range,
    /// Speed in pixels per second (default 0 to 10).
    pub speed: Range,
    /// Base colour; only its RGB is used, the alpha is per particle (default white).
    pub color: Color,
    /// Alpha, 0 to 255 (default 40 to 200).
    pub alpha: Range,
    /// Lifetime in seconds; `0..0` is immortal (the default).
    pub lifetime: Range,
    /// Draw a glow behind each particle.
    pub glow: bool,
    /// Glow radius as a multiple of the particle radius (default 3).
    pub glow_radius: f64,
    /// Glow intensity, 0 to 100 (default 40).
    pub glow_intensity: f64,
    /// Oscillate the alpha.
    pub twinkle: bool,
    /// Twinkle speed multiplier (default 1).
    pub twinkle_speed: f64,
    /// A constant drift added to every velocity, pixels per second.
    pub drift: [f64; 2],
    /// Seed of the random generator.
    pub seed: u64,
}

impl ParticleConfig {
    /// The defaults over `bounds` (`[x, y, width, height]`): 100 immortal white particles.
    pub fn new(bounds: [f64; 4]) -> Self {
        Self {
            count: 100,
            bounds,
            radius: Range::new(1.0, 3.0),
            speed: Range::new(0.0, 10.0),
            color: Color::from_rgba_u32(0xffffffff),
            alpha: Range::new(40.0, 200.0),
            lifetime: Range::new(0.0, 0.0),
            glow: false,
            glow_radius: 3.0,
            glow_intensity: 40.0,
            twinkle: false,
            twinkle_speed: 1.0,
            drift: [0.0, 0.0],
            seed: 1,
        }
    }
}

/// The simulation.
#[derive(Debug, Clone)]
pub struct ParticleSystem {
    cfg: ParticleConfig,
    immortal: bool,
    rng: u64,
    x: Vec<f32>,
    y: Vec<f32>,
    vx: Vec<f32>,
    vy: Vec<f32>,
    radius: Vec<f32>,
    alpha: Vec<u8>,
    base_alpha: Vec<u8>,
    age: Vec<f32>,
    lifetime: Vec<f32>,
    phase: Vec<f32>,
}

impl ParticleSystem {
    /// Start a system; every particle is spawned at random inside the bounds.
    pub fn new(cfg: ParticleConfig) -> Self {
        let n = cfg.count;
        let mut s = Self {
            immortal: cfg.lifetime.min == 0.0 && cfg.lifetime.max == 0.0,
            rng: cfg.seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1,
            x: vec![0.0; n],
            y: vec![0.0; n],
            vx: vec![0.0; n],
            vy: vec![0.0; n],
            radius: vec![0.0; n],
            alpha: vec![0; n],
            base_alpha: vec![0; n],
            age: vec![0.0; n],
            lifetime: vec![0.0; n],
            phase: vec![0.0; n],
            cfg,
        };
        s.reset();
        s
    }

    /// Number of particles.
    pub fn count(&self) -> usize {
        self.cfg.count
    }

    /// Spawn every particle again.
    pub fn reset(&mut self) {
        for i in 0..self.cfg.count {
            self.spawn(i);
        }
    }

    /// A uniform number in `0..1` (xorshift64*).
    fn unit(&mut self) -> f64 {
        let mut v = self.rng;
        v ^= v >> 12;
        v ^= v << 25;
        v ^= v >> 27;
        self.rng = v;
        (v.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
    }

    fn between(&mut self, r: Range) -> f64 {
        r.min + self.unit() * (r.max - r.min)
    }

    fn spawn(&mut self, i: usize) {
        let [bx, by, bw, bh] = self.cfg.bounds;
        self.x[i] = (bx + self.unit() * bw) as f32;
        self.y[i] = (by + self.unit() * bh) as f32;
        let angle = self.unit() * std::f64::consts::TAU;
        let speed = self.between(self.cfg.speed);
        self.vx[i] = (angle.cos() * speed + self.cfg.drift[0]) as f32;
        self.vy[i] = (angle.sin() * speed + self.cfg.drift[1]) as f32;
        self.radius[i] = self.between(self.cfg.radius) as f32;
        let a = self.between(self.cfg.alpha).round().clamp(0.0, 255.0) as u8;
        self.alpha[i] = a;
        self.base_alpha[i] = a;
        self.age[i] = 0.0;
        self.lifetime[i] = if self.immortal { 0.0 } else { self.between(self.cfg.lifetime) as f32 };
        self.phase[i] = (self.unit() * std::f64::consts::TAU) as f32;
    }

    /// Advance the simulation by `dt` seconds: move, wrap around the bounds, respawn the expired,
    /// twinkle and fade out near the end of a lifetime.
    pub fn tick(&mut self, dt: f32) {
        let [bx, by, bw, bh] = self.cfg.bounds.map(|v| v as f32);
        for i in 0..self.cfg.count {
            self.x[i] += self.vx[i] * dt;
            self.y[i] += self.vy[i] * dt;
            self.age[i] += dt;
            if self.x[i] < bx {
                self.x[i] += bw;
            } else if self.x[i] > bx + bw {
                self.x[i] -= bw;
            }
            if self.y[i] < by {
                self.y[i] += bh;
            } else if self.y[i] > by + bh {
                self.y[i] -= bh;
            }
            if !self.immortal && self.lifetime[i] > 0.0 && self.age[i] >= self.lifetime[i] {
                self.spawn(i);
            }
            if self.cfg.twinkle {
                let t = self.age[i] as f64 * self.cfg.twinkle_speed * 2.0 + self.phase[i] as f64;
                let osc = (t.sin() + 1.0) * 0.5;
                self.alpha[i] = (self.base_alpha[i] as f64 * (0.3 + 0.7 * osc)).round() as u8;
            }
            if !self.immortal && self.lifetime[i] > 0.0 {
                let remaining = self.lifetime[i] - self.age[i];
                let window = self.lifetime[i] * 0.3;
                if remaining < window && remaining > 0.0 {
                    self.alpha[i] = (self.alpha[i] as f32 * (remaining / window)).round() as u8;
                }
            }
        }
    }

    /// Record the particles into `ctx`: a glow behind each (when enabled and bright enough), then
    /// the dot.
    pub fn draw(&self, ctx: &mut CanvasContext) {
        let c = self.cfg.color;
        for i in 0..self.cfg.count {
            let a = self.alpha[i];
            if a == 0 {
                continue;
            }
            let r = self.radius[i] as f64;
            let (x, y) = (self.x[i] as f64, self.y[i] as f64);
            if self.cfg.glow && a > 30 {
                let glow = Color { a: (a as f64 * 0.4).round() as u8, ..c };
                ctx.glow(x, y, r * self.cfg.glow_radius, r * self.cfg.glow_radius, glow, self.cfg.glow_intensity);
            }
            ctx.circle(x, y, r, ShapeStyle::fill(Color { a, ..c }));
        }
    }
}
