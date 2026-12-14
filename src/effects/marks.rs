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
    recent: Point,
    momentum: Point,
    last_flick: Option<(f64, Point)>,
    // 次の滴が離れるまでに必要な回転角。時間ではなくストロークで進める。
    arc_left: f32,
    seed: u32,
    live: VecDeque<Drop>,
    visible: Vec<Spark>,
}

enum Spray {
    Flick {
        aim: Point,
        side: Point,
    },
    Curve {
        heading: Point,
        outward: Point,
        flowing: f32,
    },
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
        // 細く尾を引いて飛び、着地するとわずかに平たくなる。輪郭を保って消す。
        let t = (age / self.flight).min(1.);
        let soak = smooth((age - self.flight) / (0.65 * (self.life - self.flight)));
        Some(Spark {
            pos: self.origin + self.throw * (t * (2. - t)),
            axis: self.throw * (1. / self.throw.len().max(0.001)),
            radius: self.radius * (0.56 + 0.44 * t + 0.19 * soak),
            stretch: 1.12 + 0.54 * (1. - soak) + 4.2 * (1. - t).powi(2),
            alpha: self.alpha * smooth(u / 0.028) * (1. - smooth((u - 0.54) / 0.46)),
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
        let Some((speed, spray)) =
            self.ink_release(p, time, scale, cfg.trail.enabled || power > 0.)
        else {
            return;
        };
        let force = smooth((speed - 440.) / 1750.);
        let width = (cfg.trail.half_width / 10.5).sqrt();
        let strength = if cfg.trail.enabled {
            0.48 + 0.52 * force
        } else {
            power
        };
        let reach = scale * width * (21. + 0.024 * speed.min(4200.) + power * 34.);
        match spray {
            Spray::Curve {
                heading,
                outward,
                flowing,
            } => {
                // 旋回では接線の先へ飛んで弧の外へ離れる。ときどき小さな滴がちぎれる。
                let axis = heading * (0.46 + 0.46 * self.random())
                    + outward * (0.20 + 0.47 * self.random());
                let range = 0.22 + 0.72 * self.random();
                let size = 1.75 + 3.12 * self.random().powi(2);
                let drop = Drop {
                    born: time,
                    origin: p,
                    throw: axis * (reach * range),
                    flight: cfg.trail.lifetime.min(0.25) * (0.14 + 0.19 * range),
                    radius: scale * width * size,
                    alpha: strength * (0.75 + 0.25 * flowing),
                    life: cfg.trail.lifetime * (0.62 + 0.32 * self.random()),
                };
                if self.random() < 0.36 {
                    self.emit(Drop {
                        radius: drop.radius * 0.50,
                        throw: drop.throw * 1.27,
                        flight: drop.flight * 1.15,
                        ..drop
                    });
                }
                self.splinter(&drop, outward, power);
                self.emit(drop);
            }
            Spray::Flick { aim, side } => {
                let count = 5 + (force * 4.) as usize;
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
                    if i < 3 {
                        self.splinter(&drop, side, power);
                        self.splinter(&drop, side * -1., power);
                    }
                    self.emit(drop);
                }
            }
        }
    }

