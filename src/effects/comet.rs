use crate::{
    config::Preset,
    limits::MAX_SPARKS,
    motion::{Point, smooth},
};
use std::collections::VecDeque;

// 描画に必要な現在の位置・姿だけをGPUに渡す。HLSLのSparkと同じ並び。
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spark {
    pub pos: Point,
    pub radius: f32,
    pub alpha: f32,
    pub(super) axis: Point,
    pub(super) stretch: f32,
    pub(super) glint: f32,
}

impl Spark {
    pub fn extent(&self) -> f32 {
        self.radius * (self.stretch + 0.5).max(1.25)
    }
}

struct Particle {
    born: f64,
    origin: Point,
    velocity: Point,
    lifetime: f32,
    radius: f32,
    brightness: f32,
    phase: f32,
}

impl Particle {
    fn sample(&self, now: f64) -> Option<Spark> {
        let age = (now - self.born) as f32;
        let u = age / self.lifetime;
        if !(0.0..1.0).contains(&u) {
            return None;
        }
        // 飛び出した後は速度を落とす。描画回数や他のモニターの更新には依存しない。
        let drag = 0.075 + 0.045 * self.phase;
        let decay = (-age / drag).exp();
        let speed = self.velocity.len();
        let axis = self.velocity * (1. / speed.max(0.01));
        // 粒ごとの発光時刻は維持し、帯の余韻より短く、立ち上がりの速い光にする。
        let peak = (u - (0.20 + 0.36 * self.phase)) * self.lifetime;
        let flash = smooth(1. - peak.abs() / if peak < 0. { 0.014 } else { 0.042 });
        let fade = smooth(u / 0.09) * (1. - smooth((u - 0.24) / 0.76));
        let base = self.brightness * fade * 0.82;
        let highlight = (self.brightness * 1.95).min(1.) * fade.sqrt();
        Some(Spark {
            pos: self.origin + self.velocity * (drag * (1. - decay)),
            radius: self.radius * (1. + 0.25 * flash),
            alpha: base + (highlight - base) * flash,
            axis,
            stretch: 1. + (speed * decay * (0.008 - 0.005 * self.phase) / self.radius).min(3.),
            glint: flash * (0.32 + 0.68 * self.phase),
        })
    }
}

#[derive(Default)]
pub struct Comet {
    last: Option<(Point, f64)>,
    fast: Point,
    slow: Point,
    fraction: f32,
    seed: u32,
    live: VecDeque<Particle>,
    visible: Vec<Spark>,
}

impl Comet {
    // 乱数を進めるのは発生時だけ。同じ入力なら各フレームで同じ粒を追跡できる。
    fn random(&mut self) -> f32 {
        self.seed = self.seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (self.seed >> 8) as f32 / 16777216.
    }

    pub fn push(&mut self, p: Point, time: f64, scale: f32, power: f32, cfg: &Preset) {
        let Some((prev, t)) = self.last else {
            self.last = Some((p, time));
            return;
        };
        if time <= t || prev == p {
            return;
        }
        self.last = Some((p, time));
        let dt = (time - t) as f32;
        if dt > 0.050 || (!cfg.trail.enabled && power <= 0.) {
            self.fast = Point::default();
            self.slow = Point::default();
            self.fraction = 0.;
            return;
        }
        let step = (p - prev) * (1. / scale);
        let velocity = step * (1. / dt.max(0.00005));
        self.fast = self.fast.lerp(velocity, 1. - (-dt / 0.008).exp());
        self.slow = self.slow.lerp(velocity, 1. - (-dt / 0.026).exp());
        let speed = self.fast.len();
        let strength = smooth((speed - 120.) / 1450.);
        // 直進では帯の両側へ。旋回時は少し前の進行方向に残った勢いを外へ逃がす。
        let outward = self.slow - self.fast;
        let turn = (outward.len() / 4500.).min(1.);
        let limit = (MAX_SPARKS as f32 / cfg.trail.lifetime).min(1100.);
        let rate = (step.len() * (0.12 + 0.09 * strength) + turn * dt * 300.).min(dt * limit);
        if rate <= 0. {
            return;
        }
        let mut next = 1. - self.fraction;
        self.fraction = (self.fraction + rate).fract();
        while next <= rate {
            let f = (next / rate).min(1.);
            next += 1.;
            let born = t + (time - t) * f as f64;
            let drift = self.slow * (0.035 + 0.048 * self.random())
                + outward * (turn * turn * (0.015 + 0.055 * self.random()));
            let normal = Point(-self.fast.1, self.fast.0) * (1. / speed.max(1.));
            let side = self.random() * 2. - 1.;
            let width = (cfg.trail.half_width / 10.).sqrt();
            let spread = width * (95. + 175. * strength + power * (760. + turn * 525.));
            let launch = drift + normal * (side * spread);
            let launch = launch * (1. / (1. + launch.len() / 3200.));
            let phase = self.random();
            let lifetime = cfg.trail.lifetime * (0.56 + 0.42 * self.random());
            let radius = scale * (3.5 + 3.8 * phase * phase + power * 2.2);
            let brightness = (0.58 + 0.42 * self.random()) * strength.max(power);
            if brightness < 0.015 {
                continue;
            }
            if self.live.capacity() == 0 {
                self.live.reserve_exact(MAX_SPARKS);
                self.visible.reserve_exact(MAX_SPARKS);
            }
            if self.live.len() == MAX_SPARKS {
                self.live.pop_front();
            }
            self.live.push_back(Particle {
                born,
                origin: prev.lerp(p, f) + normal * (side * scale * width * (2. + power * 5.)),
                velocity: launch * scale,
                lifetime,
                radius,
                brightness,
                phase,
            });
        }
    }

