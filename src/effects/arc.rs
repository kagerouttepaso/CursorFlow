use super::{
    Knot, MotionFrame, Point,
    materials::{at, hash},
    smooth,
};
use crate::limits::MAX_SEGMENTS;

// 直前の放電が消える前に次が走った場合だけ、二つの放電路が同居する。
#[derive(Default, Clone, Copy)]
struct Strike {
    source: Point,
    target: Point,
    born: f64,
    seed: u32,
}

#[derive(Default, Clone, Copy)]
pub(crate) struct Field {
    anchor: Option<Point>,
    last: Point,
    time: f64,
    travel: f32,
    started: f64,
    strikes: [Strike; 2],
}

impl Field {
    pub(crate) fn clear(&mut self) {
        if self.anchor.is_some() {
            *self = Self::default();
        }
    }

    pub(crate) fn push(&mut self, p: Point, t: f64, scale: f32) {
        if self.anchor.is_none() || t - self.time > 0.095 {
            self.anchor = Some(p);
            self.started = t;
            self.travel = 0.;
        } else {
            self.travel += (p - self.last).len() / scale;
        }
        self.time = t;
        self.last = p;
        let dt = (t - self.started) as f32;
        if dt <= 0.046 {
            return;
        }
        let source = self.anchor.unwrap();
        let gap = (p - source).len() / scale;
        if gap <= 20. {
            return;
        }
        let speed = self.travel / dt;
        let seed = self.strikes[0].seed.wrapping_add(1);
        let distance = 44. + hash(seed ^ 137) * 42. + smooth(speed / 3200.) * 116.;
        // 方向転換でも電位差を解放する。円周をなぞらず、弧を横切る弦になる。
        let bent = self.travel > gap * 1.3 && self.travel > 74.;
        if gap > distance || bent || (dt > 0.135 && gap > 34.) {
            self.strikes[1] = self.strikes[0];
            // 曲がっている時は一つ前の帯電点へも飛び移れる。折れ線のように
            // 直前の放電の終端と次の始点が常につながることを避ける。
            let old = self.strikes[1];
            let jump = (p - old.source).len() / scale;
            let source = if old.seed != 0
                && t - old.born < 0.19
                && jump > gap * 0.8
                && jump < gap * 1.72
                && jump < 460.
            {
                old.source
            } else {
                source
            };
            self.strikes[0] = Strike {
                source,
                target: p,
                born: t,
                seed,
            };
            self.anchor = Some(p);
            self.started = t;
            self.travel = 0.;
        }
    }
}

// 中点をずらして分割。太い幹の屈曲に細かな割れ目が重なる。
// 発生後は始点、終点、乱数の種を固定し、手が先へ進んでも放電路は動かさない。
fn split(line: &mut [Point], seed: u32, scale: f32) {
    if line.len() < 3 {
        return;
    }
    let n = line.len() - 1;
    let v = line[n] - line[0];
    let len = v.len();
    let across = Point(-v.1, v.0) * (1. / len.max(0.001));
    let mid = n / 2;
    let off = (hash(seed ^ 0x56a4) - 0.5) * len.min(206. * scale) * 0.44;
    line[mid] = line[0].lerp(line[n], 0.38 + 0.24 * hash(seed)) + across * off;
    split(
        &mut line[..=mid],
        seed.wrapping_mul(2).wrapping_add(1),
        scale,
    );
    split(
        &mut line[mid..],
        seed.wrapping_mul(2).wrapping_add(2),
        scale,
    );
}

fn channel<const N: usize>(a: Point, b: Point, seed: u32, scale: f32) -> [Point; N] {
    let mut points = [a; N];
    points[N - 1] = b;
    split(&mut points, seed, scale);
    points
}

fn append(out: &mut Vec<Knot>, line: &[Point], glow: f32, radius: f32, tip: f32) {
    if glow <= 0.001 {
        return;
    }
    for (i, &pos) in line.iter().enumerate() {
        let u = i as f32 / (line.len() - 1) as f32;
        out.push(Knot {
            pos,
            u: if i == 0 { -glow } else { glow },
            radius: radius * (1. + (tip - 1.) * u),
        });
    }
}

