use std::{cell::RefCell, mem::size_of, ptr};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{
            Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
            Gdi::*,
        },
        UI::{Accessibility::*, WindowsAndMessaging::*},
    },
    core::{BOOL, Error, Result},
};

// 非同期の WinEvent は登録したスレッドのメッセージ処理で届く。
// 1 回の処理中に同じウィンドウへの通知が続いても、確認は最後の状態だけでよい。
thread_local! {static CHANGED:RefCell<Vec<HWND>>=const {RefCell::new(Vec::new())};}

unsafe extern "system" fn changed(
    _: HWINEVENTHOOK,
    _: u32,
    hwnd: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    if object != OBJID_WINDOW.0 || child != 0 || hwnd.is_invalid() {
        return;
    }
    CHANGED.with_borrow_mut(|list| {
        if !list.contains(&hwnd) {
            list.push(hwnd);
        }
    });
}

fn covers(client: RECT, monitor: RECT) -> bool {
    client.left <= monitor.left
        && client.top <= monitor.top
        && client.right >= monitor.right
        && client.bottom >= monitor.bottom
}

// 一つのウィンドウが複数画面を覆う場合も、完全に覆われた画面だけを対象にする。
fn fullscreen(hwnd: HWND, monitors: &[RECT]) -> Option<RECT> {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool()
            || IsIconic(hwnd).as_bool()
            || GetAncestor(hwnd, GA_ROOT) != hwnd
            || hwnd == GetShellWindow()
        {
            return None;
        }
        let ex = WINDOW_EX_STYLE(GetWindowLongW(hwnd, GWL_EXSTYLE) as u32);
        if ex.contains(WS_EX_TRANSPARENT) || ex.contains(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW) {
            return None;
        }
        // 最大化時の見えない枠を含めず、表示領域をデスクトップ座標にそろえる。
        let mut client = RECT::default();
        let mut origin = POINT::default();
        GetClientRect(hwnd, &mut client).ok()?;
        if !ClientToScreen(hwnd, &mut origin).as_bool() {
            return None;
        }
        client.left = origin.x;
        client.top = origin.y;
        client.right += origin.x;
        client.bottom += origin.y;
        if !monitors.iter().any(|&m| covers(client, m)) {
            return None;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let mut class = [0u16; 32];
        let length = GetClassNameW(hwnd, &mut class) as usize;
        if pid == std::process::id() || class[..length].iter().copied().eq("WorkerW".encode_utf16())
        {
            return None;
        }
        // 仮想デスクトップを切り替えても WS_VISIBLE のままのウィンドウを除く。
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            ptr::from_mut(&mut cloaked).cast(),
            size_of::<u32>() as u32,
        );
        (cloaked == 0).then_some(client)
    }
}

fn monitors() -> Result<Vec<RECT>> {
    unsafe extern "system" fn collect(_: HMONITOR, _: HDC, r: *mut RECT, data: LPARAM) -> BOOL {
        unsafe {
            (*(data.0 as *mut Vec<RECT>)).push(*r);
        }
        true.into()
    }
    let mut areas = Vec::<RECT>::new();
    unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(collect),
            LPARAM(ptr::from_mut(&mut areas) as isize),
        )
        .ok()?;
    }
    Ok(areas)
}

#[derive(Default)]
struct Coverage {
    monitors: Vec<RECT>,
    windows: Vec<(HWND, RECT)>,
    paused: Vec<RECT>,
}
impl Coverage {
    fn set(&mut self, hwnd: HWND, rect: Option<RECT>) -> bool {
        let index = self.windows.iter().position(|(h, _)| *h == hwnd);
        match (index, rect) {
            (None, None) => return false,
            (Some(i), None) => {
                self.windows.swap_remove(i);
            }
            (None, Some(r)) => self.windows.push((hwnd, r)),
            (Some(i), Some(r)) => {
                if self.windows[i].1 == r {
                    return false;
                }
                self.windows[i].1 = r;
            }
        }
        true
    }
    fn refresh(&mut self) {
        self.paused.clear();
        self.paused.extend(
            self.monitors
                .iter()
                .copied()
                .filter(|&area| self.windows.iter().any(|&(_, r)| covers(r, area))),
        );
    }

    fn all_paused(&self) -> bool {
        !self.monitors.is_empty() && self.paused.len() == self.monitors.len()
    }
}

pub struct Watch {
    hooks: Vec<HWINEVENTHOOK>,
    coverage: Coverage,
    pending: Vec<HWND>,
    asleep: bool,
}

impl Watch {
    pub fn new() -> Result<Self> {
        let mut watch = Self {
            hooks: vec![],
            coverage: Coverage::default(),
            pending: vec![],
            asleep: false,
        };
        watch.listen()?;
        Ok(watch)
    }

