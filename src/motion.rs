use crate::config::{Preset, ShakeConfig, TrailConfig};
use crate::limits::LINKS;
#[cfg(test)]
mod tests;
use std::{
    collections::VecDeque,
    ops::{Add, Mul, Sub},
};

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Point(pub f32, pub f32);
impl Add for Point {
    type Output = Self;
    fn add(self, b: Self) -> Self {
        Self(self.0 + b.0, self.1 + b.1)
    }
}
impl Sub for Point {
    type Output = Self;
    fn sub(self, b: Self) -> Self {
        Self(self.0 - b.0, self.1 - b.1)
    }
}
impl Mul<f32> for Point {
    type Output = Self;
    fn mul(self, k: f32) -> Self {
        Self(self.0 * k, self.1 * k)
    }
}
impl Point {
    fn dot(self, b: Self) -> f32 {
        self.0 * b.0 + self.1 * b.1
    }
    pub fn len(self) -> f32 {
        self.dot(self).sqrt()
    }
    pub fn lerp(self, b: Self, k: f32) -> Self {
        self + (b - self) * k
    }
}

#[derive(Clone, Copy)]
struct Sample {
    p: Point,
    t: f64,
}

// 目標を二段の一次遅れで追う。入力と描画の周期が違っても、発動・減速の両方で
// 明るさの変化率がいきなり切り替わらないよう、二段の状態を入力時刻で引き継ぐ。
#[derive(Default)]
struct Envelope {
    drive: f32,
    level: f32,
    target: f32,
    at: f64,
}
impl Envelope {
    fn state(&self, now: f64, cfg: &ShakeConfig) -> (f32, f32) {
        let dt = (now - self.at).max(0.) as f32;
        if dt >= cfg.release {
            return (0., 0.);
        }
        let t = dt / cfg.attack;
        let decay = (-t).exp();
        let offset = self.drive - self.target;
        let drive = self.target + offset * decay;
        let level = self.target + (self.level - self.target + offset * t) * decay;
        // 最後の入力で発動しても立ち上がれるように、余韻は入力が途切れてからかける。
        let fade = 1. - smooth((dt - 0.016) / (cfg.release - 0.016));
        (drive * fade, level * fade)
    }

    fn value(&self, now: f64, cfg: &ShakeConfig) -> f32 {
        self.state(now, cfg).1
    }

    fn drive(&mut self, target: f32, now: f64, cfg: &ShakeConfig) {
        if target > 0. {
            (self.drive, self.level) = self.state(now, cfg);
            self.target = target;
            self.at = now;
        }
    }
}

#[derive(Default)]
struct Shake {
    path: VecDeque<ShakeSample>,
    bounds: VecDeque<Bounds>,
    build: Envelope,
    focus: Envelope,
    evaluated_at: f64,
    triggered: Meter,
}

// 振り幅の計算用に連続する入力を最大32点ずつまとめる。
struct Bounds {
    low: Point,
    high: Point,
    count: usize,
}
impl Bounds {
    fn new(p: Point) -> Self {
        Self {
            low: p,
            high: p,
            count: 1,
        }
    }
    fn extend(&mut self, low: Point, high: Point) {
        self.low.0 = self.low.0.min(low.0);
        self.low.1 = self.low.1.min(low.1);
        self.high.0 = self.high.0.max(high.0);
        self.high.1 = self.high.1.max(high.1);
    }
}

struct ShakeSample {
    p: Point,
    t: f64,
    // 次の入力までの距離。最新の点にはまだ次の点がない。
    step: f32,
}

pub fn smooth(x: f32) -> f32 {
    let x = x.clamp(0., 1.);
    x * x * (3. - 2. * x)
}

impl Shake {
    // 0.25 秒の三角窓。折り返しの前後をならしつつ、判定用の全履歴より早く加減速を拾う。
    const HALF_WINDOW: f32 = 0.125;

    fn span(&self, begin: usize) -> f32 {
        // 判定窓の始点を含む区間だけは、すでに失効した極値を使わないよう測り直す。
        // 設定画面のメーターは最新の入力より後の時刻でも照会される。
        let mut groups = self.bounds.iter();
        let mut end = 0;
        while end <= begin {
            end += groups.next().unwrap().count;
        }
        let mut total = Bounds::new(self.path[begin].p);
        for s in self.path.range(begin + 1..end) {
            total.extend(s.p, s.p);
        }
        for group in groups {
            total.extend(group.low, group.high);
        }
        let d = total.high - total.low;
        d.0.max(d.1)
    }