    pub fn sample(&mut self, now: f64) -> &[Spark] {
        self.visible.clear();
        self.live.retain(|particle| {
            if let Some(spark) = particle.sample(now) {
                self.visible.push(spark);
                true
            } else {
                false
            }
        });
        &self.visible
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glint_has_a_short_attack_and_does_not_stretch_with_trail_duration() {
        for lifetime in [0.12, 0.3, 0.5] {
            let p = Particle {
                born: 0.,
                origin: Point::default(),
                velocity: Point(200., 100.),
                lifetime,
                radius: 6.,
                brightness: 0.8,
                phase: 0.5,
            };
            let peak = f64::from(0.38 * lifetime);
            let before = p.sample(peak - 0.014).unwrap();
            let bright = p.sample(peak).unwrap();
            let after = p.sample(peak + 0.014).unwrap();
            assert!(bright.alpha > before.alpha && bright.alpha > after.alpha);
            assert!(before.glint < 0.01 && after.glint > 0.4);
            assert!(p.sample(peak + 0.042).unwrap().glint < 0.01);
        }
    }

    #[test]
    fn rotating_the_stroke_rotates_the_spray_and_extra_frames_do_not_change_it() {
        let cfg = Preset::default();
        let (mut a, mut b) = (Comet::default(), Comet::default());
        for i in 0..=300 {
            let t = i as f64 / 1000.;
            let u = t as f32 * 24.;
            let p = Point(560. * u.cos(), 450. * u.sin());
            a.push(p, t, 1., 1., &cfg);
            b.push(Point(-p.1, p.0), t, 1., 1., &cfg);
            if i % 6 == 0 {
                a.sample(t);
            }
        }
        let left = a.sample(0.301);
        let right = b.sample(0.301);
        assert!(left.len() > 100 && left.len() <= MAX_SPARKS);
        assert_eq!(left.len(), right.len());
        for (p, q) in left.iter().zip(right) {
            assert!((Point(-p.pos.1, p.pos.0) - q.pos).len() < 0.01);
        }
    }

    #[test]
    fn emitted_particles_keep_their_momentum_through_reversals() {
        let cfg = Preset::default();
        let mut emitter = Comet::default();
        for i in 0..=200 {
            let x = if i <= 100 { i } else { 200 - i };
            emitter.push(Point(x as f32 * 10., 0.), i as f64 / 1000., 1., 1., &cfg);
        }
        let mut above = false;
        let mut below = false;
        for p in &emitter.live {
            let Some(s) = p.sample(0.2) else { continue };
            let dx = s.pos.0 - p.origin.0;
            if p.born > 0.07 && p.born < 0.1 {
                assert!(dx > 5.);
            }
            if p.born > 0.16 && p.born < 0.18 {
                assert!(dx < -2.);
            }
            above |= s.pos.1 < -30.;
            below |= s.pos.1 > 30.;
        }
        assert!(above && below);
        assert!(emitter.sample(0.201).iter().any(|p| p.pos.0 > 1000.));
        assert!(emitter.sample(0.7).is_empty());
    }
}
