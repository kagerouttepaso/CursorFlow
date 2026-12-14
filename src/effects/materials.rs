use super::{Kind, Knot, MotionFrame, Point, Preset, arc, smooth};
use crate::limits::{DENSE_LINKS, LINKS, MAX_SEGMENTS};

// 太さと残光時間にかかわらず、手元の速度は同じ時間幅で測る。
// 古い尾が速くても、いま狙っている位置をすぐに空ける。
pub(super) fn shape(
    cfg: &Preset,
    m: &MotionFrame,
    width: f32,
    length: f32,
    out: &mut Vec<Knot>,
) -> [f32; 2] {
    let path: [Knot; MAX_SEGMENTS + 1] = out.as_slice().try_into().unwrap();
    out.clear();
    let duration = 0.84 * cfg.trail.lifetime;
    // 折り返して始点に戻った場合も減速と取り違えない。
    let samples = if cfg.kind == Kind::Arc { 4 } else { 8 };
    let speed = (1..=samples)
        .fold((m.center, 0.), |(prev, d), i| {
            let p = at(&path, i as f32 * 0.008 / duration);
            (p, d + (p - prev).len())
        })
        .1
        / (samples as f32 * 0.008 * m.scale);
    match cfg.kind {
        Kind::Wake => wake(&path, out, m, width, duration),
        Kind::Mercury => {
            mercury(&path, out, m, width, duration);
            // 手元の余白に収まるところまで液柱の先端を後退させ、球面を残す。
            let gap = 1. - smooth((speed - 825.) / 750.);
            if gap > 0. {
                round_tip(out, gap, m.scale);
            }
            for k in &mut *out {
                k.radius = k.radius * 1.28 + 1.;
            }
        }
        Kind::Arc => arc::draw(&path, out, m, width, duration),
        _ => unreachable!(),
    }
    if m.focus > 0.001 && cfg.kind != Kind::Arc {
        spray(&path, out, m, width, duration, cfg.kind);
    }
    debug_assert!(out.len() <= MAX_SEGMENTS + 1);
    let average = length / (duration * m.scale);
    [speed, average]
}

#[inline]
pub(super) fn at(path: &[Knot], u: f32) -> Point {
    let u = u.clamp(0., 1.);
    // stroke は先頭の DENSE_LINKS 区間を4分割、残りを2分割する。
    // 節のちょうど上では従来どおり左の区間で補間し、丸めまで揃える。
    let link = u * LINKS as f32;
    let index = (2. * link + 2. * link.min(DENSE_LINKS as f32)) as usize;
    let i = (index + usize::from(path[index].u < u)).max(1);
    let (a, b) = (path[i - 1], path[i]);
    a.pos.lerp(b.pos, (u - a.u) / (b.u - a.u))
}

pub(super) fn hash(n: u32) -> f32 {
    let x = n.wrapping_mul(0x9e3779b9);
    let x = (x ^ (x >> 16)).wrapping_mul(0x7feb352d);
    ((x ^ (x >> 15)) >> 8) as f32 / 16777216.
}

fn flow(path: &[Knot], u: f32, duration: f32) -> Point {
    let half = 0.015 / duration;
    let a = (u - half).max(0.);
    let b = (u + half).min(1.);
    (at(path, a) - at(path, b)) * (1. / ((b - a) * duration))
}

// 水面と液柱の太さには、通過時の約72 msの道のりを使う。向きが
// 反転しても消えず、手元での小さな加減速が尾全体に伝わらない。
fn passage_speed(path: &[Knot], u: f32, duration: f32, scale: f32) -> f32 {
    let span = 0.072 / duration;
    let start = (u - span * 0.5).clamp(0., 1. - span);
    let mut p = at(path, start);
    let mut len = 0.;
    for i in 1..=4 {
        let next = at(path, start + span * (i as f32 * 0.25));
        len += (next - p).len();
        p = next;
    }
    len / (0.072 * scale)
}

