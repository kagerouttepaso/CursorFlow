pub(crate) mod arc;
pub mod comet;
pub mod marks;
mod materials;
mod silk;

use crate::{
    config::{Kind, Preset},
    limits::{DENSE_LINKS, LINKS},
    motion::{MotionFrame, Point, smooth},
};

// プリセット固有の意匠。感度や軌道の計算とは独立に切り替えられる。
#[derive(Clone, Copy, Debug)]
pub struct Style {
    pub core: [f32; 3],
    pub edge: [f32; 3],
    pub hot: [f32; 3],
    pub shadow_reduction: f32,
    pub breadth: f32,
    pub boost_width: f32,
    pub pre_glow: f32,
}

impl Default for Style {
    fn default() -> Self {
        Self::for_kind(Kind::Flow, None)
    }
}

impl Style {
    // オリジナルの緑から紫への幅を目安に、主色から色相を約1/4周ずらす。
    // 無彩色には青紫を添え、主色が暗いほど反対側を明るくする。
    fn aurora_edge([r, g, b]: [f32; 3]) -> [f32; 3] {
        let high = r.max(g).max(b);
        let delta = high - r.min(g).min(b);
        let hue = if delta < 0.035 {
            return [0.44, 0.32, 0.95];
        } else if high == r {
            (g - b) / delta
        } else if high == g {
            2. + (b - r) / delta
        } else {
            4. + (r - g) / delta
        };
        let h = (hue
            + if high == r && g - b < delta * 0.45 {
                -1.35
            } else {
                1.5
            })
        .rem_euclid(6.);
        let value = 1. - 0.16 * high;
        let saturation = 0.70 + 0.16 * delta;
        [5., 3., 1.].map(|offset| {
            let k = (h + offset) % 6.;
            value * (1. - saturation * k.min(4. - k).clamp(0., 1.))
        })
    }

