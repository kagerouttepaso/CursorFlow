#![windows_subsystem = "windows"]

// 計測用ビルド（feature "bench"）にだけ残す文。製品ビルドでは何も生成しない。
macro_rules! bench {
    ($($body:tt)*) => {
        #[cfg(feature = "bench")]
        {
            $($body)*
        }
    };
}

mod accent;
#[cfg(feature = "bench")]
mod bench;
#[cfg(not(feature = "bench"))]
mod bench {
    pub fn active() -> bool {
        false
    }
    pub fn hooks() -> bool {
        true
    }
}
mod config;
mod effects;
mod fullscreen;
mod limits;
mod motion;
mod renderer;
mod settings;
mod startup;
mod update;

use config::{Kind, Preset};
use motion::{Motion, Point};
use renderer::{CHECK_DEVICE, Renderer};
use std::{cell::Cell, mem::size_of, ptr, time::Instant};
use windows::{
    Win32::{
        Foundation::*,
        System::{
            LibraryLoader::GetModuleHandleW,
            Threading::{CreateMutexW, INFINITE},
        },
        UI::{
            Input::{KeyboardAndMouse::*, *},
            Shell::*,
            WindowsAndMessaging::*,
        },
    },
    core::{Error, PCWSTR, Result, w},
};

const CLASS: PCWSTR = w!("CursorFlow.Owner");
const TRAY: u32 = WM_APP + 1;
const RETRY_GPU: usize = 1;
const RETRY_TRAY: usize = 2;
const TOGGLE: usize = 1;
const EXIT: usize = 2;
const SETTINGS: usize = 3;
const CHECK_UPDATE: usize = 4;
const SELECT: usize = 10;
const SINGLE_CLICK: usize = 3;

// Win32 が同期的に再入しても、メッセージ処理と描画が同じ状態を可変借用しない。
#[derive(Default, Clone, Copy)]
struct Events {
    update_due: bool,
    update_ready: bool,
    input: bool,
    check: bool,
    rebuild: bool,
    tray: bool,
    toggle: bool,
    menu: bool,
    settings: bool,
    accent: bool,
    quit: bool,
}
thread_local! {
    static EVENTS: Cell<Events> = Cell::default();
    static DOUBLE_CLICK: Cell<bool> = const { Cell::new(false) };
    static EXPLORER: Cell<u32> = const { Cell::new(0) };
}

unsafe extern "system" fn owner_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let mut events = EVENTS.get();
        match msg {
            // 同じバッチでは移動を一度検出すれば十分。実際の座標列は OS からまとめて読む。
            WM_INPUT if events.input => {}
            WM_INPUT => {
                let mut input = RAWINPUT::default();
                let mut bytes = size_of::<RAWINPUT>() as u32;
                if GetRawInputData(
                    HRAWINPUT(lp.0 as _),
                    RID_INPUT,
                    Some(ptr::from_mut(&mut input).cast()),
                    &mut bytes,
                    size_of::<RAWINPUTHEADER>() as u32,
                ) != u32::MAX
                    && input.header.dwType == RIM_TYPEMOUSE.0
                {
                    let mouse = input.data.mouse;
                    events.input |= mouse.lLastX != 0
                        || mouse.lLastY != 0
                        || mouse.usFlags.0 & MOUSE_MOVE_ABSOLUTE.0 != 0;
                }
            }
            accent::CHANGED
            | WM_SETTINGCHANGE
            | WM_SYSCOLORCHANGE
            | WM_DWMCOLORIZATIONCOLORCHANGED => events.accent = true,
            WM_DISPLAYCHANGE | WM_DEVICECHANGE | WM_DPICHANGED => events.rebuild = true,
            WM_POWERBROADCAST if wp.0 == PBT_APMRESUMEAUTOMATIC as usize => events.rebuild = true,
            WM_TIMER if wp.0 == RETRY_GPU => events.rebuild = true,
            WM_TIMER if wp.0 == RETRY_TRAY => events.tray = true,
            WM_TIMER if wp.0 == update::TIMER => events.update_due = true,
            update::READY => events.update_ready = true,
            CHECK_DEVICE => events.check = true,
            WM_TIMER if wp.0 == SINGLE_CLICK => {
                let _ = KillTimer(Some(hwnd), SINGLE_CLICK);
                events.toggle ^= true;
            }
            TRAY if lp.0 == WM_LBUTTONDBLCLK as isize => {
                let _ = KillTimer(Some(hwnd), SINGLE_CLICK);
                DOUBLE_CLICK.set(true);
                events.settings = true;
            }
            TRAY if lp.0 == WM_LBUTTONUP as isize => {
                if !DOUBLE_CLICK.replace(false) {
                    SetTimer(Some(hwnd), SINGLE_CLICK, GetDoubleClickTime(), None);
                }
            }
            TRAY if lp.0 == WM_RBUTTONUP as isize => events.menu = true,
            WM_CLOSE => events.quit = true,
            #[cfg(feature = "bench")]
            bench::WAKE => events.input = true,
            m if m != 0 && m == EXPLORER.get() => events.tray = true,
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
        EVENTS.set(events);
        if msg == WM_INPUT || msg == WM_DEVICECHANGE || msg == WM_POWERBROADCAST {
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        LRESULT(0)
    }
}

