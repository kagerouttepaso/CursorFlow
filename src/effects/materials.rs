use super::{Kind, Knot, MotionFrame, Point, Preset, smooth};
use crate::limits::MAX_SEGMENTS;

// 3種類とも先端と平滑化した履歴は既存の軌跡と共有する。
// 以降はこのフレームだけの形を作る。画面数や再描画の回数では進めない。
pub(super) fn shape(cfg: &Preset, motion: &MotionFrame, width: f32, out: &mut Vec<Knot>) {
    let path: [Knot; MAX_SEGMENTS + 1] = std::array::from_fn(|i| out[i]);
    out.clear();
    let duration = 0.84 * cfg.trail.lifetime;
    match cfg.kind {
        Kind::Wake => wake(&path, out, motion, width, duration),
        Kind::Mercury => mercury(&path, out, motion, width, duration),
        Kind::Arc => arc(&path, out, motion, width),
        _ => unreachable!(),
    }
}

// 元のスプラインは先端だけ分割数が多い。時刻から両側の節を探す。
fn at(path: &[Knot], u: f32) -> Point {
    let u = u.clamp(0., 1.);
    let i = path.partition_point(|k| k.u < u).max(1);
    let (a, b) = (path[i - 1], path[i]);
    a.pos.lerp(b.pos, (u - a.u) / (b.u - a.u))
}

fn hash(n: u32) -> f32 {
    let x = n.wrapping_mul(0x9e3779b9);
    let x = (x ^ (x >> 16)).wrapping_mul(0x7feb352d);
    ((x ^ (x >> 15)) >> 8) as f32 / 16777216.
}

fn wake(path: &[Knot], out: &mut Vec<Knot>, m: &MotionFrame, width: f32, duration: f32) {
    // 水面の波は通過からの時間で広がる。外周の反射光まで含めた半径を
    // 描画範囲にも使い、モニターの境界で波だけが消えないようにする。
    let margin = width * 0.62 + 3. * m.scale;
    let travel = (156. * duration + 7.) * m.scale * (width / (10.5 * m.scale)).sqrt();
    for i in 0..=56 {
        let u = i as f32 / 56.;
        out.push(Knot {
            pos: at(path, u),
            u,
            radius: margin + travel * u,
        });
    }
}

fn mercury(path: &[Knot], out: &mut Vec<Knot>, m: &MotionFrame, width: f32, duration: f32) {
    // 液滴の発生時刻を固定する。飛び出した滴は発生時の接線に沿って
    // 減速しながら進み、後から来た滴と重なればシェーダーで再びつながる。
    let period = 0.014;
    let clock = m.time / period;
    out.push(Knot {
        pos: m.center,
        u: 0.,
        radius: width * 1.66,
    });
    for i in 0..32 {
        let age = ((clock.fract() + i as f64) * period) as f32;
        let u = age / duration;
        if u >= 1. {
            break;
        }
        let tick = (clock.floor() as i64 - i as i64) as u32;
        let seed = hash(tick);
        let p = at(path, u);
        let v = p - at(path, u + 0.012 / duration);
        let speed = v.len() / (m.scale * 0.012);
        let pull = smooth((speed - 510.) / 2050.) * smooth(u / 0.28);
        let drift = 1. - (-age / 0.048).exp();
        let side = Point(-v.1, v.0) * (1. / v.len().max(1.));
        let carry = v * ((0.26 + 0.86 * seed) * drift * pull);
        let lateral = side * ((hash(tick ^ 0x9e37) - 0.5) * width * 1.9 * drift * pull);
        let size = (0.86 + pull * (0.65 * seed - 0.55)) * (1. - smooth((u - 0.37) / 0.63));
        let radius = width * size * 1.60;
        out.push(Knot {
            pos: p + carry + lateral,
            u,
            radius: radius.max(0.015),
        });
    }
}

// 同じ放電路を短時間保ち、次の経路へ移る。画面の更新ごとには振り直さない。
fn noise(t: f64, seed: u32) -> f32 {
    let n = (t.floor() as i64) as u32;
    let a = hash(n ^ seed);
    let b = hash(n.wrapping_add(1) ^ seed);
    2. * (a + (b - a) * smooth((t.fract() as f32 - 0.44) / 0.56)) - 1.
}

const MAIN: usize = 48;
const FORKS: usize = 4;
const STEPS: usize = 5;
const _: () = assert!(MAIN + 2 * FORKS * (STEPS + 1) <= MAX_SEGMENTS);