// 同じ時刻に生まれた円を次のフレームでも使う。中心と半径だけを渡し、
// 左右の波頭も内側の波も、この円の連続からシェーダーで求める。
fn wake(path: &[Knot], out: &mut Vec<Knot>, m: &MotionFrame, width: f32, duration: f32) {
    let travel = (138. * duration + 6.) * m.scale * (width / (10.5 * m.scale)).sqrt();
    // 先頭は半径ゼロ。この余白に波頭の太さと光のにじみが収まる。
    let margin = width * 0.64 + 2.5 * m.scale;
    let mut prev = Knot {
        pos: m.center,
        u: 0.,
        radius: margin,
    };
    out.push(prev);
    const STEPS: usize = 48;
    const MAX_RINGS: usize = 6;
    let period = (f64::from(duration) / STEPS as f64).max(0.005);
    let clock = m.time / period;
    let phase = clock.fract();
    // 低速では波の伝播がカーソルに追いつく。同じ波源から約70 msおきの
    // 円を残し、接線を作れない部分でも通過した場所から広がり続ける。
    let stride = ((0.070 / period).round() as i64).max((STEPS / MAX_RINGS) as i64);
    let mut rings = [Knot::default(); MAX_RINGS];
    let mut count = 0;
    let mut coast = 0.;
    for i in 0..=STEPS {
        let u = (((phase + i as f64) * period) as f32 / duration).min(1.);
        if u <= prev.u {
            continue;
        }
        let pos = at(path, u);
        let speed = passage_speed(path, u, duration, m.scale);
        // 波の伝播速度と通過時の速度の比で、円から引き波に移る。
        let step = travel * (u - prev.u);
        let distance = (pos - prev.pos).len();
        let ratio = travel / (duration * m.scale * speed.max(1.));
        let slow = smooth((ratio - 0.38) / 0.44);
        if (clock.floor() as i64 - i as i64) % stride == 0 && i < STEPS && u < 1. {
            let power = slow
                * smooth((speed - 8.) / 55.)
                * smooth(u / 0.16)
                * (1. - smooth((u - 0.20) / 0.62))
                * (1. - m.focus);
            if power > 0.001 {
                rings[count] = Knot {
                    pos,
                    u: -2. - power,
                    radius: travel.min(68. * m.scale) * u + margin,
                };
                count += 1;
            }
        }
        // 停止中も既に出た波は進む。停止点に新しい輪を作らず、手元を
        // 離れた波にだけ、その間に進んだ距離をなだらかに加える。
        coast = (coast + step * (1. - smooth(speed / 150.))).min(travel * 0.22);
        let extra = coast * (1. - slow) * (1. - (-distance / (24. * m.scale)).exp());
        let growth = (step + extra).min(distance * 0.84);
        coast -= (growth - step).max(0.);
        let radius = prev.radius + growth;
        prev = Knot { pos, u, radius };
        out.push(prev);
        if u >= 1. {
            break;
        }
    }
    out.extend_from_slice(&rings[..count]);
}

// 最長の残光でもシェイク用に18粒分の空きを残す。
fn drop_period(duration: f32) -> f64 {
    (f64::from(duration) / 26.).max(0.014)
}

// 同じ時刻に引き出した液体には同じ凹凸を与える。節の周期とは
// 無関係な二つの長さで膨らみを重ね、玉の繰り返しにしない。
fn undulation(t: f64, seed: u32) -> f32 {
    let n = t.floor() as i64 as u32;
    let a = hash(n ^ seed);
    let b = hash(n.wrapping_add(1) ^ seed);
    2. * (a + (b - a) * smooth((t - t.floor()) as f32)) - 1.
}

