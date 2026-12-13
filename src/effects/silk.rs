use super::{Knot, MotionFrame, Point, smooth};
use crate::limits::MAX_SEGMENTS;

// 3本の糸は先端と末端を共有する。中央の糸だけ逆順にたどると、
// 連結用の偽の線分を作らずに、1回の描画で交差も合成できる。
const N: usize = MAX_SEGMENTS / 3;
const _: () = assert!(3 * N == MAX_SEGMENTS);

// 時刻をキーにした滑らかな乱数。描画ごとに乱数を引くと糸が震え、
// モニターの更新周期によっても形が変わる。
fn flutter(t: f64, seed: u32) -> f32 {
    let value = |i: i64| {
        let mut x = (i as u32).wrapping_add(seed).wrapping_mul(0x9e3779b9);
        x = (x ^ (x >> 16)).wrapping_mul(0x7feb352d);
        (x ^ (x >> 15)) as f32 * (2. / u32::MAX as f32) - 1.
    };
    let i = t.floor() as i64;
    let a = value(i);
    a + (value(i + 1) - a) * smooth((t - i as f64) as f32)
}

pub(super) fn weave(knots: &mut [Knot], motion: &MotionFrame, width: f32, lifetime: f32) {
    // 元のスプラインは先端ほど密なので、等時間で取り直してから曲がりを測る。
    let mut j = 1;
    let path: [Knot; N + 1] = std::array::from_fn(|i| {
        let u = i as f32 / N as f32;
        while knots[j].u < u {
            j += 1;
        }
        let (a, b) = (knots[j - 1], knots[j]);
        let t = (u - a.u) / (b.u - a.u);
        Knot {
            pos: a.pos.lerp(b.pos, t),
            u,
            radius: a.radius + (b.radius - a.radius) * t,
        }
    });
    let offsets: [[Point; 3]; N + 1] = std::array::from_fn(|i| {
        let k = path[i];
        let u = k.u;
        let span = 4.min(i).min(N - i);
        let ahead = path[i - span].pos;
        let behind = path[i + span].pos;
        let front = (ahead - k.pos).len();
        let back = (behind - k.pos).len();
        let travel = front + back;
        // 先端で束ね、後ろは糸が見えなくなるまで広げておく。
        let open = smooth(u / 0.16)
            * smooth((travel / motion.scale - 3.) / 20.)
            * smooth(front.min(back) / (6. * motion.scale));
        // 先端や停止後に閉じた部分では、3本とも軌跡上に重なる。
        if open == 0. {
            return [Point::default(); 3];
        }
        // 接線が消える折り返しでも法線を反転させず、連続的に弱める。
        let chord = ahead - behind;
        let normal = Point(-chord.1, chord.0) * (1. / (chord.len() + 22. * motion.scale));
        // 前後の長さが違うだけの減速を旋回に数えず、停止点を飛び越さない。
        let bow = k.pos - ahead.lerp(behind, front / travel);
        let bow_length = bow.len();
        let inertia = bow * (1. / (bow_length + 22. * motion.scale));
        // 等速では3本が同じ風になびく。外側ほど少し遅れ、曲がった時だけ
        // 張りと慣性の差が開く。帯の長さに対して一定回数の撚りを入れない。
        let born = motion.time - f64::from(u * lifetime * 0.84);
        let speed = travel / (motion.scale * lifetime * 0.84 * (2 * span).max(1) as f32 / N as f32);
        let breeze = 0.32 + 0.68 * smooth((speed - 320.) / 1450.);
        let bend = smooth(bow_length / (11. * motion.scale));
        let spread = (0.44 + 0.48 * breeze) * (1. + 0.37 * flutter(born * 3.1, 804));
        let twist = (born * 12.7 % std::f64::consts::TAU) as f32 + 1.25 * flutter(born * 3.6, 764);
        std::array::from_fn(|strand| {
            let s = strand as f32 - 1.;
            let drift = flutter((born - 0.034 * f64::from(s)) * 5.3, 321);
            let slack = flutter(
                born * (4.7 + 0.55 * f64::from(s)),
                1321 + strand as u32 * 79,
            );
            let wind = (0.65 + 2.15 * u) * drift + (0.53 + 0.61 * breeze) * slack;
            let angle = twist + std::f32::consts::TAU / 3. * s + 0.67 * slack;
            let (side, depth) = angle.sin_cos();
            let across = wind + spread * (s + bend * (side * 1.18 - s)) + 0.5 * side;
            (normal * across + inertia * (2.75 * depth + 0.68 * slack)) * (width * open)
        })
    });
    for (i, &k) in path.iter().enumerate() {
        let strand = |s: usize, weight| {
            let offset = if i == 0 || i == N {
                Point::default()
            } else {
                (offsets[i - 1][s] + offsets[i][s] * 2. + offsets[i + 1][s]) * 0.25
            };
            Knot {
                pos: k.pos + offset,
                radius: k.radius * weight,
                u: k.u,
            }
        };
        knots[i] = strand(0, 0.79);
        knots[2 * N - i] = strand(1, 1.);
        knots[2 * N + i] = strand(2, 0.68);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::{Kind, Preset},
        motion::Motion,
    };

    #[test]
    fn straight_motion_has_no_fixed_center_or_repeating_crossing() {
        let mut cfg = Preset::default();
        cfg.select(Kind::Silk);
        let mut m = Motion::default();
        let mut knots = vec![];
        let mut positions = [Vec::new(), Vec::new(), Vec::new()];
        for i in 0..=1800 {
            let t = i as f64 / 1000.;
            m.push(Point(i as f32 * 0.9, 0.), t, 1., &cfg);
            if i >= 300 && i % 60 == 0 {
                cfg.compose(&m.frame(t, &cfg), &mut knots);
                for (track, j) in positions.iter_mut().zip([N / 2, N + N / 2, 2 * N + N / 2]) {
                    track.push(knots[j].pos.1);
                }
            }
        }
        for track in positions {
            let min = track.iter().copied().fold(f32::INFINITY, f32::min);
            let max = track.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            assert!(max - min > 4.);
        }
    }

    #[test]
    fn strands_open_outside_a_turn_and_share_the_tip_and_tail() {
        let mut cfg = Preset::default();
        cfg.select(Kind::Silk);
        let mut motion = Motion::default();
        for i in 0..=300 {
            let angle = i as f32 * 0.018;
            motion.push(
                Point(angle.cos(), angle.sin()) * 120.,
                i as f64 * 0.001,
                1.,
                &cfg,
            );
        }
        let mut knots = vec![];
        let mut state = motion.frame(0.3, &cfg);
        cfg.compose(&state, &mut knots);
        assert_eq!(knots[0].pos, state.center);
        assert_eq!(knots[2 * N].pos, state.center);
        assert_eq!(knots[N].pos, knots[3 * N].pos);
        assert!(knots.iter().any(|k| k.pos.len() > 132.));
        let mut again = vec![];
        cfg.compose(&state, &mut again);
        assert_eq!(knots, again);
        // 同じ軌道をもう一周。中央の糸も含めて位置が変わる。
        state.time += f64::from(std::f32::consts::TAU / 18.);
        cfg.compose(&state, &mut again);
        for start in [0, N, 2 * N] {
            assert!((start..start + N).any(|i| (knots[i].pos - again[i].pos).len() > 4.));
        }
    }
}