struct Tray {
    data: NOTIFYICONDATAW,
}
impl Tray {
    fn new(hwnd: HWND, instance: HINSTANCE) -> Result<Self> {
        let icon = unsafe { LoadIconW(Some(instance), PCWSTR(1 as _))? };
        Ok(Self {
            data: NOTIFYICONDATAW {
                cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: hwnd,
                uID: 1,
                uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
                uCallbackMessage: TRAY,
                hIcon: icon,
                ..Default::default()
            },
        })
    }

    fn update(&mut self, enabled: bool, add: bool) {
        if bench::active() {
            return;
        }
        let tip = if enabled {
            "CursorFlow"
        } else {
            "CursorFlow（マウスを振ったときだけ表示）"
        };
        self.data.szTip.fill(0);
        for (dst, c) in self.data.szTip.iter_mut().zip(tip.encode_utf16()) {
            *dst = c;
        }
        let hwnd = Some(self.data.hWnd);
        unsafe {
            if (add && Shell_NotifyIconW(NIM_ADD, &self.data).as_bool())
                || Shell_NotifyIconW(NIM_MODIFY, &self.data).as_bool()
            {
                let _ = KillTimer(hwnd, RETRY_TRAY);
            } else {
                SetTimer(hwnd, RETRY_TRAY, 1000, None);
            }
        }
    }

    fn menu(&self, cfg: &Preset, updating: bool) -> Result<usize> {
        struct Menu(HMENU);
        impl Drop for Menu {
            fn drop(&mut self) {
                unsafe {
                    let _ = DestroyMenu(self.0);
                }
            }
        }
        unsafe {
            let owner = self.data.hWnd;
            let mut p = POINT::default();
            GetCursorPos(&mut p)?;
            let root = Menu(CreatePopupMenu()?);
            AppendMenuW(
                root.0,
                MF_STRING
                    | if cfg.trail.enabled {
                        MF_UNCHECKED
                    } else {
                        MF_CHECKED
                    },
                TOGGLE,
                w!("マウスを振ったときだけ表示"),
            )?;
            AppendMenuW(root.0, MF_STRING, SETTINGS, w!("設定..."))?;
            AppendMenuW(root.0, MF_SEPARATOR, 0, None)?;
            for kind in Kind::ALL {
                let mark = if kind == cfg.kind {
                    MF_CHECKED
                } else {
                    MF_UNCHECKED
                };
                AppendMenuW(
                    root.0,
                    MF_STRING | mark,
                    SELECT + kind as usize,
                    &windows::core::HSTRING::from(kind.name()),
                )?;
            }
            AppendMenuW(root.0, MF_SEPARATOR, 0, None)?;
            if cfg.installed {
                if updating {
                    AppendMenuW(
                        root.0,
                        MF_STRING | MF_GRAYED,
                        CHECK_UPDATE,
                        w!("更新を確認中…"),
                    )?;
                } else {
                    AppendMenuW(root.0, MF_STRING, CHECK_UPDATE, w!("更新を確認"))?;
                }
            }
            AppendMenuW(root.0, MF_STRING, EXIT, w!("終了"))?;
            let _ = SetForegroundWindow(owner);
            let id = TrackPopupMenu(
                root.0,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
                p.x,
                p.y,
                None,
                owner,
                None,
            );
            let _ = PostMessageW(Some(owner), WM_NULL, WPARAM(0), LPARAM(0));
            Ok(id.0 as usize)
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.data);
        }
    }
}