fn mercury(path: &[Knot], out: &mut Vec<Knot>, m: &MotionFrame, width: f32, duration: f32) {
    // 低速では一本の液柱。時刻を固定した節の間だけが、伸びた距離と
    // 経過時間に応じて細くなり、ちぎれた後も同じ節が同じ滴として残る。
    let period = drop_period(duration);
    let clock = m.time / period;
    let mut prev = Knot {
        pos: m.center,
        u: 0.,
        radius: width * thickness(passage_speed(path, 0., duration, m.scale)),
    };
    let mut prev_pull = 0.;
    out.push(prev);
    for i in 0..26 {
        let age = ((clock.fract() + i as f64) * period) as f32;
        let u = age / duration;
        if u >= 1. {
            break;
        }
        let p = at(path, u);
        let speed = flow(path, u, duration).len() / m.scale;
        let pull = smooth((speed - 760.) / 1680.) * smooth((u - 0.075) / 0.32);
        let body = 0.86 - 0.49 * smooth((u - 0.06) / 0.75) + 0.10 * (1. - smooth(u / 0.26));
        // 液柱のままの節では、離れた滴の慣性と横ずれを計算しない。
        let (pos, size) = if pull == 0. {
            (p, body)
        } else {
            let tick = (clock.floor() as i64 - i as i64) as u32;
            let seed = hash(tick);
            let v = p - at(path, u + 0.012 / duration);
            let drift = 1. - (-age / 0.048).exp();
            let side = Point(-v.1, v.0) * (1. / v.len().max(1.));
            let carry = v * ((0.26 + 0.86 * seed) * drift * pull);
            let lateral = side * ((hash(tick ^ 0x9e37) - 0.5) * width * 1.9 * drift * pull);
            (
                p + carry + lateral,
                body + (0.31 + 0.65 * seed - body) * pull,
            )
        };
        let radius = width
            * size
            * (1. - smooth((u - 0.43) / 0.57))
            * thickness(passage_speed(path, u, duration, m.scale));
        let next = Knot { pos, u, radius };
        let stretch = (next.pos - prev.pos).len() / (prev.radius + next.radius).max(m.scale);
        let strain = smooth((stretch - 0.38) / 1.15);
        let tension = smooth((u - 0.09) / 0.36) * smooth((speed - 580.) / 1300.);
        let pinch = smooth((0.5 * (prev_pull + pull) + 0.58 * strain * tension - 0.10) / 1.04);
        // くびれを両側へ引き戻す。最後の細い糸が消えるころには端が球面になる。
        let retreat = smooth((pinch - 0.70) / 0.30);
        for f in [0.36, 0.64] {
            let t = prev.u + (u - prev.u) * f;
            let x = f + (if f < 0.5 { -0.35 } else { 0.35 }) * retreat;
            let pos = at(path, t).lerp(prev.pos.lerp(next.pos, x), smooth(pinch * 2.));
            let r = prev.radius + (radius - prev.radius) * f;
            out.push(Knot {
                pos,
                u: t,
                radius: r * (1. - pinch),
            });
        }
        out.push(next);
        prev = next;
        prev_pull = pull;
    }
    for k in out {
        let u = k.u;
        let fade = 1. - smooth((u - 0.22) / 0.19);
        if fade == 0. {
            break;
        }
        let born = m.time - f64::from(u * duration);
        let fluid = smooth(u / 0.056) * fade;
        if fluid > 0. {
            let bulge = 0.28 * undulation(born * 36., 329) + 0.17 * undulation(born * 61., 171);
            let v = flow(path, u, duration);
            let side = Point(-v.1, v.0) * (1. / v.len().max(m.scale));
            k.pos = k.pos + side * (k.radius * fluid * 0.21 * undulation(born * 32., 741));
            k.radius *= 1. + fluid * bulge;
        }
    }
}

fn thickness(speed: f32) -> f32 {
    0.15 + 0.85 * smooth((speed - 195.) / 740.)
}

// 半径を含めた液柱の縁が余白を抜ける位置で補間する。節ごとに
// 切り落とすと、等速でも先端が1節分ずつ跳ねてしまう。
fn round_tip(out: &mut Vec<Knot>, amount: f32, scale: f32) {
    let center = out[0].pos;
    let gap = 18. * scale * amount;
    let edge = |k: Knot| (k.pos - center).len() - k.radius * amount;
    for i in 1..out.len() {
        let (a, b) = (out[i - 1], out[i]);
        if edge(b) >= gap {
            let t = (gap - edge(a)) / (edge(b) - edge(a));
            out[i - 1] = Knot {
                pos: a.pos.lerp(b.pos, t),
                radius: a.radius + (b.radius - a.radius) * t,
                u: a.u + (b.u - a.u) * t,
            };
            out.drain(..i - 1);
            return;
        }
    }
    out.clear();
}