fn arc(path: &[Knot], out: &mut Vec<Knot>, m: &MotionFrame, width: f32) {
    let clock = m.time * 16.;
    let main: [Knot; MAIN + 1] = std::array::from_fn(|i| {
        let u = i as f32 / MAIN as f32;
        let p = at(path, u);
        let tangent = at(path, u - 0.045) - at(path, u + 0.045);
        let len = tangent.len();
        let normal = Point(-tangent.1, tangent.0) * (1. / (len + 8. * m.scale));
        let seed = i as u32;
        let jag = noise(clock, seed + 92) * 0.72 + noise(clock * 0.56, seed / 3 + 471) * 0.93;
        let stretch = smooth(len / (48. * m.scale));
        let amp = width * (0.35 + 1.18 * stretch) * smooth(u / 0.08) * (1. - 0.68 * u);
        Knot {
            pos: p + normal * (jag * amp),
            u,
            radius: width * (1. - 0.77 * u),
        }
    });
    // 長い道のりを経て古い軌跡に近づいた時だけ、隙間を電弧で橋渡しする。
    let mut length = [0.; MAIN + 1];
    for j in 1..=MAIN {
        length[j] = length[j - 1] + (main[j].pos - main[j - 1].pos).len();
    }
    let mut bridge = None;
    let mut best = 0.;
    for i in 2..=14 {
        for j in i + 13..=MAIN - 5 {
            let travel = length[j] - length[i];
            if travel < 125. * m.scale {
                continue;
            }
            let gap = (main[j].pos - main[i].pos).len();
            if travel < 3.4 * gap {
                continue;
            }
            let score =
                smooth((gap / m.scale - 12.) / 16.) * (1. - smooth((gap / m.scale - 48.) / 74.));
            if score > best {
                best = score;
                bridge = Some((i, j));
            }
        }
    }
    let roots = [bridge.map_or(6, |p| p.0), 16, 26, 35];
    for (i, &k) in main.iter().enumerate() {
        out.push(k);
        let Some(branch) = roots.iter().position(|&j| j == i) else {
            continue;
        };
        let delta = main[i + 2].pos - main[i - 2].pos;
        let tangent = delta * (1. / delta.len().max(0.01));
        let side = Point(-tangent.1, tangent.0) * if branch % 2 == 0 { 1. } else { -1. };
        let seed = branch as u32 * 131;
        let target = if branch == 0 {
            bridge.map(|(_, j)| main[j].pos)
        } else {
            None
        };
        let strength = target.map_or_else(
            || smooth(delta.len() / (25. * m.scale)) * (0.84 + 0.34 * noise(clock * 0.7, seed + 5)),
            |_| best,
        );
        if strength < 0.03 {
            continue;
        }
        let direction = target.map_or_else(
            || {
                let reach = (width * 3.7 + delta.len().min(width * 6.) * 0.40) * strength;
                (tangent * (0.54 + 0.64 * noise(clock, seed + 91)) + side) * reach
            },
            |p| p - k.pos,
        );
        let normal = Point(-direction.1, direction.0) * (1. / direction.len().max(1.));
        let fork: [Knot; STEPS + 1] = std::array::from_fn(|j| {
            let t = j as f32 / STEPS as f32;
            let shake = if j == 0 || j == STEPS {
                0.
            } else {
                noise(clock, seed + 27 + j as u32) * 0.19
            };
            let taper = if target.is_some() {
                0.76
            } else {
                1. - 0.76 * t
            };
            Knot {
                pos: k.pos + direction * t + normal * (shake * direction.len()),
                u: k.u,
                radius: width * 0.76 * strength * taper,
            }
        });
        // 同じ枝を往復し、根元から本線を続ける。画素は最大輝度で一度だけ描く。
        out.extend_from_slice(&fork[1..=2]);
        if target.is_none() && strength > 0.5 {
            let twig = fork[2].pos
                + direction * 0.23
                + normal * (direction.len() * noise(clock, seed + 17) * 0.45);
            out.push(Knot {
                pos: twig,
                u: k.u,
                radius: width * 0.09,
            });
            out.push(fork[2]);
        }
        out.extend_from_slice(&fork[3..]);
        out.extend(fork[1..STEPS].iter().rev().copied());
        out.push(k);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motion::Motion;
    #[test]
    fn discharge_can_jump_to_a_previous_pass_without_drawing_a_return_line() {
        let mut cfg = Preset::default();
        cfg.select(Kind::Arc);
        cfg.trail.lifetime = 0.5;
        let mut m = Motion::default();
        // 直線を折り返し、過去の軌跡から少し離れて逆向きに戻る。
        for i in 0..=500 {
            let x = 3. * (300 - (300_i32 - i).abs()) as f32;
            let y = if i > 300 { 45. } else { 0. };
            m.push(Point(x, y), i as f64 * 0.001, 1., &cfg);
        }
        let mut knots = vec![];
        cfg.compose(&m.frame(0.5, &cfg), &mut knots);
        assert!(knots.len() <= MAX_SEGMENTS + 1);
        // 枝の先が、異なる時刻の本線上の節と一致する。
        assert!(knots.iter().any(|a| {
            knots
                .iter()
                .any(|b| b.u > a.u + 0.2 && (a.pos - b.pos).len() < 0.001)
        }));
    }
}