    pub fn for_kind(kind: Kind, rgb: Option<[u8; 3]>) -> Self {
        let (mut core, mut edge) = match kind {
            Kind::Flow => ([0.12, 0.91, 1.], [0.015, 0.36, 0.96]),
            Kind::Silk => ([1., 0.64, 0.79], [0.78, 0.16, 0.58]),
            Kind::Aurora => ([0.20, 1., 0.74], [0.44, 0.20, 0.98]),
            Kind::Comet => ([1., 0.76, 0.30], [1., 0.23, 0.06]),
            Kind::Ink => ([0.48, 0.55, 1.], [0.07, 0.07, 0.32]),
            Kind::Wake => ([0.19, 0.92, 0.95], [0.035, 0.29, 0.64]),
            Kind::Mercury => ([0.75, 0.85, 0.97], [0.11, 0.15, 0.24]),
            Kind::Arc => ([0.68, 0.51, 1.], [0.21, 0.09, 0.93]),
        };
        let mut shadow_reduction = 0.;
        if let Some(color) = rgb {
            core = color.map(|v| v as f32 / 255.);
            let [r, g, b] = core;
            let high = r.max(g).max(b);
            let low = r.min(g).min(b);
            let range = high - low;
            // 暗い色でも黒背景に輪郭が残るよう、外側の明度を反転する。
            edge = if kind == Kind::Aurora {
                Self::aurora_edge(core)
            } else if high < 85. / 255. {
                core.map(|v| v * 0.6 + 0.40)
            } else if matches!(kind, Kind::Ink | Kind::Arc) {
                // 色相を保ったまま縁の彩度を上げる。暗色・無彩色には元の陰影を残す。
                shadow_reduction = smooth((high - 0.45) / 0.3) * smooth(range / 0.12);
                // 絵の具の縁は地色より明るくせず、放電は白い芯の周囲まで発光させる。
                let (peak, gain) = if kind == Kind::Ink {
                    (high, 1.85)
                } else {
                    (1., 2.1)
                };
                let gain = (peak / range.max(0.01)).min(gain);
                core.map(|v| {
                    let shade = v * 0.48;
                    let tint = peak - (high - v) * gain;
                    shade + shadow_reduction * (tint - shade)
                })
            } else {
                if !matches!(kind, Kind::Wake | Kind::Mercury) {
                    shadow_reduction = smooth((high - 0.8) / 0.2)
                        * smooth((low - 0.35) / 0.25)
                        * smooth(range / 0.1);
                }
                core.map(|v| v * 0.48)
            };
        }
        Self {
            core,
            edge,
            shadow_reduction,
            hot: if kind == Kind::Flow && rgb.is_none() {
                [0.82, 1., 1.]
            } else {
                core.map(|v| v * 0.35 + 0.65)
            },
            breadth: match kind {
                Kind::Flow => 1.,
                Kind::Silk => 1.,
                Kind::Aurora => 1.12,
                Kind::Comet => 2.0,
                Kind::Ink => 1.15,
                Kind::Wake | Kind::Mercury | Kind::Arc => 1.,
            },
            boost_width: match kind {
                Kind::Ink => 0.88,
                Kind::Aurora => 1.14,
                Kind::Silk => 1.32,
                Kind::Wake => 0.48,
                Kind::Mercury => 0.85,
                Kind::Arc => 1.12,
                _ => 1.55,
            },
            pre_glow: 0.36,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Knot {
    pub pos: Point,
    pub u: f32,
    pub radius: f32,
}

// 同じ運動状態から、全モニターで共有する描画データを一度だけ作る。
pub struct EffectFrame {
    pub center: Point,
    pub scale: f32,
    pub charge: f32,
    pub energy: f32,
    pub kind: Kind,
    pub detail: f32,
    pub locating: bool,
    pub opacity: f32,
    pub dim: f32,
    pub style: Style,
    pub curtain_height: f32,
    pub duration: f32,
    pub phase: f32,
    pub speeds: [f32; 2],
}

impl Preset {
    pub fn compose(&self, motion: &MotionFrame, out: &mut Vec<Knot>) -> EffectFrame {
        let energy = motion.focus;
        // 短い帯に模様を押し込まない。先端が止まりかけたときも、古い長い尾で
        // 装飾を引き延ばさないよう、直近半分の移動も見る。
        let detail = if matches!(
            self.kind,
            Kind::Flow | Kind::Wake | Kind::Mercury | Kind::Arc
        ) {
            0.
        } else {
            motion.controls.as_ref().map_or(0., |path| {
                let mut distance = 0.;
                let mut front = 0.;
                let mut tip = 0.;
                let mut prev = motion.center;
                for (i, &p) in path.iter().enumerate() {
                    let step = (p - prev).len();
                    distance += step;
                    if i < LINKS / 2 {
                        front += step;
                    }
                    if i < LINKS / 5 {
                        tip += step;
                    }
                    prev = p;
                }
                let span = distance.min(front * 2.).min(tip * 5.) / motion.scale;
                if self.kind == Kind::Comet {
                    smooth((distance / motion.scale - 20.) / 60.)
                } else {
                    smooth((span - 64.) / 80.)
                }
            })
        };
        let build = if self.trail.enabled { motion.build } else { 0. };
        let charge = energy + (1. - energy) * build * self.style.pre_glow;
        let width = self.trail.half_width
            * motion.scale
            * (1. + self.style.boost_width * charge)
            * (1. + 0.35 * energy)
            * (1. + (self.style.breadth - 1.) * detail);
        let visible = if self.trail.enabled { 1. } else { energy };
        let length = stroke(motion, width, out);
        let opacity = smooth(length / (9. * motion.scale)) * motion.light * visible;
        let mut speeds = [0.; 2];
        if !out.is_empty() {
            match self.kind {
                Kind::Silk => silk::weave(out, motion, width, self.trail.lifetime),
                Kind::Ink => ink_pressure(out, motion.scale, self.trail.lifetime),
                Kind::Wake | Kind::Mercury | Kind::Arc => {
                    speeds = materials::shape(self, motion, width, length, out);
                }
                _ => {}
            }
        }
        EffectFrame {
            center: motion.center,
            scale: motion.scale,
            charge,
            energy,
            kind: self.kind,
            detail,
            locating: motion.locating,
            opacity,
            dim: self.shake.dim,
            style: self.style,
            curtain_height: if self.kind == Kind::Aurora && !out.is_empty() {
                motion.scale * (self.trail.half_width / 10.5).sqrt() * (88. + 46. * charge)
            } else {
                0.
            },
            duration: 0.84 * self.trail.lifetime,
            phase: (motion.time * 4.8 % std::f64::consts::TAU) as f32,
            speeds,
        }
    }
}

// 速く払った部分は細く、方向が変わるところには墨を多く残す。
// 広めの時間窓で動きを測り、入力点ごとの速度のばらつきを拾わない。
fn ink_pressure(knots: &mut [Knot], scale: f32, lifetime: f32) {
    for i in 0..knots.len() {
        let a = knots[i.saturating_sub(5)];
        let b = knots[(i + 5).min(knots.len() - 1)];
        let span = (b.u - a.u) * 0.84 * lifetime;
        let chord = (b.pos - a.pos).len();
        let speed = chord / (scale * span);
        let arc = (knots[i].pos - a.pos).len() + (b.pos - knots[i].pos).len();
        let turn = 1. - chord / arc.max(0.01);
        knots[i].radius *= 1.18 - 0.67 * smooth((speed - 250.) / 2050.)
            + 0.68 * smooth(turn / 0.6) * smooth(arc / (14. * scale));
    }
}

fn stroke(motion: &MotionFrame, width: f32, out: &mut Vec<Knot>) -> f32 {
    out.clear();
    let Some(links) = &motion.controls else {
        return 0.;
    };
    let scale = motion.scale;
    // 両端を固定した二次 B スプライン。中点同士をつなぎ、隣接区間で接線を共有する。
    let mut length = 0.;
    let mut add = |pos: Point, u: f32| {
        if let Some(last) = out.last() {
            length += (pos - last.pos).len();
        }
        out.push(Knot {
            pos,
            u,
            radius: width * (1. - 0.98 * smooth(u)),
        });
    };
    add(motion.center, 0.);
    let mut start = motion.center;
    for (i, &control) in links.iter().enumerate() {
        let end = links.get(i + 1).map_or(control, |p| control.lerp(*p, 0.5));
        let parts = if i < DENSE_LINKS { 4 } else { 2 };
        for j in 1..=parts {
            let t = j as f32 / parts as f32;
            let p = start.lerp(control, t).lerp(control.lerp(end, t), t);
            add(p, (i as f32 + t) / LINKS as f32);
        }
        start = end;
    }
    if length < 0.05 * scale {
        out.clear();
        return 0.;
    }
    length
}
