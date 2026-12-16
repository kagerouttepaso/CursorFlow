mod paint;
use crate::{
    config::{Color, Kind, Preset, SLIDERS},
    motion::Meter,
    startup,
};
use std::{
    cell::Cell,
    path::Path,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        UI::{
            Controls::{Dialogs::*, *},
            HiDpi::*,
            Input::KeyboardAndMouse::{
                EnableWindow, SetFocus, VK_DOWN, VK_LEFT, VK_RETURN, VK_RIGHT, VK_UP,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{Error, HSTRING, PCWSTR, Result, w},
};

const CLASS: PCWSTR = w!("CursorFlow.Settings");
const STYLE: WINDOW_STYLE = WINDOW_STYLE(
    WS_OVERLAPPED.0 | WS_CAPTION.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0 | WS_CLIPCHILDREN.0,
);
const RESET: usize = 100;
const STARTUP: usize = 101;
const SHAKE_ONLY: usize = 102;
// トレイからの切り替え。対応するコントロールはない。
const TOGGLE_TRAIL: usize = 103;
const AUTO_UPDATE: usize = 104;
const TBM_GETPOS: u32 = WM_USER;
const METER: usize = 1;

const WIDTH: i32 = 816;
const COLUMNS: usize = 4;
const CARD_STEP: i32 = 118;
const EXTRA: i32 = (Kind::ALL.len().div_ceil(COLUMNS) as i32 - 1) * CARD_STEP;
const HEIGHT: i32 = 602 + EXTRA;
const HEADING: usize = 110;
const NOTE: usize = 111;
const VALUE: usize = 112;
const GAUGE: usize = 120;
const RULE: usize = 125;
const CARD: usize = 200;
const LOCAL: usize = 210;
const COMMON: usize = 211;
const COLOR_MODE: usize = 220;
const SYSTEM_COLOR: usize = COLOR_MODE + 1;
const COMPLEMENT_COLOR: usize = COLOR_MODE + 2;
const FIXED_COLOR: usize = COLOR_MODE + 3;
const COLOR_LABELS: [&str; 4] = [
    "オリジナル",
    "Windows のアクセントカラーに合わせる",
    "Windows のアクセントカラーの補色",
    "固定色",
];
const PICK: usize = COLOR_MODE + COLOR_LABELS.len();
const SWATCH: usize = 230;
const PALETTE: [[u8; 3]; 8] = [
    [38, 125, 250],
    [0, 196, 230],
    [0, 182, 147],
    [135, 191, 27],
    [255, 175, 37],
    [255, 99, 77],
    [238, 77, 150],
    [144, 89, 241],
];
const HOLD: Duration = Duration::from_secs(3);
const RIGHT: WINDOW_STYLE = WINDOW_STYLE(2);
const OWNER_DRAW: WINDOW_STYLE = WINDOW_STYLE(13);

thread_local! {
    static TICK:Cell<bool>=const{Cell::new(false)};
    static EDIT:Cell<bool>=const{Cell::new(false)};
    static COMMAND:Cell<usize>=const{Cell::new(0)};
    static LAYOUT:Cell<Option<RECT>>=const{Cell::new(None)};
}

unsafe extern "system" fn settings_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_CTLCOLORSTATIC => {
                let dc = HDC(wp.0 as _);
                let id = GetDlgCtrlID(HWND(lp.0 as _)) as usize;
                SetTextColor(dc, paint::text_color(id));
                SetBkColor(dc, COLORREF(GetSysColor(COLOR_WINDOW)));
                return LRESULT(GetSysColorBrush(COLOR_WINDOW).0 as _);
            }
            WM_DRAWITEM if lp.0 != 0 => {
                paint::draw(&*(lp.0 as *const DRAWITEMSTRUCT));
                return LRESULT(1);
            }
            WM_HSCROLL => EDIT.set(true),
            WM_TIMER if wp.0 == METER => TICK.set(true),
            WM_DPICHANGED => LAYOUT.set(Some(*(lp.0 as *const RECT))),
            WM_CLOSE | WM_COMMAND if msg == WM_CLOSE || wp.0 == IDCANCEL.0 as usize => {
                let _ = KillTimer(Some(hwnd), METER);
                let _ = ShowWindow(hwnd, SW_HIDE);
                paint::PREVIEWS.take();
            }
            WM_COMMAND if wp.0 >> 16 == BN_CLICKED as usize => COMMAND.set(wp.0),
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
        LRESULT(0)
    }
}