    fn listen(&mut self) -> Result<()> {
        for (from, to) in [
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
            (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE),
            (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
            (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
        ] {
            if !crate::bench::hooks() {
                break;
            }
            let hook = unsafe {
                SetWinEventHook(
                    from,
                    to,
                    None,
                    Some(changed),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                )
            };
            if hook.is_invalid() {
                return Err(Error::from_thread());
            }
            self.hooks.push(hook);
        }
        Ok(())
    }

    pub fn asleep(&self) -> bool {
        self.asleep
    }

    // ウィンドウやカーソルの位置の通知は、ほかのアプリの操作でも絶えず届く。
    // 何も描いていない間は登録を外し、マウスを止めている間は一度も起こされないようにする。
    pub fn sleep(&mut self) {
        for hook in self.hooks.drain(..) {
            unsafe {
                let _ = UnhookWinEvent(hook);
            }
        }
        self.asleep = true;
    }

    // 登録を戻し、外していた間の変化を全ウィンドウから調べ直す。
    // 戻り値は、休止する画面が変わったかどうか。
    pub fn wake(&mut self) -> Result<bool> {
        self.listen()?;
        self.asleep = false;
        let before = self.coverage.paused.clone();
        self.update(true)?;
        Ok(self.coverage.paused != before)
    }

    pub fn monitors(&self) -> &[RECT] {
        &self.coverage.monitors
    }

    pub fn paused(&self) -> &[RECT] {
        &self.coverage.paused
    }

    pub fn all_paused(&self) -> bool {
        self.coverage.all_paused()
    }

    // 画面構成を再取得するときだけ全ウィンドウを調べ、通常は変更のあったものだけ更新する。
    pub fn update(&mut self, rebuild: bool) -> Result<bool> {
        unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> BOOL {
            unsafe {
                (*(data.0 as *mut Vec<HWND>)).push(hwnd);
            }
            true.into()
        }
        let mut changed = rebuild;
        CHANGED.with_borrow_mut(|list| std::mem::swap(list, &mut self.pending));
        if rebuild {
            self.pending.clear();
            self.coverage.monitors = monitors()?;
            self.coverage.windows.clear();
            unsafe {
                EnumWindows(
                    Some(collect),
                    LPARAM(ptr::from_mut(&mut self.pending) as isize),
                )?;
            }
        }
        for hwnd in self.pending.drain(..) {
            let client = fullscreen(hwnd, &self.coverage.monitors);
            changed |= self.coverage.set(hwnd, client);
        }
        if changed {
            self.coverage.refresh();
        }
        Ok(changed)
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        for &hook in &self.hooks {
            unsafe {
                let _ = UnhookWinEvent(hook);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn moving_closing_and_spanning_fullscreen_windows_only_pause_covered_displays() {
        let left = RECT {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1080,
        };
        let right = RECT {
            left: 0,
            right: 2560,
            ..left
        };
        let mut state = Coverage {
            monitors: vec![left, right],
            ..Default::default()
        };
        let one = HWND(ptr::without_provenance_mut(1));
        let two = HWND(ptr::without_provenance_mut(2));
        state.set(one, Some(left));
        state.set(two, Some(left));
        state.refresh();
        assert_eq!(state.paused, [left]);
        assert!(!state.all_paused());
        state.set(two, None);
        state.refresh();
        assert_eq!(state.paused, [left]);
        state.set(one, Some(right));
        state.refresh();
        assert_eq!(state.paused, [right]);
        state.set(two, Some(left));
        state.refresh();
        assert!(state.all_paused());
        state.set(two, None);
        state.set(
            one,
            Some(RECT {
                left: left.left,
                ..right
            }),
        );
        state.refresh();
        assert!(state.all_paused());
        state.set(one, None);
        state.refresh();
        assert!(state.paused.is_empty());
        assert!(!state.all_paused());
    }

    #[test]
    fn requires_the_entire_monitor_including_the_taskbar_area() {
        let monitor = RECT {
            left: -1920,
            top: -400,
            right: 0,
            bottom: 680,
        };
        assert!(covers(monitor, monitor));
        assert!(covers(
            RECT {
                right: 2560,
                ..monitor
            },
            monitor
        ));
        assert!(!covers(
            RECT {
                bottom: 640,
                ..monitor
            },
            monitor
        ));
        assert!(!covers(
            RECT {
                left: -960,
                ..monitor
            },
            monitor
        ));
        assert!(!covers(
            RECT {
                top: -399,
                ..monitor
            },
            monitor
        ));
    }
}