// 最新順の履歴を照合。同じミリ秒に同じ座標まで戻ったときも、直前の並びで識別する。
fn history_count(points: &[MOUSEMOVEPOINT], previous: &[MOUSEMOVEPOINT]) -> usize {
    let key = |p: &MOUSEMOVEPOINT| (p.x, p.y, p.time);
    for i in points.len().saturating_sub(previous.len())..points.len() {
        let overlap = (points.len() - i).min(previous.len());
        if points[i..i + overlap]
            .iter()
            .map(key)
            .eq(previous[..overlap].iter().map(key))
        {
            return i;
        }
    }
    points
        .iter()
        .take_while(|p| p.time.wrapping_sub(previous[0].time) as i32 > 0)
        .count()
}

#[test]
fn history_recovers_round_trips_without_replaying_old_samples() {
    let p = |x, time| MOUSEMOVEPOINT {
        x,
        time,
        ..Default::default()
    };
    let old = [p(10, 9), p(8, 8)];
    let mut history = [p(10, 11), p(12, 10), old[0], old[1]];
    assert_eq!(history_count(&history, &old), 2);
    assert_eq!(history_count(&history, &history), 0);
    history[0].time = 9;
    history[1].time = 9;
    assert_eq!(history_count(&history, &old), 2);
    assert_eq!(history_count(&history[..3], &old[..1]), 2);
    assert_eq!(history_count(&[p(2, 1), p(1, 0)], &[p(0, u32::MAX)]), 2);
}

// GMMP_USE_DISPLAY_POINTS は負座標も下位16ビットで返す。仮想画面の左上を
// 基準に折り返すと、端の1 px 外が反対方向の 65,535 px 先に化ける。
fn history_point(p: MOUSEMOVEPOINT, desktop: RECT) -> Option<Point> {
    let x = p.x as i16 as i32;
    let y = p.y as i16 as i32;
    ((desktop.left..desktop.right).contains(&x) && (desktop.top..desktop.bottom).contains(&y))
        .then_some(Point(x as f32, y as f32))
}

#[test]
fn history_skips_offscreen_samples_without_wrapping_or_losing_negative_monitors() {
    let mut desktop = RECT {
        left: 0,
        top: 0,
        right: 3440,
        bottom: 1440,
    };
    let p = |x, y| MOUSEMOVEPOINT {
        x,
        y,
        ..Default::default()
    };
    let path = [p(1, 7), p(65535, 7), p(0, 7), p(0, 65535), p(0, 0)];
    let visible: Vec<_> = path
        .iter()
        .filter_map(|&p| history_point(p, desktop))
        .collect();
    assert_eq!(visible, [Point(1., 7.), Point(0., 7.), Point(0., 0.)]);
    assert_eq!(history_point(p(3440, 7), desktop), None);
    assert_eq!(history_point(p(7, 1440), desktop), None);

    desktop.left = -1920;
    desktop.top = -1080;
    assert_eq!(
        history_point(p(65535, 65535), desktop),
        Some(Point(-1., -1.))
    );
    assert_eq!(
        history_point(p(65536 - 1920, -1080), desktop),
        Some(Point(-1920., -1080.))
    );
    assert_eq!(history_point(p(-1921, 0), desktop), None);
    assert_eq!(history_point(p(0, -1081), desktop), None);
    assert_eq!(
        history_point(p(3439, 1439), desktop),
        Some(Point(3439., 1439.))
    );
}