fn bolt(s: Strike, m: &MotionFrame, width: f32, duration: f32, out: &mut Vec<Knot>) {
    let age = (m.time - s.born) as f32;
    let gap = (s.source - s.target).len() / m.scale;
    let life = duration.min(0.24) * (0.72 + 0.26 * hash(s.seed));
    if s.seed == 0 || gap < 1. || age >= life || age < 0. {
        return;
    }
    let seed = s.seed.wrapping_mul(15731);
    let intensity = smooth((gap - 8.) / 103.);
    // 一度光った通り道に、短い戻り放電が走る。
    let flash = (-age / 0.032).exp() + 0.62 * smooth(1. - (age - 0.049).abs() / 0.019);
    let power = (0.42 + 0.86 * flash) * (1. - smooth(age / life)) * (0.55 + 0.45 * intensity);
    if power < 0.006 {
        return;
    }
    let line = channel::<25>(s.target, s.source, seed, m.scale);
    let r = width * (0.70 + 0.7 * flash + 0.5 * m.focus);
    append(out, &line, power, r, 0.64);
    // 不規則な位置から非対称に分岐させる。等間隔で左右に枝を並べない。
    if gap > 76. {
        let i = 6 + (hash(seed ^ 451) * 10.) as usize;
        let delta = s.source - s.target;
        let perp = Point(-delta.1, delta.0) * if hash(seed ^ 519) < 0.5 { 1. } else { -1. };
        let branch = channel::<9>(
            line[i],
            line[i] + delta * 0.23 + perp * (0.16 + 0.16 * hash(seed ^ 834)),
            seed ^ 634,
            m.scale,
        );
        append(out, &branch, power * 0.67, r * 0.54, 0.09);
        if intensity > 0.80 && (hash(seed ^ 729) > 0.44 || m.focus > 0.15) {
            let spur = channel::<5>(
                branch[3],
                branch[3] + perp * 0.14 - delta * 0.07,
                seed ^ 951,
                m.scale,
            );
            append(out, &spur, power * 0.52, r * 0.30, 0.10);
        }
    }
}

pub(super) fn draw(path: &[Knot], out: &mut Vec<Knot>, m: &MotionFrame, width: f32, duration: f32) {
    let field = m.discharge;
    if let Some(anchor) = field.anchor {
        for s in field.strikes {
            bolt(s, m, width, duration, out);
        }
        // 放電の合間は、先端に次の放電路の芽だけを短く見せる。
        let v = anchor - m.center;
        let gap = v.len() / m.scale;
        if gap > 1. {
            let seed = field.strikes[0].seed;
            let tip = m.center + v * (0.47_f32.min(84. / gap));
            let leader = channel::<9>(m.center, tip, seed ^ 55, m.scale);
            append(
                out,
                &leader,
                (0.21 + 0.72 * smooth(gap / 114.))
                    * (1. - smooth((m.time - field.time) as f32 / 0.045)),
                width * 0.85,
                0.04,
            );
        }
    } else {
        // 見本カードなど入力イベントを持たない描画でも同じ放電路を使う。
        bolt(
            Strike {
                source: at(path, 0.87),
                target: m.center,
                born: m.time - 0.005,
                seed: 34,
            },
            m,
            width,
            duration,
            out,
        );
    }
    debug_assert!(out.len() <= MAX_SEGMENTS + 1);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::{Kind, Preset},
        motion::Motion,
    };

    #[test]
    fn a_strike_cuts_across_a_turn_and_does_not_follow_the_next_input() {
        let mut cfg = Preset::default();
        cfg.select(Kind::Arc);
        let mut m = Motion::default();
        m.push(Point(0., 0.), 0., 1., &cfg);
        m.push(Point(90., 0.), 0.035, 1., &cfg);
        m.push(Point(90., 88.), 0.07, 1., &cfg);
        let mut a = vec![];
        cfg.compose(&m.frame(0.07, &cfg), &mut a);
        assert!(a.len() >= 25);
        assert_eq!(a[0].pos, Point(90., 88.));
        assert_eq!(a[24].pos, Point(0., 0.));
        assert!(a[..25].iter().any(|k| k.pos.1 > 12. && k.pos.0 < 78.));
        m.push(Point(122., 115.), 0.086, 1., &cfg);
        let mut b = vec![];
        cfg.compose(&m.frame(0.086, &cfg), &mut b);
        assert_eq!(a[0].pos, b[0].pos);
        assert!(a[..25].iter().zip(&b).all(|(x, y)| x.pos == y.pos));
        assert_ne!(a[1].u, b[1].u);
    }
}