// 色選択中にもトレイ本体の描画と入力処理を止めない。
fn choose_color(hwnd: usize, color: [u8; 3]) -> Option<[u8; 3]> {
    let mut custom = [COLORREF(0xffffff); 16];
    for (dest, src) in custom.iter_mut().zip(PALETTE) {
        *dest = paint::rgb(src);
    }
    let mut pick = CHOOSECOLORW {
        lStructSize: size_of::<CHOOSECOLORW>() as u32,
        hwndOwner: HWND(hwnd as _),
        rgbResult: paint::rgb(color),
        lpCustColors: custom.as_mut_ptr(),
        Flags: CC_FULLOPEN | CC_RGBINIT,
        ..Default::default()
    };
    if !unsafe { ChooseColorW(&mut pick) }.as_bool() {
        return None;
    }
    let [r, g, b, _] = pick.rgbResult.0.to_le_bytes();
    Some([r, g, b])
}

#[derive(Default)]
pub struct Panel {
    hwnd: HWND,
    fonts: [HFONT; 4],
    controls: Vec<(HWND, [i32; 4])>,
    rows: Vec<(HWND, HWND)>,
    gauges: [HWND; 2],
    readings: [HWND; 2],
    peak: Option<(Meter, Instant)>,
    outcome: HWND,
    last_hint: &'static str,
    status: HWND,
    last_meter: [(i32, i32); 2],
    pending: Option<Instant>,
    retried: bool,
    common: bool,
    pages: [Vec<HWND>; 2],
    description: HWND,
    color_value: HWND,
    picker: Option<(Kind, std::thread::JoinHandle<Option<[u8; 3]>>)>,
}

impl Drop for Panel {
    fn drop(&mut self) {
        unsafe {
            if !self.hwnd.is_invalid() {
                let _ = DestroyWindow(self.hwnd);
            }
            for font in self.fonts {
                if !font.is_invalid() {
                    let _ = DeleteObject(font.into());
                }
            }
        }
    }
}