#[derive(Default)]
struct Input {
    previous: Vec<MOUSEMOVEPOINT>,
    read_at: f64,
}
impl Input {
    fn read(&mut self, now: f64, mut emit: impl FnMut(Point, f64)) {
        let mut pos = POINT::default();
        if unsafe { GetCursorPos(&mut pos) }.is_err() {
            return;
        }
        let point = Point(pos.x as f32, pos.y as f32);
        // Raw Input は通知だけに使い、加速と画面端を反映済みの OS の履歴を補う。
        let query = MOUSEMOVEPOINT {
            x: pos.x & 65535,
            y: pos.y & 65535,
            ..Default::default()
        };
        let mut buf = [MOUSEMOVEPOINT::default(); 64];
        let n = unsafe {
            GetMouseMovePointsEx(
                size_of::<MOUSEMOVEPOINT>() as u32,
                &query,
                &mut buf,
                GMMP_USE_DISPLAY_POINTS,
            )
        };
        if n < 1 {
            self.previous.clear();
            emit(point, now);
            return;
        }
        let points = &buf[..n as usize];
        if points[0].x & 65535 != query.x || points[0].y & 65535 != query.y {
            self.previous.clear();
        } else {
            let count = if self.previous.is_empty() {
                1
            } else {
                history_count(points, &self.previous)
            };
            if count == 0 {
                return;
            }
            let time = self.read_at;
            self.read_at = now;
            self.previous.clear();
            self.previous.extend_from_slice(points);
            if count > 1 {
                let desktop = unsafe {
                    let left = GetSystemMetrics(SM_XVIRTUALSCREEN);
                    let top = GetSystemMetrics(SM_YVIRTUALSCREEN);
                    RECT {
                        left,
                        top,
                        right: left + GetSystemMetrics(SM_CXVIRTUALSCREEN),
                        bottom: top + GetSystemMetrics(SM_CYVIRTUALSCREEN),
                    }
                };
                let span =
                    f64::from(points[0].time.wrapping_sub(points[count - 1].time)) * 0.001 + 0.016;
                let start = time.max(now - span);
                for i in (1..count).rev() {
                    if let Some(p) = history_point(points[i], desktop) {
                        emit(p, now - (now - start) * i as f64 / count as f64);
                    }
                }
            }
        }
        emit(point, now);
    }
}

// OS の履歴に含まれる点も一つずつ判定し、全画面を挟んだ軌跡を結ばない。
// 戻り値は、表示中の軌跡やシェイクをただちに消す必要があるかどうか。
fn record_point(
    motion: &mut Motion,
    marks: &mut effects::marks::Marks,
    cfg: &Preset,
    p: Point,
    t: f64,
    scale: Option<f32>,
) -> bool {
    if let Some(scale) = scale {
        motion.push(p, t, scale, cfg);
        if matches!(cfg.kind, Kind::Comet | Kind::Ink) {
            marks.push(p, t, scale, motion.energy(t, cfg), cfg);
        }
        false
    } else if motion.position().is_some() {
        *motion = Motion::default();
        *marks = effects::marks::Marks::default();
        true
    } else {
        false
    }
}

#[test]
fn crossing_a_paused_screen_starts_a_new_stroke_without_a_shake() {
    let mut cfg = Preset::default();
    cfg.select(Kind::Comet);
    let mut motion = Motion::default();
    let mut marks = effects::marks::Marks::default();
    for i in 0..=90 {
        record_point(
            &mut motion,
            &mut marks,
            &cfg,
            Point(i as f32 * 3., 30.),
            i as f64 / 1000.,
            Some(1.),
        );
    }
    assert!(!marks.sample(cfg.kind, 0.09).is_empty());
    assert!(record_point(
        &mut motion,
        &mut marks,
        &cfg,
        Point(280., 30.),
        0.091,
        None
    ));
    for i in 0..20 {
        assert!(!record_point(
            &mut motion,
            &mut marks,
            &cfg,
            Point(if i % 2 == 0 { 300. } else { 3500. }, 30.),
            0.092 + i as f64 / 1000.,
            None
        ));
    }
    assert!(marks.sample(cfg.kind, 0.113).is_empty());
    record_point(
        &mut motion,
        &mut marks,
        &cfg,
        Point(3600., 30.),
        0.114,
        Some(1.),
    );
    let state = motion.frame(0.115, &cfg);
    assert!(!state.locating);
    assert!(state.controls.unwrap().iter().all(|&p| p == state.center));
}

struct Owner(HWND);
impl Drop for Owner {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}
fn owner(instance: HINSTANCE) -> Result<Owner> {
    unsafe {
        let wc = WNDCLASSW {
            hInstance: instance,
            lpszClassName: CLASS,
            lpfnWndProc: Some(owner_proc),
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 {
            return Err(Error::from_thread());
        }
        // 非表示のトップレベルウィンドウで Explorer とディスプレイの通知を受け取る。
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            CLASS,
            if bench::active() {
                w!("CursorFlow.Bench")
            } else {
                w!("CursorFlow")
            },
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )?;
        Ok(Owner(hwnd))
    }
}