    // 判定中は次の発生位置だけを決め、飛沫の形や個数の計算は発生時に限る。
    fn ink_release(
        &mut self,
        p: Point,
        time: f64,
        scale: f32,
        enabled: bool,
    ) -> Option<(f32, Spray)> {
        let Some((prev, t)) = self.last else {
            self.last = Some((p, time));
            return None;
        };
        if time <= t || prev == p {
            return None;
        }
        self.last = Some((p, time));
        let dt = (time - t) as f32;
        if dt > 0.05 || !enabled {
            self.nib = Point::default();
            self.recent = Point::default();
            self.momentum = Point::default();
            self.last_flick = None;
            self.arc_left = 0.08;
            return None;
        }
        // 筆先と墨の向きの差、筆先自体が向きを変えた速さを別々に測る。
        let input = (p - prev) * (1. / (scale * dt.max(0.00005)));
        let old_nib = self.nib;
        self.nib = self.nib.lerp(input, 1. - (-dt / 0.006).exp());
        // 1入力ずつの角度はピクセルの丸めに敏感。短い区間と長い区間で
        // 向きを比べ、ゆるやかな旋回を何度も切り返しと誤認しないようにする。
        const LAG: f32 = 0.012;
        self.recent = self
            .recent
            .lerp(old_nib.lerp(self.nib, 0.5), 1. - (-dt / LAG).exp());
        self.momentum = self.momentum.lerp(input, 1. - (-dt / 0.047).exp());
        let speed = self.momentum.len();
        let tip_speed = self.nib.len();
        if speed < 440. || tip_speed < 125. {
            return None;
        }
        let incoming = self.momentum * speed.recip();
        let heading = self.nib * tip_speed.recip();
        let turn = 1. - dot(incoming, heading);
        let brake = 1. - tip_speed / speed;
        let side = Point(-incoming.1, incoming.0);
        let bend = -dot(heading, side);
        let recent_speed = self.recent.len().max(1.);
        let recent = self.recent * recent_speed.recip();
        let local_turn = 1. - dot(recent, heading);
        let curve = dot(recent, Point(-heading.1, heading.0));
        let flick = turn > 1.
            || (local_turn > 0.085 && local_turn > 0.61 * turn)
            || (speed > 1050. && brake > 0.52);

        if flick {
            // 一度の切り返しを複数の入力にまたがって検出しても一度だけ飛ばす。
            if let Some((at, dir)) = self.last_flick
                && (time - at < 0.068 || (time - at < 0.19 && dot(dir, incoming) > 0.))
            {
                return None;
            }
            self.last_flick = Some((time, incoming));
            self.arc_left = 0.08;
            let aim = incoming + side * (bend * 0.46);
            Some((speed, Spray::Flick { aim, side }))
        } else {
            let flowing = smooth((tip_speed - 570.) / 1210.)
                * smooth((curve.abs() - 0.035) / 0.10)
                * smooth((bend.abs() - 0.06) / 0.19);
            if flowing < 0.04
                || curve * bend <= 0.
                || self.last_flick.is_some_and(|(at, _)| time - at < 0.046)
            {
                return None;
            }
            // 墨の速度ベクトルが掃いた角度。横向きの速度成分を半径に相当する
            // 遅れ距離で割るので、入力周期が変わっても同じ弧で同程度の量になる。
            let swept = curve.abs() * tip_speed * dt / (LAG * recent_speed);
            self.arc_left -= swept * flowing;
            if self.arc_left > 0. {
                return None;
            }
            self.arc_left = self.arc_left.max(-0.04) + 0.064 + 0.175 * self.random();
            let outward = Point(-heading.1, heading.0) * bend.signum();
            Some((
                speed,
                Spray::Curve {
                    heading,
                    outward,
                    flowing,
                },
            ))
        }
    }

    // 大振りの間だけ主滴の脇に小滴を残す。主滴の乱数列と飛ぶ方向は変えない。
    fn splinter(&mut self, drop: &Drop, side: Point, power: f32) {
        if power <= 0. {
            return;
        }
        self.emit(Drop {
            throw: drop.throw * 0.80 + side * (drop.radius * (1.4 + 2.8 * power)),
            radius: drop.radius * 0.45,
            alpha: drop.alpha * power,
            flight: drop.flight * 1.15,
            life: drop.life * 0.84,
            ..*drop
        });
    }

    fn emit(&mut self, drop: Drop) {
        if self.live.len() == MAX_SPARKS {
            self.live.pop_front();
        }
        self.live.push_back(drop);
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
            assert!((5..=9).contains(&marks.live.len()));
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
    fn circles_shed_along_the_arc_without_replaying_the_reversal_burst() {
        let mut cfg = Preset::default();
        cfg.select(Kind::Ink);
        cfg.trail.lifetime = 0.5;
        for hz in [125, 1000, 8000] {
            for seconds in [0.21, 0.36, 0.54] {
                let mut marks = Marks::default();
                let mut sectors = [false; 12];
                let mut emitted = 0;
                for i in 0..=(hz as f64 * seconds * 2.) as usize {
                    let t = i as f64 / hz as f64;
                    let theta = (t / seconds * std::f64::consts::TAU) as f32;
                    let radial = Point(theta.cos(), theta.sin());
                    let p = radial * 180.;
                    if i % 5 == 0 {
                        marks.sample(Kind::Ink, t);
                    }
                    let n = marks.live.len();
                    marks.push(Point(p.0.round(), p.1.round()), t, 1., 0., &cfg);
                    if t < seconds {
                        continue;
                    }
                    assert!(marks.last_flick.is_none(), "{hz} Hz, {seconds} s");
                    if marks.live.len() > n {
                        assert!(marks.live.len() - n <= 2);
                        assert!(dot(marks.live.back().unwrap().throw, radial) > 0.);
                        sectors[((t / seconds).fract() * 12.) as usize] = true;
                        emitted += 1;
                    }
                }
                assert!(
                    sectors.iter().all(|x| *x) && emitted >= 22,
                    "{hz} Hz, {seconds} s: {sectors:?}, {emitted}"
                );
            }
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
