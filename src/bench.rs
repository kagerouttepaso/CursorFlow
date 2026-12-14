// 計測用。feature "bench" を付けたビルドだけに含まれる。
// CF_BENCH=<シナリオ> で起動すると、実マウスとトレイを使わず、合図（WAKE）が届くたびに
// シナリオ上の現在位置を入力として返す。合図は別プロセスから送り、CPU 時間に混ぜない。
use crate::{
    config::{Kind, Preset},
    motion::Point,
};
use std::{cell::RefCell, f64::consts::TAU, fmt::Write, path::PathBuf, sync::OnceLock};
use windows::Win32::{Foundation::HANDLE, UI::WindowsAndMessaging::WM_APP};

pub const WAKE: u32 = WM_APP + 9;

pub const PUMP: usize = 0;
pub const WATCH: usize = 1;
pub const PANEL: usize = 2;
pub const INPUT: usize = 3;
pub const FRAME: usize = 4;
pub const COMPOSE: usize = 5;
pub const MARKS: usize = 6;
pub const SCENE: usize = 7;
pub const SCREEN: usize = 8;
pub const DRAW: usize = 9;
pub const PRESENT: usize = 10;
pub const TAIL: usize = 11;
pub const WAIT: usize = 12;
const NAMES: [&str; 13] = [
    "pump", "watch", "panel", "input", "frame", "compose", "marks", "scene", "screen", "draw",
    "present", "tail", "wait",
];

pub const WAKE_TIMEOUT: usize = 0;
pub const WAKE_MESSAGE: usize = 1;
pub const WAKE_FRAME: usize = 2;
const POINTS: usize = 3;
const COUNTERS: [&str; 4] = ["wake_timeout", "wake_message", "wake_frame", "points"];

#[link(name = "kernel32")]
unsafe extern "system" {
    fn QueryThreadCycleTime(thread: HANDLE, cycles: *mut u64) -> i32;
    fn GetCurrentThread() -> HANDLE;
    fn QueryPerformanceCounter(value: *mut i64) -> i32;
    fn QueryPerformanceFrequency(value: *mut i64) -> i32;
}

struct Setup {
    scenario: String,
    origin: Point,
    trace: bool,
    hooks: bool,
    out: Option<PathBuf>,
}

fn var(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|s| !s.is_empty())
}

fn setup() -> Option<&'static Setup> {
    static SETUP: OnceLock<Option<Setup>> = OnceLock::new();
    SETUP
        .get_or_init(|| {
            let scenario = var("CF_BENCH")?;
            let origin = var("CF_BENCH_ORIGIN")
                .and_then(|s| {
                    let (x, y) = s.split_once(',')?;
                    Some(Point(x.trim().parse().ok()?, y.trim().parse().ok()?))
                })
                .unwrap_or(Point(1280., 720.));
            Some(Setup {
                scenario,
                origin,
                trace: var("CF_BENCH_TRACE").is_some(),
                hooks: var("CF_BENCH_NOHOOK").is_none(),
                out: var("CF_BENCH_OUT").map(PathBuf::from),
            })
        })
        .as_ref()
}

pub fn active() -> bool {
    setup().is_some()
}

// 全画面検出の通知を登録するか。登録の有無による起床の差を測るときに外す。
pub fn hooks() -> bool {
    setup().is_none_or(|s| s.hooks)
}

pub fn configure(cfg: &mut Preset) {
    if !active() {
        return;
    }
    // 利用者の保存値に左右されないよう、既定値から始める。
    *cfg = Preset::default();
    let number = |name: &str| var(name).and_then(|s| s.parse::<f32>().ok());
    if let Some(kind) = var("CF_BENCH_KIND").and_then(|s| {
        Kind::ALL
            .into_iter()
            .find(|k| k.name().eq_ignore_ascii_case(&s))
    }) {
        cfg.select(kind);
    }
    if let Some(v) = number("CF_BENCH_LIFETIME") {
        cfg.trail.lifetime = v;
    }
    if let Some(v) = number("CF_BENCH_WIDTH") {
        cfg.trail.half_width = v;
    }
    if let Some(v) = number("CF_BENCH_SMOOTH") {
        cfg.trail.smoothing = v;
    }
    if let Some(v) = number("CF_BENCH_DIM") {
        cfg.shake.dim = v;
    }
    if var("CF_BENCH_SHAKE_ONLY").is_some() {
        cfg.trail.enabled = false;
    }
}