    fn measure(&self, now: f64, cfg: &ShakeConfig, min_recent: f32) -> Option<Meter> {
        let start = now - f64::from(cfg.window);
        let head = self.path.back().filter(|s| s.t >= start)?;

        let begin = if self.path[0].t >= start {
            0
        } else {
            self.path.partition_point(|s| s.t < start)
        };
        // 通常の移動では直近90msの条件だけで判定を終えられる。メーターは常に全区間を測る。
        let recent = self.path.partition_point(|s| s.t < now - 0.09).max(begin);
        let mut meter = Meter {
            recent: self.path.range(recent..).rev().fold(0., |a, s| a + s.step),
            ..Meter::default()
        };
        if meter.recent / cfg.threshold < min_recent {
            return None;
        }
        // 丸め誤差で発動時刻を変えないよう、距離は最新の区間から順番に足す。
        meter.distance = self
            .path
            .range(begin..recent)
            .rev()
            .fold(meter.recent, |a, s| a + s.step);
        let pace_start = now - f64::from(2. * Self::HALF_WINDOW);
        meter.pace = self
            .path
            .range(begin..)
            .rev()
            .take_while(|s| s.t >= pace_start)
            .fold(0., |a, s| {
                let age = (now - s.t) as f32 / Self::HALF_WINDOW;
                a + s.step * (1. - (age - 1.).abs()).max(0.)
            });
        meter.span = self.span(begin);
        meter.displacement = (head.p - self.path[begin].p).len();
        Some(meter)
    }

    fn push(&mut self, delta: Point, now: f64, cfg: &ShakeConfig) {
        let start = now - f64::from(cfg.window);
        while self.path.front().is_some_and(|s| s.t < start) {
            self.path.pop_front();
            let first = self.bounds.front_mut().unwrap();
            first.count -= 1;
            if first.count == 0 {
                self.bounds.pop_front();
            }
        }
        let p = self.path.back_mut().map_or(Point::default(), |s| {
            let p = s.p + delta;
            s.step = (p - s.p).len();
            p
        });
        if let Some(group) = self.bounds.back_mut()
            && group.count < 32
        {
            group.extend(p, p);
            group.count += 1;
        } else {
            self.bounds.push_back(Bounds::new(p));
        }
        self.path.push_back(ShakeSample {
            p,
            t: now,
            step: 0.,
        });
        let dt = (now - self.evaluated_at) as f32;
        if dt < 0.002 {
            return;
        }
        self.evaluated_at = now;
        let Some(m) = self.measure(now, cfg, 0.14) else {
            return;
        };
        let effort = m.distance / cfg.threshold;
        if m.span < cfg.min_span || m.distance < cfg.min_ratio * m.displacement {
            return;
        }
        // 大きく往復し始めたら帯だけに光を乗せる。位置表示には設定どおりの運動量が必要。
        self.build.drive(smooth((effort - 0.40) / 0.60), now, cfg);
        if effort >= 1. {
            // 画面の更新周期の隙間にしきい値を越えても、発動時の距離と振り幅を対で渡す。
            if now - self.focus.at >= f64::from(cfg.release) || m.distance > self.triggered.distance
            {
                self.triggered = Meter {
                    locating: true,
                    ..m
                };
            }
            // しきい値を越えた直後は控えめに。発動中は直近の平均速度が
            // 必要な速度をどれだけ上回るかに応じて、強くも弱くもする。
            let force = smooth((effort - 1.) / 0.14);
            let speed_ratio = m.pace * cfg.window / (cfg.threshold * Self::HALF_WINDOW);
            let pace = smooth((speed_ratio - 1.) / 0.28);
            self.focus
                .drive(0.10 + 0.90 * force * (0.15 + 0.85 * pace), now, cfg);
        }
    }
}

#[derive(Default, Clone, Copy)]
pub struct Meter {
    pub locating: bool,
    pub distance: f32,
    pub span: f32,
    recent: f32,
    pace: f32,
    displacement: f32,
}

