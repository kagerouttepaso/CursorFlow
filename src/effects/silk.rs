use super::{Knot, MotionFrame, Point, smooth};
use crate::limits::MAX_SEGMENTS;

// 3本の糸は先端と末端を共有する。中央の糸だけ逆順にたどると、
// 連結用の偽の線分を作らずに、1回の描画で交差も合成できる。
const N: usize = MAX_SEGMENTS / 3;
const _: () = assert!(3 * N == MAX_SEGMENTS);

pub(super) fn weave(knots: &mut [Knot], motion: &MotionFrame, width: f32) {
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
    let phase = (motion.time * 5.4 % std::f64::consts::TAU) as f32;
    let offsets: [Point; N + 1] = std::array::from_fn(|i| {
        let k = path[i];
        let u = k.u;
        let span = 4.min(i).min(N - i);
        let ahead = path[i - span].pos;
        let behind = path[i + span].pos;
        let chord = ahead - behind;
        // 直進ではより合い、旋回では方向転換前の運動が残って外へ膨らむ。
        // 接線が消える折り返しでも法線を反転させず、連続的に弱める。
        let normal = Point(-chord.1, chord.0) * (1. / (chord.len() + 22. * motion.scale));
        // 前後の長さが違うだけの減速を旋回に数えず、停止点を飛び越さない。
        let front = (ahead - k.pos).len();
        let back = (behind - k.pos).len();
        let travel = front + back;
        let bow = k.pos - ahead.lerp(behind, front / travel.max(0.001));
        let inertia = bow * (1. / (bow.len() + 22. * motion.scale));
        let open = smooth(u / 0.22)
            * (1. - smooth((u - 0.48) / 0.52))
            * smooth((travel / motion.scale - 6.) / 26.)
            * smooth(front.min(back) / (6. * motion.scale));
        let swing = (u * 9.2 - 0.85 * (phase - u * 3.).sin()).sin();
        (normal * (1.65 * swing) + inertia * 2.9) * (width * open)
    });
    for (i, &k) in path.iter().enumerate() {
        let offset = if i == 0 || i == N {
            Point::default()
        } else {
            (offsets[i - 1] + offsets[i] * 2. + offsets[i + 1]) * 0.25
        };
        let strand = |pos, weight| Knot {
            pos,
            radius: k.radius * weight,
            u: k.u,
        };
        knots[i] = strand(k.pos + offset, 0.79);
        knots[2 * N - i] = strand(k.pos, 1.);
        knots[2 * N + i] = strand(k.pos - offset * 0.78, 0.68);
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
        let state = motion.frame(0.3, &cfg);
        cfg.compose(&state, &mut knots);
        assert_eq!(knots[0].pos, state.center);
        assert_eq!(knots[2 * N].pos, state.center);
        assert_eq!(knots[N].pos, knots[3 * N].pos);
        assert!((1..N).any(|i| knots[i].pos.len() > knots[2 * N - i].pos.len() + 12.));
    }
}