fn listen(hwnd: HWND, enabled: bool) -> Result<()> {
    if bench::active() {
        return Ok(());
    }
    unsafe {
        RegisterRawInputDevices(
            &[RAWINPUTDEVICE {
                usUsagePage: 1,
                usUsage: 2,
                dwFlags: if enabled {
                    RIDEV_INPUTSINK
                } else {
                    RIDEV_REMOVE
                },
                hwndTarget: if enabled { hwnd } else { HWND::default() },
            }],
            size_of::<RAWINPUTDEVICE>() as u32,
        )
    }
}

fn run(instance: HINSTANCE, hwnd: HWND) -> Result<()> {
    let clock = Instant::now();
    let path = if bench::active() {
        None
    } else {
        Preset::path()
    };
    let mut cfg = path
        .as_deref()
        .and_then(|p| Preset::load(p).ok())
        .unwrap_or_default();
    bench!(bench::configure(&mut cfg));
    cfg.installed = !bench::active() && update::installed();
    if cfg.installed {
        update::cleanup();
    }
    let mut updater = update::Updater::default();
    let mut panel = settings::Panel::default();
    // 標準色・固定色だけで使う場合、設定を開くまで WinRT の読み込みは不要。
    let mut accent = None;
    if cfg.color().follows_accent() {
        cfg.set_accent(
            accent
                .get_or_insert_with(|| accent::Accent::watch(hwnd))
                .rgb(),
        );
    }
    let mut tray = Tray::new(hwnd, instance)?;
    let mut renderer = None::<Renderer>;
    let mut motion = Motion::default();
    let mut marks = effects::marks::Marks::default();
    let mut knots = Vec::with_capacity(limits::MAX_SEGMENTS + 1);
    let mut input = Input::default();
    let mut waits = Vec::new();
    let mut idle_since = None;
    let mut quiet_since = None;
    let mut open_menu = false;
    let mut signaled = None;
    let mut fullscreen = fullscreen::Watch::new()?;
    listen(hwnd, true)?;
    unsafe {
        EXPLORER.set(RegisterWindowMessageW(w!("TaskbarCreated")));
    }
    tray.update(cfg.trail.enabled, true);
    updater.schedule(hwnd, &cfg);
    EVENTS.set(Events {
        rebuild: true,
        ..Default::default()
    });
    loop {
        bench!(bench::phase(bench::PUMP));
        let mut msg = MSG::default();
        // 高ポーリングレートのマウスでも、待機解除された画面を先送りしない。
        for _ in 0..128 {
            if !unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                break;
            }
            if msg.message == WM_QUIT {
                panel.apply(&mut cfg, path.as_deref())?;
                return panel.flush(&cfg, path.as_deref(), true);
            }
            unsafe {
                if msg.message == WM_INPUT {
                    DispatchMessageW(&msg);
                } else if !panel.dialog_message(&msg) {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
        bench!(bench::phase(bench::WATCH));
        let e = EVENTS.take();
        if e.quit {
            panel.apply(&mut cfg, path.as_deref())?;
            return panel.flush(&cfg, path.as_deref(), true);
        }
        if e.tray {
            tray.update(cfg.trail.enabled, true);
        }
        let rebuild = e.rebuild || (e.check && renderer.as_ref().is_some_and(|r| !r.valid()));
        let was_paused = fullscreen.all_paused();
        // 止まっていたマウスが動いたら、監視を止めていた間の全画面の変化を先に反映する。
        let screens_changed = if e.input && fullscreen.asleep() {
            fullscreen.wake()? || rebuild
        } else {
            fullscreen.update(rebuild)?
        };
        let listening_changed = was_paused != fullscreen.all_paused();
        if listening_changed {
            listen(hwnd, !fullscreen.all_paused())?;
        }
        if rebuild {
            if renderer.as_ref().is_none_or(|r| !r.valid()) {
                renderer = Renderer::new().ok();
                signaled = None;
            }
            let ready = renderer.as_mut().is_some_and(|gpu| {
                gpu.refresh_areas(instance, hwnd, fullscreen.monitors())
                    .is_ok()
            });
            unsafe {
                if ready {
                    let _ = KillTimer(Some(hwnd), RETRY_GPU);
                } else {
                    SetTimer(Some(hwnd), RETRY_GPU, 1000, None);
                }
            }
        }
        bench!(bench::phase(bench::PANEL));
        open_menu |= e.menu;
        if e.toggle {
            panel.toggle_trail_from_tray();
        }
        let mut interrupted = false;
        if screens_changed && let Some(gpu) = renderer.as_mut() {
            gpu.set_paused(fullscreen.paused(), signaled.take());
            interrupted = motion
                .position()
                .is_some_and(|p| gpu.active_scale(p).is_none());
        }
        let old_color = cfg.color();
        let old_kind = cfg.kind;
        let old_enabled = cfg.trail.enabled;
        let disabled = cfg.disable_updates;
        let changed = panel.apply(&mut cfg, path.as_deref())?;
        if disabled != cfg.disable_updates {
            updater.schedule(hwnd, &cfg);
        } else if e.update_due {
            updater.start(hwnd, &cfg, false);
        }
        if e.update_ready
            && let Some(action) = updater.finish()
        {
            match action {
                update::Action::Skip(version) => {
                    cfg.skipped_version = Some(version);
                    if !path.as_ref().is_some_and(|p| cfg.save(p).is_ok()) {
                        update::notify("スキップするバージョンを保存できませんでした。");
                    }
                }
                update::Action::Install(setup) => {
                    if panel.save_before_update(&cfg, path.as_deref()) && setup.launch() {
                        return Ok(());
                    }
                    update::notify(
                        "設定の保存またはセットアップの起動に失敗しました。現在の版を引き続き使えます。",
                    );
                }
                update::Action::Done => {}
            }
        }
        // トレイと設定画面のどちらで切り替えても、表示中の軌跡を引き継がない。
        let toggled = cfg.trail.enabled != old_enabled;
        if toggled {
            tray.update(cfg.trail.enabled, false);
        }
        if e.menu || toggled || listening_changed || interrupted {
            motion = Motion::default();
            marks = effects::marks::Marks::default();
        }
        if e.menu || toggled || screens_changed {
            input = Input::default();
        }
        let theme_changed =
            if e.settings || (changed && cfg.color().follows_accent() && accent.is_none()) {
                cfg.set_accent(
                    accent
                        .get_or_insert_with(|| accent::Accent::watch(hwnd))
                        .rgb(),
                )
            } else {
                e.accent && accent.as_ref().is_some_and(|a| cfg.set_accent(a.rgb()))
            };
        if theme_changed && panel.visible() {
            panel.sync_external(&mut cfg)?;
        }
        if cfg.kind != old_kind {
            marks = effects::marks::Marks::default();
        }
        if (e.settings
            || ((theme_changed || changed && old_color != cfg.color()) && panel.visible()))
            && let Some(gpu) = &renderer
        {
            panel.set_previews(gpu.previews(&cfg).unwrap_or_default());
        }
        if e.settings {
            panel.show(instance, &mut cfg)?;
        }
        bench!(bench::phase(bench::INPUT));
        let now = clock.elapsed().as_secs_f64();
        if !fullscreen.all_paused()
            && let Some(gpu) = renderer.as_mut()
        {
            let before = motion.locating(now, &cfg);
            if e.input && !open_menu && !listening_changed {
                let mut emit = |p, t| {
                    interrupted |=
                        record_point(&mut motion, &mut marks, &cfg, p, t, gpu.active_scale(p));
                };
                if bench::active() {
                    bench!(bench::read(now, &mut emit));
                } else {
                    input.read(now, &mut emit);
                }
            }
            let started = e.input
                && motion.position().is_some()
                && (waits.is_empty() || (!before && motion.locating(now, &cfg)));
            if signaled.is_some()
                || started
                || changed
                || theme_changed
                || e.menu
                || toggled
                || interrupted
                || screens_changed
            {
                bench!(bench::phase(bench::FRAME));
                let state = motion.frame(now, &cfg);
                bench!(bench::phase(bench::COMPOSE));
                let frame = cfg.compose(&state, &mut knots);
                bench!(bench::phase(bench::MARKS));
                let sparks = marks.sample(cfg.kind, state.time);
                bench!(bench::phase(bench::SCENE));
                if gpu.render(&frame, &knots, sparks, signaled.take()).is_err() {
                    // 画面切り替え中にデバイスを作れない期間もトレイ操作は維持する。
                    renderer = None;
                    unsafe {
                        SetTimer(Some(hwnd), RETRY_GPU, 1000, None);
                    }
                }
            }
        }
        bench!(bench::phase(bench::TAIL));
        if panel.tick() || changed || e.settings {
            panel.meter(motion.meter(now, &cfg), &cfg);
        }
        waits.clear();
        if let Some(gpu) = &renderer {
            waits.extend(gpu.waits());
        }
        if open_menu && waits.is_empty() {
            open_menu = false;
            match tray.menu(&cfg, updater.busy()).unwrap_or(0) {
                CHECK_UPDATE => updater.start(hwnd, &cfg, true),
                EXIT => return panel.flush(&cfg, path.as_deref(), true),
                TOGGLE => EVENTS.set(Events {
                    toggle: true,
                    ..EVENTS.get()
                }),
                SETTINGS => EVENTS.set(Events {
                    settings: true,
                    ..EVENTS.get()
                }),
                id if (SELECT..SELECT + Kind::ALL.len()).contains(&id) => {
                    panel.select_from_tray(Kind::ALL[id - SELECT])
                }
                _ => {}
            }
            continue;
        }
        // 描くものがなくなって1秒たったら、次にマウスが動くまで全画面の監視を止める。
        // 全モニターが全画面の間は、解除を知るために監視を続ける。
        let resting = if !waits.is_empty() || fullscreen.asleep() || fullscreen.all_paused() {
            quiet_since = None;
            INFINITE
        } else {
            if e.input {
                quiet_since = None;
            }
            let elapsed = quiet_since
                .get_or_insert_with(Instant::now)
                .elapsed()
                .as_millis();
            if elapsed >= 1000 {
                fullscreen.sleep();
                quiet_since = None;
                INFINITE
            } else {
                1000 - elapsed as u32
            }
        };
        // 大振りの直後には縮めず、描画が終わって5秒たった時に一度だけ解放する。
        let timeout = if !waits.is_empty() {
            idle_since = None;
            1000
        } else if renderer.as_ref().is_some_and(Renderer::expanded) {
            let elapsed = idle_since
                .get_or_insert_with(Instant::now)
                .elapsed()
                .as_millis();
            if elapsed >= 5000 {
                if let Some(gpu) = &mut renderer
                    && gpu.trim_idle().is_err()
                {
                    renderer = None;
                    EVENTS.set(Events {
                        rebuild: true,
                        ..EVENTS.get()
                    });
                }
                idle_since = None;
                continue;
            }
            5000 - elapsed as u32
        } else {
            INFINITE
        };
        bench!(bench::phase(bench::WAIT));
        let status = unsafe {
            MsgWaitForMultipleObjectsEx(
                Some(&waits),
                timeout.min(resting),
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            )
        };
        bench!(bench::count(if status == WAIT_TIMEOUT {
            bench::WAKE_TIMEOUT
        } else if status.0 as usize >= waits.len() {
            bench::WAKE_MESSAGE
        } else {
            bench::WAKE_FRAME
        }));
        match status {
            WAIT_TIMEOUT if waits.is_empty() => continue,
            WAIT_FAILED | WAIT_TIMEOUT => {
                renderer = None;
                EVENTS.set(Events {
                    rebuild: true,
                    ..EVENTS.get()
                });
                signaled = None;
            }
            _ => signaled = waits.get(status.0 as usize).copied(),
        }
    }
}

fn main() -> Result<()> {
    unsafe {
        let name = if bench::active() {
            w!("Local\\CursorFlow.Bench")
        } else {
            w!("Local\\CursorFlow.Instance")
        };
        let mutex = CreateMutexW(None, false, name)?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(mutex)?;
            return Ok(());
        }
        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        renderer::register(instance)?;
        let owner = owner(instance)?;
        let result = run(instance, owner.0);
        bench!(bench::finish());
        drop(owner);
        CloseHandle(mutex)?;
        result
    }
}