// 先頭を 1 ms 刻みで駆動し、後続は一度滑らかにした同じ軌道を時間差で伝える。
// 追従のたびに平均すると、円を描いたとき後方ほど半径が縮む。
const STEP: f64 = 0.001;
const HISTORY: usize = 512;

#[derive(Clone)]
struct Ribbon {
    time: f64,
    drive: Point,
    history: [Point; HISTORY],
    index: usize,
    scale: f32,
    light: f32,
}

impl Ribbon {
    fn spacing(cfg: &TrailConfig) -> f32 {
        0.84 * cfg.lifetime / (LINKS as f32 * STEP as f32)
    }

    fn new(head: Sample, scale: f32) -> Self {
        Self {
            time: head.t,
            drive: head.p,
            history: [head.p; HISTORY],
            index: 0,
            scale,
            light: 1.,
        }
    }

    fn light_at(&self, elapsed: f64, cfg: &TrailConfig) -> f32 {
        self.light * (1. - smooth((elapsed as f32 / cfg.lifetime - 0.08) / 0.92))
    }

    fn advance(&mut self, from: Sample, to: Sample, cfg: &TrailConfig) {
        let drive_gain = 1. / (1. + 9. * cfg.smoothing * cfg.smoothing);
        let follow = Self::spacing(cfg).recip();
        let span = (to.t - from.t).clamp(1e-9, 0.016);
        while self.time + STEP <= to.t + 1e-10 {
            self.time += STEP;
            let u = (1. - (to.t - self.time) / span).clamp(0., 1.) as f32;
            let target = from.p.lerp(to.p, u);
            let next = self.history[self.index].lerp(self.drive, follow);
            self.index = (self.index + 1) % HISTORY;
            self.history[self.index] = next;
            self.drive = self.drive.lerp(target, drive_gain);
        }
    }

    fn at_delay(&self, delay: f32) -> Point {
        // 遅延は非負で履歴の範囲内。補間の小数部にも添字の整数変換を使う。
        let whole = delay as i32;
        let j = (self.index + HISTORY - whole as usize) % HISTORY;
        self.history[j].lerp(
            self.history[(j + HISTORY - 1) % HISTORY],
            delay - whole as f32,
        )
    }

    // 前後の速度を広い時間幅で比べ、急な折り返しにだけ丸みを残す。
    // 角ごとの切り替えを避けるため、曲がり具合も同じ区間で平均する。
    fn corner(&self, delay: f32, strength: f32) -> Point {
        let step = 5. + 3. * strength;
        // 11か所で前後3点分ずつの向きを比べる。重複する補間と長さの計算を共有する。
        let points: [Point; 17] =
            std::array::from_fn(|i| self.at_delay((delay + (i as f32 - 8.) * step).max(0.)));
        let p = points[8];
        let legs: [(Point, f32); 14] = std::array::from_fn(|i| {
            let v = points[i] - points[i + 3];
            (v, v.len())
        });
        let mut turn = 0.;
        for i in 0..11 {
            let (incoming, l1) = legs[i + 3];
            let (outgoing, l2) = legs[i];
            let i = i as f32 - 5.;
            let weight = l1 * l2;
            // 静止付近の微小な揺れでは、向きが反転しても重みを滑らかにゼロへ近づける。
            turn += (weight - incoming.dot(outgoing)) / (weight + 1.) * (6. - i.abs());
        }
        let blend = smooth((turn / 36. - 0.095) / 0.32);
        if blend == 0. {
            return p;
        }
        let pair = |i: usize| {
            let span = i as f32 * step;
            if span <= delay {
                return points[8 + i].lerp(points[8 - i], 0.5);
            }
            self.at_delay(delay + delay).lerp(self.at_delay(0.), 0.5)
        };
        let rounded = (p * 2. + pair(1) * 4. + pair(2) * 3. + pair(3) * 2. + pair(4)) * (1. / 12.);
        p.lerp(rounded, blend)
    }

    fn controls(&self, now: f64, cfg: &TrailConfig) -> [Point; LINKS] {
        let fraction = ((now - self.time) / STEP).clamp(0., 1.) as f32;
        let spacing = Self::spacing(cfg);
        std::array::from_fn(|i| {
            if i == 0 {
                // 160 Hz の 6.25 ms など、固定刻みから余った時間も補間する。
                return self.history[self.index].lerp(self.drive, fraction / spacing);
            }
            let delay = i as f32 * spacing - fraction;
            self.corner(delay, cfg.smoothing)
        })
    }
}