impl Panel {
    fn child(
        &mut self,
        class: PCWSTR,
        text: &str,
        style: WINDOW_STYLE,
        id: usize,
        rect: [i32; 4],
    ) -> Result<HWND> {
        let child = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                class,
                &HSTRING::from(text),
                WS_CHILD | WS_VISIBLE | style,
                0,
                0,
                0,
                0,
                Some(self.hwnd),
                Some(HMENU(id as _)),
                None,
                None,
            )?
        };
        self.controls.push((child, rect));
        Ok(child)
    }

    fn button(&mut self, id: usize, text: &str, bounds: [i32; 4]) -> Result<HWND> {
        self.child(
            w!("BUTTON"),
            text,
            WS_TABSTOP | WINDOW_STYLE(BS_OWNERDRAW as u32),
            id,
            bounds,
        )
    }

    fn sliders(&mut self, list: [(usize, &str, &str); 3]) -> Result<()> {
        let x = 424;
        let col = WIDTH - 24 - x;
        for (order, (i, left, right)) in list.into_iter().enumerate() {
            let slider = &SLIDERS[i];
            let y = 233 + order as i32 * 88;
            let label = w!("STATIC");
            let plain = WINDOW_STYLE::default();
            self.child(label, slider.title, plain, 0, [x, y, col - 105, 25])?;
            let bar = self.child(
                TRACKBAR_CLASSW,
                slider.title,
                // 背景を親に描かせるとページの再表示時に溝とつまみまで消える。
                WS_TABSTOP | WINDOW_STYLE(TBS_NOTICKS),
                10 + i,
                [x - 10, y + 24, col + 20, 26],
            )?;
            let value = self.child(label, "", RIGHT, VALUE, [x + col - 105, y, 105, 24])?;
            self.child(label, left, plain, NOTE, [x, y + 47, 155, 23])?;
            self.child(label, right, RIGHT, NOTE, [x + col - 155, y + 47, 155, 23])?;
            unsafe {
                SendMessageW(
                    bar,
                    TBM_SETRANGE,
                    Some(WPARAM(1)),
                    Some(LPARAM(((slider.max << 16) | slider.min) as isize)),
                );
                SendMessageW(
                    bar,
                    TBM_SETPAGESIZE,
                    None,
                    Some(LPARAM(((slider.max - slider.min) / 20) as isize)),
                );
            }
            self.rows[i] = (bar, value);
        }
        Ok(())
    }

    fn create(&mut self, instance: HINSTANCE, cfg: &Preset) -> Result<()> {
        unsafe {
            InitCommonControlsEx(&INITCOMMONCONTROLSEX {
                dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_BAR_CLASSES,
            })
            .ok()?;
            let class = WNDCLASSW {
                hInstance: instance,
                lpszClassName: CLASS,
                lpfnWndProc: Some(settings_proc),
                hIcon: LoadIconW(Some(instance), PCWSTR(1 as _))?,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                hbrBackground: GetSysColorBrush(COLOR_WINDOW),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                return Err(Error::from_thread());
            }
            self.hwnd = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                CLASS,
                w!("CursorFlow の設定"),
                STYLE,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                WIDTH,
                HEIGHT,
                None,
                None,
                Some(instance),
                None,
            )?;
        }
        let label = w!("STATIC");
        let plain = WINDOW_STYLE::default();
        self.child(label, "プリセット", plain, HEADING, [25, 15, 196, 30])?;
        self.description = self.child(label, "", RIGHT, NOTE, [230, 21, 562, 24])?;
        for (i, kind) in Kind::ALL.iter().enumerate() {
            let x = 24 + 195 * (i % COLUMNS) as i32;
            let y = 55 + CARD_STEP * (i / COLUMNS) as i32;
            self.button(CARD + i, kind.name(), [x, y, 183, 108])?;
        }
        let below_cards = self.controls.len();
        self.child(label, "", OWNER_DRAW, RULE, [24, 211, 768, 1])?;
        self.button(LOCAL, "このプリセット", [24, 170, 158, 42])?;
        self.button(COMMON, "共通設定", [182, 170, 118, 42])?;
        self.child(label, "", OWNER_DRAW, RULE, [404, 234, 1, 242])?;
        self.rows = vec![(HWND::default(), HWND::default()); SLIDERS.len()];
        let start = self.controls.len();
        self.child(label, "光の色", plain, HEADING, [25, 229, 120, 32])?;
        self.color_value = self.child(label, "", RIGHT, NOTE, [200, 234, 178, 23])?;
        for (i, text) in COLOR_LABELS.into_iter().enumerate() {
            self.button(COLOR_MODE + i, text, [24, 262 + i as i32 * 34, 356, 32])?;
        }
        for (i, [r, g, b]) in PALETTE.into_iter().enumerate() {
            self.button(
                SWATCH + i,
                &format!("固定色 #{r:02X}{g:02X}{b:02X}"),
                [27 + 45 * i as i32, 401, 34, 34],
            )?;
        }
        self.button(PICK, "色を選ぶ…", [26, 441, 166, 36])?;
        self.sliders([
            (2, "補正を弱く", "補正を強く"),
            (3, "細い", "太い"),
            (4, "すぐ消える", "長く残る"),
        ])?;
        self.pages[0] = self.controls[start..].iter().map(|c| c.0).collect();
        let start = self.controls.len();
        self.child(label, "振り方を試す", plain, HEADING, [25, 229, 348, 32])?;
        let instructions = format!(
            "素早く振ると、直近 {:.2} 秒間の移動距離と振り幅を {} 秒間表示します。",
            cfg.shake.window,
            HOLD.as_secs()
        );
        self.child(label, &instructions, plain, NOTE, [26, 262, 350, 44])?;
        for (i, title) in ["移動距離", "振り幅"].into_iter().enumerate() {
            let y = 308 + i as i32 * 50;
            self.child(label, title, plain, 0, [26, y, 85, 24])?;
            self.readings[i] = self.child(label, "", RIGHT, 0, [108, y, 270, 24])?;
            self.gauges[i] = self.child(label, "", OWNER_DRAW, GAUGE + i, [26, y + 29, 352, 7])?;
        }
        self.outcome = self.child(label, "", plain, VALUE, [26, 403, 352, 46])?;
        let checkbox = WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32);
        self.child(
            w!("BUTTON"),
            "マウスを振ったときだけ軌跡を表示する",
            checkbox,
            SHAKE_ONLY,
            [26, 450, 352, 30],
        )?;
        self.child(w!("BUTTON"), "", checkbox, STARTUP, [26, 484, 352, 30])?;
        if cfg.installed {
            self.child(
                w!("BUTTON"),
                "GitHub で更新を自動的に確認する",
                checkbox,
                AUTO_UPDATE,
                [424, 484, 368, 30],
            )?;
        }
        self.sliders([
            (0, "短い距離で反応", "長い距離で反応"),
            (1, "小さく振る", "大きく振る"),
            (5, "暗くしない", "暗くする"),
        ])?;
        self.pages[1] = self.controls[start..].iter().map(|c| c.0).collect();
        self.child(label, "", OWNER_DRAW, RULE, [24, 534, 768, 1])?;
        self.status = self.child(
            label,
            "変更はすぐに反映され、自動で保存されます",
            plain,
            NOTE,
            [25, 557, 494, 24],
        )?;
        self.button(RESET, "このプリセットを初期化", [562, 549, 230, 36])?;
        for (_, rect) in &mut self.controls[below_cards..] {
            rect[1] += EXTRA;
        }
        self.page(false)?;
        self.layout(None)
    }

    fn layout(&mut self, position: Option<RECT>) -> Result<()> {
        unsafe {
            let dpi = GetDpiForWindow(self.hwnd);
            let mut monitor = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let handle = if let Some(ref r) = position {
                MonitorFromRect(r, MONITOR_DEFAULTTONEAREST)
            } else {
                MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST)
            };
            GetMonitorInfoW(handle, &mut monitor).ok()?;
            let work = monitor.rcWork;
            let mut border = RECT::default();
            AdjustWindowRectExForDpi(&mut border, STYLE, false, WINDOW_EX_STYLE::default(), dpi)?;
            let decoration = (border.right - border.left, border.bottom - border.top);
            // 低解像度と高倍率の組み合わせでも、下端のボタンを作業領域内に収める。
            let scale = (dpi as f32 / 96.)
                .min((work.right - work.left - decoration.0) as f32 / WIDTH as f32)
                .min((work.bottom - work.top - decoration.1) as f32 / HEIGHT as f32);
            let px = |v: i32| (v as f32 * scale).round() as i32;
            let (width, height) = (px(WIDTH) + decoration.0, px(HEIGHT) + decoration.1);
            let (x, y) = position.map_or(
                (
                    (work.left + work.right - width) / 2,
                    (work.top + work.bottom - height) / 2,
                ),
                |r| (r.left, r.top),
            );
            SetWindowPos(
                self.hwnd,
                None,
                x.clamp(work.left, work.right - width),
                y.clamp(work.top, work.bottom - height),
                width,
                height,
                SWP_NOACTIVATE | SWP_NOZORDER,
            )?;
            let fonts = [(16, 400), (21, 700), (14, 400), (16, 600)].map(|(height, weight)| {
                CreateFontW(
                    -px(height),
                    0,
                    0,
                    0,
                    weight,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_DEFAULT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    CLEARTYPE_QUALITY,
                    0,
                    w!("Yu Gothic UI"),
                )
            });
            for &(hwnd, [x, y, width, height]) in &self.controls {
                let font = fonts[match GetDlgCtrlID(hwnd) as usize {
                    HEADING => 1,
                    NOTE => 2,
                    VALUE | LOCAL | COMMON => 3,
                    id if (CARD..CARD + Kind::ALL.len()).contains(&id) => 3,
                    _ => 0,
                }];
                SendMessageW(
                    hwnd,
                    WM_SETFONT,
                    Some(WPARAM(font.0 as usize)),
                    Some(LPARAM(1)),
                );
                MoveWindow(hwnd, px(x), px(y), px(width), px(height), true)?;
            }
            for font in std::mem::replace(&mut self.fonts, fonts) {
                if !font.is_invalid() {
                    let _ = DeleteObject(font.into());
                }
            }
        }
        Ok(())
    }

    fn control(&self, id: usize) -> HWND {
        unsafe { GetDlgItem(Some(self.hwnd), id as i32).unwrap_or_default() }
    }

    fn mark(&self, id: usize, state: isize) {
        let h = self.control(id);
        unsafe {
            if SetWindowLongPtrW(h, GWLP_USERDATA, state) != state {
                let _ = InvalidateRect(Some(h), None, false);
            }
        }
    }

    fn page(&mut self, common: bool) -> Result<()> {
        self.common = common;
        self.peak = None;
        if common {
            self.sync_startup()?;
        }
        self.mark(LOCAL, (!common) as isize);
        self.mark(COMMON, common as isize);
        unsafe {
            for (index, controls) in self.pages.iter().enumerate() {
                for &child in controls {
                    let _ = ShowWindow(
                        child,
                        if index == common as usize {
                            SW_SHOWNA
                        } else {
                            SW_HIDE
                        },
                    );
                }
            }
            SetWindowTextW(
                self.control(RESET),
                if common {
                    w!("シェイク設定を初期化")
                } else {
                    w!("このプリセットを初期化")
                },
            )?;
        }
        Ok(())
    }

    fn sync_startup(&self) -> Result<()> {
        let checkbox = self.control(STARTUP);
        let state = startup::enabled();
        unsafe {
            let _ = EnableWindow(checkbox, state.is_ok());
            SendMessageW(
                checkbox,
                BM_SETCHECK,
                Some(WPARAM(matches!(state, Ok(true)) as usize)),
                None,
            );
            SetWindowTextW(
                checkbox,
                match state {
                    Ok(_) => w!("Windows へのサインイン時に起動する"),
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                        w!("別の CursorFlow が自動起動に登録済みです")
                    }
                    Err(_) => w!("自動起動の設定を読み取れませんでした"),
                },
            )
        }
    }

    pub fn visible(&self) -> bool {
        !self.hwnd.is_invalid() && unsafe { IsWindowVisible(self.hwnd).as_bool() }
    }

    pub fn select_from_tray(&self, kind: Kind) {
        COMMAND.set(CARD + kind as usize);
    }

    pub fn toggle_trail_from_tray(&self) {
        COMMAND.set(TOGGLE_TRAIL);
    }

    pub fn set_previews(&self, images: Vec<Vec<u8>>) {
        paint::PREVIEWS.replace(images);
        if !self.hwnd.is_invalid() {
            for i in 0..Kind::ALL.len() {
                unsafe {
                    let _ = InvalidateRect(Some(self.control(CARD + i)), None, false);
                }
            }
        }
    }

    pub fn show(&mut self, instance: HINSTANCE, cfg: &mut Preset) -> Result<()> {
        if self.hwnd.is_invalid() {
            self.create(instance, cfg)?;
        }
        self.peak = None;
        self.sync_external(cfg)?;
        if self.common {
            self.sync_startup()?;
        }
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(self.hwnd);
            let _ = SetFocus(Some(self.control(CARD + cfg.kind as usize)));
            SetTimer(Some(self.hwnd), METER, 50, None);
        }
        Ok(())
    }

    pub fn sync_external(&self, cfg: &mut Preset) -> Result<()> {
        if self.hwnd.is_invalid() {
            return Ok(());
        }
        for kind in Kind::ALL {
            self.mark(CARD + kind as usize, (kind == cfg.kind) as isize);
        }
        let [r, g, b] = cfg.rgb();
        unsafe {
            SetWindowTextW(
                self.description,
                &HSTRING::from(format!("{}　{}", cfg.kind.name(), cfg.kind.description())),
            )?;
            SetWindowTextW(
                self.color_value,
                &HSTRING::from(format!("#{r:02X}{g:02X}{b:02X}")),
            )?;
        }
        let mode = match cfg.color() {
            Color::Original => COLOR_MODE,
            Color::System => SYSTEM_COLOR,
            Color::SystemComplement => COMPLEMENT_COLOR,
            Color::Fixed(_) => FIXED_COLOR,
        };
        for id in COLOR_MODE..PICK {
            self.mark(id, (mode == id) as isize);
        }
        for (i, color) in PALETTE.into_iter().enumerate() {
            self.mark(SWATCH + i, (cfg.color() == Color::Fixed(color)) as isize);
        }
        self.mark(PICK, paint::rgb(cfg.rgb()).0 as isize);
        unsafe {
            if cfg.installed {
                SendMessageW(
                    self.control(AUTO_UPDATE),
                    BM_SETCHECK,
                    Some(WPARAM(!cfg.disable_updates as usize)),
                    None,
                );
            }
            SendMessageW(
                self.control(SHAKE_ONLY),
                BM_SETCHECK,
                Some(WPARAM(!cfg.trail.enabled as usize)),
                None,
            );
        }
        for (s, &(bar, value)) in SLIDERS.iter().zip(&self.rows) {
            let pos = s.position(cfg);
            unsafe {
                SendMessageW(bar, TBM_SETPOS, Some(WPARAM(1)), Some(LPARAM(pos as isize)));
                SetWindowTextW(value, &HSTRING::from(s.label(pos)))?;
            }
        }
        Ok(())
    }

    pub fn dialog_message(&self, msg: &MSG) -> bool {
        if self.hwnd.is_invalid() {
            return false;
        }
        unsafe {
            if msg.message == WM_KEYDOWN && GetParent(msg.hwnd).ok() == Some(self.hwnd) {
                let id = GetDlgCtrlID(msg.hwnd) as usize;
                let key = msg.wParam.0 as u16;
                let group = [
                    (CARD, Kind::ALL.len()),
                    (LOCAL, 2),
                    (COLOR_MODE, COLOR_LABELS.len()),
                    (SWATCH, PALETTE.len()),
                ]
                .into_iter()
                .find(|&(start, count)| (start..start + count).contains(&id));
                let target = if key == VK_RETURN.0 && (group.is_some() || id == PICK || id == RESET)
                {
                    Some(id)
                } else if (CARD..CARD + Kind::ALL.len()).contains(&id)
                    && (key == VK_UP.0 || key == VK_DOWN.0)
                {
                    let count = Kind::ALL.len();
                    let step = if key == VK_UP.0 {
                        count - COLUMNS
                    } else {
                        COLUMNS
                    };
                    Some(CARD + (id - CARD + step) % count)
                } else if let Some((start, count)) = group
                    && (key == VK_LEFT.0 || key == VK_RIGHT.0)
                {
                    let delta = if key == VK_LEFT.0 { count - 1 } else { 1 };
                    Some(start + (id - start + delta) % count)
                } else {
                    None
                };
                if let Some(id) = target {
                    let _ = SetFocus(Some(self.control(id)));
                    COMMAND.set(id);
                    return true;
                }
            }
            IsDialogMessageW(self.hwnd, msg).as_bool()
        }
    }

    fn command(&mut self, id: usize, cfg: &mut Preset) -> Result<bool> {
        match id {
            STARTUP => {
                let checked =
                    unsafe { SendMessageW(self.control(STARTUP), BM_GETCHECK, None, None) }.0
                        == BST_CHECKED.0 as isize;
                let message = match startup::set(checked) {
                    Ok(()) if checked => w!("自動起動をオンにしました"),
                    Ok(()) => w!("自動起動をオフにしました"),
                    Err(_) => w!("自動起動の設定を変更できませんでした"),
                };
                self.sync_startup()?;
                unsafe {
                    SetWindowTextW(self.status, message)?;
                }
                return Ok(false);
            }
            AUTO_UPDATE if cfg.installed => {
                cfg.disable_updates =
                    unsafe { SendMessageW(self.control(AUTO_UPDATE), BM_GETCHECK, None, None) }.0
                        != BST_CHECKED.0 as isize;
            }
            SHAKE_ONLY => {
                cfg.trail.enabled =
                    unsafe { SendMessageW(self.control(SHAKE_ONLY), BM_GETCHECK, None, None) }.0
                        != BST_CHECKED.0 as isize;
            }
            TOGGLE_TRAIL => cfg.trail.enabled = !cfg.trail.enabled,
            RESET => {
                if self.common {
                    cfg.reset_shake()
                } else {
                    cfg.reset_trail()
                }
            }
            LOCAL | COMMON => {
                self.page(id == COMMON)?;
                TICK.set(true);
                return Ok(false);
            }
            COLOR_MODE => cfg.set_color(Color::Original),
            SYSTEM_COLOR => cfg.set_color(Color::System),
            COMPLEMENT_COLOR => cfg.set_color(Color::SystemComplement),
            FIXED_COLOR => cfg.set_color(Color::Fixed(cfg.fixed_rgb().unwrap_or(PALETTE[0]))),
            PICK => {
                if self.picker.is_none() {
                    let hwnd = self.hwnd.0 as usize;
                    let color = cfg.rgb();
                    match std::thread::Builder::new().spawn(move || choose_color(hwnd, color)) {
                        Ok(task) => self.picker = Some((cfg.kind, task)),
                        Err(_) => unsafe {
                            SetWindowTextW(self.status, w!("色の選択画面を開けませんでした"))?;
                        },
                    }
                }
                return Ok(false);
            }
            n if (SWATCH..SWATCH + PALETTE.len()).contains(&n) => {
                cfg.set_color(Color::Fixed(PALETTE[n - SWATCH]))
            }
            n if (CARD..CARD + Kind::ALL.len()).contains(&n) => cfg.select(Kind::ALL[n - CARD]),
            _ => return Ok(false),
        }
        self.sync_external(cfg)?;
        Ok(true)
    }

    pub fn apply(&mut self, cfg: &mut Preset, path: Option<&Path>) -> Result<bool> {
        if let Some(rect) = LAYOUT.take() {
            self.layout(Some(rect))?;
        }
        let mut changed = false;
        if EDIT.take() {
            for (s, &(bar, value)) in SLIDERS.iter().zip(&self.rows) {
                unsafe {
                    let pos = SendMessageW(bar, TBM_GETPOS, None, None).0 as i32;
                    if pos != s.position(cfg) {
                        s.set(cfg, pos);
                        SetWindowTextW(value, &HSTRING::from(s.label(pos)))?;
                        changed = true;
                    }
                }
            }
        }

        if let Some((_, task)) = self.picker.as_ref()
            && task.is_finished()
            && let Some((kind, task)) = self.picker.take()
            && let Ok(Some(color)) = task.join()
        {
            let current = cfg.kind;
            cfg.select(kind);
            cfg.set_color(Color::Fixed(color));
            cfg.select(current);
            self.sync_external(cfg)?;
            changed = true;
        }
        changed |= self.command(COMMAND.take(), cfg)?;
        if changed {
            // スライダー操作中のディスク書き込みをまとめ、描画と判定には即座に反映する。
            if self.pending.is_none() && !self.status.is_invalid() {
                unsafe {
                    SetWindowTextW(self.status, w!("変更を反映しました"))?;
                }
            }
            self.pending = Some(Instant::now() + Duration::from_millis(150));
            self.retried = false;
        }
        if self
            .pending
            .is_some_and(|deadline| Instant::now() >= deadline || !self.visible())
        {
            self.flush(cfg, path, false)?;
        }
        Ok(changed)
    }

    pub fn save_before_update(&self, cfg: &Preset, path: Option<&Path>) -> bool {
        self.pending.is_none() || path.is_some_and(|p| cfg.save(p).is_ok())
    }

    pub fn flush(&mut self, cfg: &Preset, path: Option<&Path>, exiting: bool) -> Result<()> {
        if self.pending.take().is_none() {
            return Ok(());
        }
        let saved = path.map(|p| cfg.save(p));
        // 他のプロセスが共有削除を許さずにJSONを開いている間は、Windowsが置換を拒否する。
        if let Some(Err(err)) = &saved
            && matches!(err.raw_os_error(), Some(5 | 32))
            && !self.retried
            && !exiting
            && self.visible()
        {
            self.retried = true;
            self.pending = Some(Instant::now() + Duration::from_millis(250));
            return Ok(());
        }
        if !self.status.is_invalid() {
            unsafe {
                SetWindowTextW(
                    self.status,
                    if matches!(saved, Some(Ok(()))) {
                        w!("設定を保存しました")
                    } else {
                        w!("設定を保存できませんでした")
                    },
                )?;
            }
        }
        Ok(())
    }

    pub fn tick(&self) -> bool {
        TICK.take() && self.common
    }
    pub fn meter(&mut self, m: Meter, cfg: &Preset) {
        if !self.common || !self.visible() {
            return;
        }
        let now = Instant::now();
        // 別々の瞬間のピークを組み合わせない。発動したら、そのときの実測値を優先する。
        if self.peak.as_ref().is_none_or(|(old, t)| {
            now - *t >= HOLD
                || (m.locating && !old.locating)
                || (m.locating == old.locating && m.distance > old.distance)
        }) {
            self.peak = Some((m, now));
        }
        let Some((peak, _)) = &self.peak else {
            return;
        };
        for (i, (value, required)) in [
            (peak.distance, cfg.shake.threshold),
            (peak.span, cfg.shake.min_span),
        ]
        .into_iter()
        .enumerate()
        {
            let pair = (value as i32, required as i32);
            if self.last_meter[i] == pair {
                continue;
            }
            self.last_meter[i] = pair;
            let text = format!("{} px　／　目標 {} px", pair.0, pair.1);
            unsafe {
                let _ = SetWindowTextW(self.readings[i], &HSTRING::from(&text));
                let gauge = self.gauges[i];
                let percent = (value / required * 100.).clamp(0., 100.) as isize;
                if SetWindowLongPtrW(gauge, GWLP_USERDATA, percent) != percent {
                    let _ = InvalidateRect(Some(gauge), None, false);
                }
            }
        }
        let [(distance, target), (span, min_span)] = self.last_meter;
        let hint = if peak.locating {
            "カーソルを強調しました"
        } else if distance == 0 {
            "反応しすぎるときは「必要な移動距離」を右へ"
        } else if span < min_span {
            "振り幅が足りません。「最小の振り幅」を左へ。"
        } else if distance < target {
            "距離が足りません。「必要な移動距離」を左へ。"
        } else {
            "手早く方向を変えて、もう一度振ってみてください"
        };
        if hint != self.last_hint {
            unsafe {
                let _ = SetWindowTextW(self.outcome, &HSTRING::from(hint));
            }
            self.last_hint = hint;
        }
    }
}
