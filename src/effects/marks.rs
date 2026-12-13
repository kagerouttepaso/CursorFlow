use super::{
    Kind, Point, Preset,
    comet::{Comet, Spark},
    smooth,
};
use crate::limits::MAX_SPARKS;
use std::collections::VecDeque;

#[derive(Default)]
pub struct Marks {
    comet: Comet,
    last: Option<(Point, f64)>,
    nib: Point,
    momentum: Point,
    last_flick: Option<(f64, Point)>,
    seed: u32,
    live: VecDeque<Drop>,
    visible: Vec<Spark>,
}

struct Drop {
    born: f64,
    origin: Point,
    life: f32,
    alpha: f32,
    radius: f32,
    throw: Point,
    flight: f32,
}

impl Drop {
    fn sample(&self, now: f64) -> Option<Spark> {
        let age = (now - self.born) as f32;
        let u = age / self.life;
        if !(0.0..1.).contains(&u) {
            return None;
        }
        // 払いの方向へ細長く飛んで着地し、中心を動かさずに染みが広がる。
        let t = (age / self.flight).min(1.);
        let soak = smooth((age - self.flight) / (0.65 * (self.life - self.flight)));
        Some(Spark {
            pos: self.origin + self.throw * (t * (2. - t)),
            axis: self.throw * (1. / self.throw.len().max(0.001)),
            radius: self.radius * (0.50 + 0.50 * t + 0.75 * soak),
            stretch: 1. + 0.56 * (1. - soak) + 3.6 * (1. - t).powi(2),
            alpha: self.alpha * smooth(u / 0.05) * (1. - smooth((u - 0.35) / 0.65)),
            glint: soak,
        })
    }
}

fn dot(a: Point, b: Point) -> f32 {
    a.0 * b.0 + a.1 * b.1
}

impl Marks {
    fn random(&mut self) -> f32 {
        self.seed = self.seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (self.seed >> 8) as f32 / 16777216.
    }

    pub fn push(&mut self, p: Point, time: f64, scale: f32, power: f32, cfg: &Preset) {
        match cfg.kind {
            Kind::Comet => return self.comet.push(p, time, scale, power, cfg),
            Kind::Ink => {}
            _ => return,
        }
        let Some((prev, t)) = self.last else {
            self.last = Some((p, time));
            return;
        };
        if time <= t || prev == p {
            return;
        }
        self.last = Some((p, time));
        let dt = (time - t) as f32;
        if dt > 0.05 || (!cfg.trail.enabled && power <= 0.) {
            self.nib = Point::default();
            self.momentum = Point::default();
            self.last_flick = None;
            return;
        }
        // ペン先より墨のほうが遅れて向きを変える。その差が開いた瞬間だけ墨を飛ばす。
        let input = (p - prev) * (1. / (scale * dt.max(0.00005)));
        self.nib = self.nib.lerp(input, 1. - (-dt / 0.006).exp());
        self.momentum = self.momentum.lerp(input, 1. - (-dt / 0.047).exp());
        let speed = self.momentum.len();
        let tip_speed = self.nib.len();
        if speed < 440. || tip_speed < 125. {
            return;
        }
        let incoming = self.momentum * speed.recip();
        let heading = self.nib * tip_speed.recip();
        let turn = 1. - dot(incoming, heading);
        let brake = 1. - tip_speed / speed;
        // 直進では距離にも速さにも比例させない。勢いのある払いの急減速も拾う。
        if turn < 0.043 && !(speed > 1050. && brake > 0.52) {
            return;
        }
        if let Some((at, dir)) = self.last_flick
            && (time - at < 0.113 || (time - at < 0.30 && dot(dir, incoming) > -0.36))
        {
            return;
        }
        self.last_flick = Some((time, incoming));
        let force = smooth((speed - 440.) / 1750.);
        let width = (cfg.trail.half_width / 10.5).sqrt();
        let strength = if cfg.trail.enabled {
            0.48 + 0.52 * force
        } else {
            power
        };
        let side = Point(-incoming.1, incoming.0);
        let bend = -dot(heading, side);
        let aim = incoming + side * (bend * 0.46);
        let reach = scale * width * (19. + 0.022 * speed.min(4200.) + power * 34.);
        let count = 4 + (force * 3.) as usize;
        for i in 0..count {
            // 墨の塊、その手前のちぎれた滴、遠くまで飛ぶ細かい飛沫を同じ方向にまとめる。
            let (range, size, spread) = match i {
                0 => (0.72, 7.1, 0.),
                1 => (0.39, 4.1, 0.055),
                2 => (1.12, 2.4, 0.08),
                _ => (
                    0.38 + self.random() * 0.9,
                    1.45 + self.random() * 1.85,
                    0.26,
                ),
            };
            let lateral = (2. * self.random() - 1.) * spread;
            let drop = Drop {
                born: time,
                origin: p,
                throw: (aim * range + side * lateral) * reach,
                flight: cfg.trail.lifetime.min(0.25) * (0.17 + 0.16 * range),
                radius: scale * width * size * (0.82 + 0.36 * self.random()),
                alpha: strength,
                life: cfg.trail.lifetime * (0.81 + 0.19 * self.random()),
            };
            if self.live.len() == MAX_SPARKS {
                self.live.pop_front();
            }
            self.live.push_back(drop);
        }
    }

    pub fn sample(&mut self, kind: Kind, now: f64) -> &[Spark] {
        if kind == Kind::Comet {
            return self.comet.sample(now);
        }
        self.visible.clear();
        self.live.retain(|mark| {
            if let Some(s) = mark.sample(now) {
                self.visible.push(s);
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
    fn ink_flicks_once_forward_on_reversal_then_spreads_in_place() {
        let mut cfg = Preset::default();
        cfg.select(Kind::Ink);
        for hz in [125, 1000, 8000] {
            let mut marks = Marks::default();
            for i in 0..=hz * 3 / 10 {
                let t = i as f64 / hz as f64;
                let x = 3000. * (0.20 - (t - 0.20).abs()) as f32;
                marks.push(Point(x, 50.), t, 1., 0., &cfg);
                if t <= 0.2 {
                    assert!(marks.live.is_empty());
                }
            }
            assert!((4..=7).contains(&marks.live.len()));
            let m = &marks.live[0];
            for d in &marks.live {
                assert_eq!(d.born, m.born);
                assert!(d.throw.0 > d.throw.1.abs());
            }
            let a = m.sample(m.born + 0.11).unwrap();
            let b = m.sample(m.born + 0.16).unwrap();
            assert!(a.pos.0 > 600. && a.pos == b.pos && b.radius > a.radius);
            assert!(marks.sample(Kind::Ink, 0.6).is_empty());
        }
    }

    #[test]
    fn ink_stays_quiet_on_slow_circles_and_breaks_free_on_fast_curves() {
        let mut cfg = Preset::default();
        cfg.select(Kind::Ink);
        for radius in [5., 180.] {
            let mut marks = Marks::default();
            for i in 0..=600 {
                let a = i as f32 * 0.012;
                marks.push(
                    Point(a.cos(), a.sin()) * radius,
                    i as f64 * 0.001,
                    1.,
                    0.,
                    &cfg,
                );
            }
            assert_eq!(marks.live.is_empty(), radius == 5.);
        }
    }
}
