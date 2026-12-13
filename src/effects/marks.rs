use super::{
    Kind, Point, Preset,
    comet::{Comet, Spark},
    smooth,
};
use crate::limits::MAX_SPARKS;
use std::collections::VecDeque;

// 進行中の帯から離れ、通過した場所に残る光と墨。Comet と同じ描画バッファを使う。
#[derive(Default)]
pub struct Marks {
    comet: Comet,
    last: Option<(Point, f64)>,
    velocity: Point,
    fraction: f32,
    phase: f32,
    seed: u32,
    live: VecDeque<Mark>,
    visible: Vec<Spark>,
}

struct Mark {
    born: f64,
    origin: Point,
    life: f32,
    alpha: f32,
    radius: f32,
    shape: Shape,
}

enum Shape {
    Curtain { height: f32, lean: f32, hue: f32 },
    Ink { throw: Point, flight: f32 },
}

impl Mark {
    fn sample(&self, now: f64) -> Option<Spark> {
        let age = (now - self.born) as f32;
        let u = age / self.life;
        if !(0.0..1.).contains(&u) {
            return None;
        }
        let fade = self.alpha * (1. - smooth((u - 0.28) / 0.72));
        match self.shape {
            Shape::Curtain { height, lean, hue } => {
                // 幕の足は通過点に留まり、光の上端が先に伸びる。消え際に裾も浮かぶ。
                let rise = height * (0.12 + 0.88 * smooth(u / 0.56));
                let axis = Point(lean, -1.) * (1. / (1. + lean * lean).sqrt());
                Some(Spark {
                    pos: self.origin + axis * (0.5 * rise + height * 0.26 * u * u * u),
                    axis,
                    radius: self.radius,
                    stretch: 0.5 * rise / self.radius,
                    alpha: fade * smooth(u / 0.12),
                    glint: hue,
                })
            }
            Shape::Ink { throw, flight } => {
                // 払いの方向へ細長く飛んで着地し、中心を動かさずに染みが広がる。
                let t = (age / flight).min(1.);
                let soak = smooth((age - flight) / (0.65 * (self.life - flight)));
                Some(Spark {
                    pos: self.origin + throw * (t * (2. - t)),
                    axis: throw * (1. / throw.len().max(0.001)),
                    radius: self.radius * (0.50 + 0.50 * t + 0.88 * soak),
                    stretch: 1. + 2.7 * (1. - t).powi(2),
                    alpha: fade * smooth(u / 0.055),
                    glint: soak,
                })
            }
        }
    }
}

impl Marks {
    fn random(&mut self) -> f32 {
        self.seed = self.seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (self.seed >> 8) as f32 / 16777216.
    }