// シェイクの時だけ、通過点から波頭のしぶきと遠心方向の銀滴を飛ばす。
// 負の u は独立した粒。直前の節から線を引かない。
fn spray(
    path: &[Knot],
    out: &mut Vec<Knot>,
    m: &MotionFrame,
    width: f32,
    duration: f32,
    kind: Kind,
) {
    // 粒の時刻がフレームごとにずれないよう、粒数を固定する。
    let count = if kind == Kind::Wake { 16 } else { 18 };
    let period = f64::from(duration) / count as f64;
    let clock = m.time / period;
    for i in 0..count {
        let tick = (clock.floor() as i64 - i as i64) as u32;
        let u = (clock.fract() as f32 + i as f32) / count as f32;
        let v = flow(path, u, duration);
        let tangent = v * (1. / v.len().max(1.));
        let side = Point(-tangent.1, tangent.0) * if tick.is_multiple_of(2) { 1. } else { -1. };
        let seed = hash(tick ^ 782);
        let release = smooth(u / 0.21) * (1. - smooth((u - 0.55) / 0.45)) * m.focus;
        let size = if kind == Kind::Mercury {
            0.15 + 0.28 * seed
        } else {
            0.22 + 0.27 * seed
        };
        let spread = if kind == Kind::Mercury { 2.95 } else { 4.1 };
        let drift = 1. - (-u * 3.).exp();
        let pos = at(path, u)
            + (tangent * (1.2 * hash(tick ^ 321)) + side * (spread * (0.46 + seed)))
                * (drift * width);
        out.push(Knot {
            pos,
            u: -0.001 - u,
            radius: width * size * release,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motion::Motion;

    #[test]
    fn slow_ripples_expand_from_the_same_passage_point() {
        let mut cfg = Preset::default();
        cfg.select(Kind::Wake);
        cfg.trail.lifetime = 0.5;
        let mut m = Motion::default();
        let mut knots = vec![];
        for i in 0..=500 {
            m.push(Point(i as f32 * 0.16, 0.), i as f64 * 0.001, 1., &cfg);
        }
        cfg.compose(&m.frame(0.5, &cfg), &mut knots);
        // 0.35秒付近で発生した波は、手を止めても元の場所から広がる。
        let ring = knots.iter().filter(|k| k.u < -2.).nth(1).copied().unwrap();
        cfg.compose(&m.frame(0.56, &cfg), &mut knots);
        assert!(
            knots
                .iter()
                .any(|k| k.u < -2. && (k.pos - ring.pos).len() < 1. && k.radius > ring.radius + 7.)
        );
    }

    #[test]
    fn wake_has_a_continuous_envelope_and_keeps_spreading_after_release() {
        let mut cfg = Preset::default();
        cfg.select(Kind::Wake);
        cfg.trail.lifetime = 0.5;
        let mut m = Motion::default();
        for i in 0..=500 {
            m.push(Point(i as f32 * 1.5, 0.), i as f64 * 0.001, 1., &cfg);
        }
        let mut knots = vec![];
        cfg.compose(&m.frame(0.5, &cfg), &mut knots);
        assert!(knots.iter().all(|k| k.u >= 0.));
        assert!(knots.windows(2).all(|p| {
            let dr = p[1].radius - p[0].radius;
            dr > 0. && dr < (p[1].pos - p[0].pos).len()
        }));
        // 同じ通過点の波を、時間を進めて比較する。
        let fixed = |points: &[Knot]| {
            points
                .iter()
                .min_by(|a, b| (a.pos.0 - 500.).abs().total_cmp(&(b.pos.0 - 500.).abs()))
                .unwrap()
                .radius
        };
        let radius = fixed(&knots);
        cfg.compose(&m.frame(0.605, &cfg), &mut knots);
        assert!(fixed(&knots) > radius + 4.);
    }

    #[test]
    fn attached_metal_varies_in_width() {
        let mut cfg = Preset::default();
        cfg.select(Kind::Mercury);
        cfg.trail.lifetime = 0.5;
        let mut m = Motion::default();
        for i in 0..=500 {
            m.push(Point(i as f32 * 1.5, 0.), i as f64 * 0.001, 1., &cfg);
        }
        let mut knots = vec![];
        cfg.compose(&m.frame(0.5, &cfg), &mut knots);
        let neck: Vec<_> = knots.iter().filter(|k| k.u > 0.055 && k.u < 0.22).collect();
        assert!(neck.iter().all(|k| k.radius > 4.));
        assert!(neck.windows(2).any(|p| p[1].radius > p[0].radius + 0.3));
        assert!(neck.windows(2).any(|p| p[1].radius < p[0].radius - 0.3));
    }

    #[test]
    fn spray_and_drops_fit_the_shader_for_all_lifetimes() {
        let mut cfg = Preset::default();
        let mut motion = Motion::default();
        for i in 0..=500 {
            motion.push(Point(i as f32 * 2., 0.), i as f64 * 0.001, 1., &cfg);
        }
        let mut m = motion.frame(0.5, &cfg);
        let mut knots = vec![];
        for kind in [Kind::Wake, Kind::Mercury] {
            cfg.select(kind);
            for ms in 120..=500 {
                cfg.trail.lifetime = ms as f32 / 1000.;
                m.focus = 1.;
                m.time = 0.504 + ms as f64 * 0.0001;
                cfg.compose(&m, &mut knots);
                assert!(knots.len() <= MAX_SEGMENTS + 1);
                assert!(knots.iter().any(|k| k.u < 0. && k.u > -2.));
                assert!(
                    knots
                        .iter()
                        .all(|k| k.pos.len().is_finite() && k.radius >= 0.)
                );
            }
        }
    }
}