// 描画方式に依存しない、指定時刻のカーソルと軌道・シェイクの状態。
pub struct MotionFrame {
    pub discharge: crate::effects::arc::Field,
    pub time: f64,
    pub center: Point,
    pub scale: f32,
    pub controls: Option<[Point; LINKS]>,
    pub light: f32,
    pub build: f32,
    pub focus: f32,
    pub locating: bool,
}

#[derive(Default)]
pub struct Motion {
    discharge: crate::effects::arc::Field,
    raw: Option<Sample>,
    ribbon: Option<Ribbon>,
    shake: Shake,
    pub center: Point,
    scale: f32,
}

impl Motion {
    pub fn position(&self) -> Option<Point> {
        self.raw.map(|s| s.p)
    }

    pub fn push(&mut self, p: Point, t: f64, scale: f32, cfg: &Preset) {
        let scale = scale.max(0.5);
        let head = Sample { p, t };
        if self.raw.is_some_and(|s| s.p == p || t <= s.t) {
            return;
        }
        let last = self.raw;
        self.center = p;
        let delta = last.map_or(Point::default(), |s| p - s.p);
        self.raw = Some(head);
        if cfg.kind == crate::config::Kind::Arc {
            self.discharge.push(p, t, scale);
        } else {
            self.discharge.clear();
        }
        self.shake.push(delta * (1. / scale), t, &cfg.shake);
        match (&mut self.ribbon, last) {
            (Some(band), Some(prev)) if t - prev.t < f64::from(cfg.trail.lifetime) => {
                // 再開時に残光を突然戻さず、新しく進んだ距離に応じて明るさを取り戻す。
                let light = band.light_at(t - prev.t, &cfg.trail);
                band.light = 1. - (1. - light) * (-delta.len() / (32. * scale)).exp();
                band.scale = transition(band.scale, self.scale, t - prev.t);
                band.advance(prev, head, &cfg.trail);
            }
            _ => self.ribbon = Some(Ribbon::new(head, scale)),
        }
        self.scale = scale;
    }

    pub fn display_scale(&self, now: f64) -> f32 {
        match (&self.ribbon, self.raw) {
            (Some(band), Some(head)) => transition(band.scale, self.scale, now - head.t),
            _ => 1.,
        }
    }

    // 発動した瞬間はまだ透明。最後の入力で発動した場合も次の描画を予約する。
    pub fn locating(&self, now: f64, cfg: &Preset) -> bool {
        let focus = &self.shake.focus;
        focus.target > 0. && now - focus.at < f64::from(cfg.shake.release)
    }

    pub fn energy(&self, now: f64, cfg: &Preset) -> f32 {
        self.shake.focus.value(now, &cfg.shake)
    }

    pub fn meter(&self, now: f64, cfg: &Preset) -> Meter {
        if self.locating(now, cfg) {
            self.shake.triggered
        } else {
            self.shake.measure(now, &cfg.shake, 0.).unwrap_or_default()
        }
    }

    pub fn frame(&self, now: f64, cfg: &Preset) -> MotionFrame {
        let mut frame = MotionFrame {
            discharge: self.discharge,
            time: now,
            center: self.center,
            scale: self.display_scale(now),
            controls: None,
            light: 0.,
            build: self.shake.build.value(now, &cfg.shake),
            focus: self.energy(now, cfg),
            locating: self.locating(now, cfg),
        };
        if let (Some(head), Some(band)) = (self.raw, &self.ribbon)
            && now - head.t < f64::from(cfg.trail.lifetime)
            && (cfg.trail.enabled || frame.focus > 0.)
        {
            // 未来の入力を停止と仮定するのは表示用のコピーだけ。描画回数で運動を変えない。
            let mut view = band.clone();
            view.advance(head, Sample { t: now, ..head }, &cfg.trail);
            frame.controls = Some(view.controls(now, &cfg.trail));
            frame.light = band.light_at(now - head.t, &cfg.trail);
        }
        frame
    }
}

fn transition(start: f32, target: f32, elapsed: f64) -> f32 {
    target + (start - target) * (-elapsed.max(0.) as f32 / 0.04).exp()
}