    pub fn push(&mut self, p: Point, time: f64, scale: f32, power: f32, cfg: &Preset) {
        match cfg.kind {
            Kind::Comet => return self.comet.push(p, time, scale, power, cfg),
            Kind::Aurora | Kind::Ink => {}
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
            self.velocity = Point::default();
            self.fraction = 0.;
            return;
        }
        let step = (p - prev) * (1. / scale);
        let old = self.velocity;
        self.velocity = old.lerp(step * (1. / dt.max(0.00005)), 1. - (-dt / 0.012).exp());
        let speed = self.velocity.len();
        let force = smooth((speed - 145.) / 1100.);
        let width = (cfg.trail.half_width / 10.5).sqrt();
        let light = if cfg.trail.enabled {
            force.max(power)
        } else {
            power
        };
        let distance = step.len();
        let start = self.phase;
        self.phase = (start + distance * 0.036) % std::f32::consts::TAU;
        let curtain = cfg.kind == Kind::Aurora;
        // 入力頻度に関係なく距離で発生させる。急旋回で失った速度の分だけ墨を飛ばす。
        let amount = if curtain {
            distance / (2.8 * width)
        } else {
            distance / (34. * width) + (old.len() - speed).max(0.) / 430.
        };
        let budget = if curtain { MAX_SPARKS } else { MAX_SPARKS / 2 };
        let rate = amount.min(dt * budget as f32 / cfg.trail.lifetime);
        if light < 0.01 || rate <= 0. {
            return;
        }
        let mut next = 1. - self.fraction;
        self.fraction = (self.fraction + rate).fract();
        while next <= rate {
            let f = next / rate;
            next += 1.;
            let mut mark = Mark {
                born: t + (time - t) * f as f64,
                origin: prev.lerp(p, f),
                life: cfg.trail.lifetime,
                radius: scale * width,
                alpha: light,
                shape: if curtain {
                    let phase = start + f * distance * 0.036;
                    let fold = 0.5 + 0.5 * (phase + 0.7 * (2. * phase).sin()).sin();
                    let height = (24. + 46. * fold + 16. * self.random())
                        * (0.56 + 0.44 * force + 0.55 * power);
                    Shape::Curtain {
                        height: height * scale * width,
                        lean: 0.16 + 0.13 * (phase + 1.).cos(),
                        hue: fold,
                    }
                } else {
                    let forward = self.velocity * (1. / speed.max(1.));
                    let side = Point(-forward.1, forward.0);
                    let sweep = (self.random() - 0.5) * 2.;
                    let throw = forward * (4. + 0.009 * speed.min(5400.) * self.random())
                        + side * (sweep * (13. + 26. * force + 40. * power));
                    Shape::Ink {
                        throw: throw * (width * scale),
                        flight: cfg.trail.lifetime.min(0.235) * (0.17 + 0.24 * self.random()),
                    }
                },
            };
            if curtain {
                // 大きく振って発生数の上限に達しても、隣の光とつながる幅を確保する。
                mark.radius *= 7.5 * (amount / rate).clamp(1., 2.5);
                mark.alpha *= 0.38 + 0.38 * self.random();
            } else {
                mark.radius *= 1.7 + 6.4 * self.random().powi(2) + power;
                // 大きな一滴のすぐ先に小さな飛沫を残す。
                if mark.radius > 4. * width * scale
                    && let Shape::Ink { throw, flight } = mark.shape
                {
                    self.emit(Mark {
                        radius: 0.43 * mark.radius,
                        shape: Shape::Ink {
                            throw: throw * 1.47,
                            flight: flight * 1.18,
                        },
                        ..mark
                    });
                }
            }
            self.emit(mark);
        }
    }

    fn emit(&mut self, mark: Mark) {
        if self.live.len() == MAX_SPARKS {
            self.live.pop_front();
        }
        self.live.push_back(mark);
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
    fn curtains_rise_while_landed_ink_spreads_in_place() {
        for kind in [Kind::Ink, Kind::Aurora] {
            let mut cfg = Preset::default();
            cfg.select(kind);
            let mut marks = Marks::default();
            for i in 0..=150 {
                marks.push(Point(i as f32 * 2., 50.), i as f64 * 0.001, 1., 0., &cfg);
            }
            let m = marks.live.back().unwrap();
            let a = m.sample(m.born + 0.12).unwrap();
            let b = m.sample(m.born + 0.17).unwrap();
            if kind == Kind::Ink {
                assert!(a.pos != m.origin && a.pos == b.pos);
                assert!(b.radius > a.radius);
                assert_eq!(b.stretch, 1.);
            } else {
                assert!(b.pos.1 < a.pos.1 && a.pos.1 < m.origin.1);
                assert!(b.alpha < a.alpha);
            }
            assert!(marks.sample(kind, 0.4).is_empty());
        }
    }

    #[test]
    fn marks_are_quiet_at_low_speed_and_independent_of_refresh_rate() {
        for kind in [Kind::Aurora, Kind::Ink] {
            let mut cfg = Preset::default();
            cfg.select(kind);
            let (mut a, mut b) = (Marks::default(), Marks::default());
            for i in 0..=800 {
                let t = i as f64 * 0.001;
                let x = if i <= 400 {
                    i as f32 * 0.11
                } else {
                    44. + (i - 400) as f32 * 8.
                };
                for m in [&mut a, &mut b] {
                    m.push(Point(x, 80.), t, 1., 0., &cfg);
                }
                if i == 400 {
                    assert!(a.sample(kind, t).is_empty());
                }
                if i % 6 == 0 {
                    a.sample(kind, t);
                }
            }
            let visible = a.sample(kind, 0.801);
            assert!(!visible.is_empty() && visible.len() <= MAX_SPARKS);
            assert_eq!(visible, b.sample(kind, 0.801));
        }
    }
}