// 原点から始まり原点へ戻る動き。区間の継ぎ目で位置が飛ばない。None は静止。
fn path(name: &str, t: f64) -> Option<(f64, f64)> {
    let circle = |radius: f64, turns: f64, t: f64| {
        let a = TAU * turns * t;
        (radius * a.sin(), radius * (1. - a.cos()))
    };
    match name {
        // 約 1,900 px/s の大きな円。普段の移動。
        "circle" => Some(circle(300., 1., t)),
        // 約 250 px/s。文字を狙うような低速。
        "slow" => Some(circle(60., 2. / 3., t)),
        // 横に大きく払う往復。
        "line" => Some((520. * (TAU * t).sin(), 36. * (TAU * 0.5 * t).sin())),
        // シェイクが発動する大振り。
        "shake" => Some((700. * (TAU * 4. * t).sin(), 0.)),
        // 動いては止まる。残光の消え際と描き始めを繰り返す。
        "burst" => {
            let u = t % 1.5;
            (u < 0.5).then(|| circle(260., 2., u))
        }
        // 普段の使い方を 8 秒周期で混ぜる。
        "mix" => {
            let u = t % 8.;
            if u < 2. {
                Some(circle(300., 1., u))
            } else if (3.0..4.5).contains(&u) {
                Some(circle(60., 2. / 3., u - 3.))
            } else if (5.5..6.5).contains(&u) {
                Some((700. * (TAU * 4. * (u - 5.5)).sin(), 0.))
            } else {
                None
            }
        }
        _ => None,
    }
}

#[derive(Default)]
struct Stats {
    start: Option<f64>,
    last: Option<Point>,
    begun: bool,
    current: usize,
    cycles_at: u64,
    wall_at: i64,
    count: [u64; NAMES.len()],
    cycles: [u64; NAMES.len()],
    wall: [i64; NAMES.len()],
    counters: [u64; COUNTERS.len()],
    seconds: f64,
}
thread_local! { static STATS: RefCell<Stats> = RefCell::new(Stats::default()); }

pub fn read(now: f64, mut emit: impl FnMut(Point, f64)) {
    let Some(setup) = setup() else { return };
    let point = STATS.with_borrow_mut(|s| {
        let start = match s.start {
            Some(start) => start,
            None => {
                // 起動時の初期化を除き、最初の入力から集計する。
                *s = Stats {
                    start: Some(now),
                    ..Default::default()
                };
                now
            }
        };
        s.seconds = now - start;
        let (x, y) = path(&setup.scenario, now - start)?;
        let p = Point(
            (f64::from(setup.origin.0) + x).round() as f32,
            (f64::from(setup.origin.1) + y).round() as f32,
        );
        if s.last == Some(p) {
            return None;
        }
        s.last = Some(p);
        s.counters[POINTS] += 1;
        Some(p)
    });
    if let Some(p) = point {
        emit(p, now);
    }
}

#[inline]
pub fn phase(id: usize) {
    if !setup().is_some_and(|s| s.trace) {
        return;
    }
    let (mut cycles, mut wall) = (0u64, 0i64);
    unsafe {
        QueryThreadCycleTime(GetCurrentThread(), &mut cycles);
        QueryPerformanceCounter(&mut wall);
    }
    STATS.with_borrow_mut(|s| {
        if s.begun {
            let i = s.current;
            s.count[i] += 1;
            s.cycles[i] += cycles - s.cycles_at;
            s.wall[i] += wall - s.wall_at;
        }
        s.begun = true;
        s.current = id;
        s.cycles_at = cycles;
        s.wall_at = wall;
    });
}

#[inline]
pub fn count(id: usize) {
    if active() {
        STATS.with_borrow_mut(|s| s.counters[id] += 1);
    }
}

pub fn finish() {
    let Some(setup) = setup() else { return };
    let Some(out) = &setup.out else { return };
    let mut frequency = 0i64;
    unsafe {
        QueryPerformanceFrequency(&mut frequency);
    }
    let text = STATS.with_borrow(|s| {
        let mut text = String::new();
        let _ = writeln!(text, "seconds {:.3}", s.seconds);
        for (name, n) in COUNTERS.iter().zip(s.counters) {
            let _ = writeln!(text, "{name} {n}");
        }
        for (i, name) in NAMES.iter().enumerate() {
            let n = s.count[i].max(1) as f64;
            let _ = writeln!(
                text,
                "phase {name} count {} cycles {} per {:.0} wall_ms {:.3} wall_us_per {:.2}",
                s.count[i],
                s.cycles[i],
                s.cycles[i] as f64 / n,
                s.wall[i] as f64 * 1000. / frequency as f64,
                s.wall[i] as f64 * 1e6 / frequency as f64 / n,
            );
        }
        text
    });
    let _ = std::fs::write(out, text);
}
