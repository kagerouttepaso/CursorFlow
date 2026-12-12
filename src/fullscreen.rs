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

fn fullscreen(hwnd: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool()
            || IsIconic(hwnd).as_bool()
            || GetAncestor(hwnd, GA_ROOT) != hwnd
            || hwnd == GetShellWindow()
        {
            return false;
        }
        let ex = WINDOW_EX_STYLE(GetWindowLongW(hwnd, GWL_EXSTYLE) as u32);
        if ex.contains(WS_EX_TRANSPARENT) || ex.contains(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW) {
            return false;
        }
        // 最大化時の見えない枠やタスクバーを含む外寸ではなく、実際の表示領域で判定する。
        let mut client = RECT::default();
        let mut origin = POINT::default();
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetClientRect(hwnd, &mut client).is_err()
            || !ClientToScreen(hwnd, &mut origin).as_bool()
            || !GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL), &mut monitor)
                .as_bool()
        {
            return false;
        }
        client.left = origin.x;
        client.top = origin.y;
        client.right += origin.x;
        client.bottom += origin.y;
        if !covers(client, monitor.rcMonitor) {
            return false;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let mut class = [0u16; 32];
        let length = GetClassNameW(hwnd, &mut class) as usize;
        if pid == std::process::id() || class[..length].iter().copied().eq("WorkerW".encode_utf16())
        {
            return false;
        }
        // 仮想デスクトップを切り替えても WS_VISIBLE のままのウィンドウを除く。
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            ptr::from_mut(&mut cloaked).cast(),
            size_of::<u32>() as u32,
        );
        cloaked == 0
    }
}

pub struct Watch {
    hooks: Vec<HWINEVENTHOOK>,
    active: Vec<HWND>,
    pending: Vec<HWND>,
}

impl Watch {
    pub fn new() -> Result<Self> {
        let mut watch = Self {
            hooks: vec![],
            active: vec![],
            pending: vec![],
        };
        for (from, to) in [
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
            (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE),
            (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
            (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
        ] {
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
            watch.hooks.push(hook);
        }
        Ok(watch)
    }

    pub fn paused(&self) -> bool {
        !self.active.is_empty()
    }

    // 起動時と画面構成の変更時だけ全ウィンドウを調べる。以後は変更のあったものに限定し、
    // 別モニターに全画面の動画を表示したままフォーカスを移しても停止を維持する。
    pub fn update(&mut self, rebuild: bool) -> Result<bool> {
        unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> BOOL {
            unsafe {
                (*(data.0 as *mut Vec<HWND>)).push(hwnd);
            }
            true.into()
        }
        let previous = self.paused();
        CHANGED.with_borrow_mut(|list| std::mem::swap(list, &mut self.pending));
        if rebuild {
            self.pending.clear();
            self.active.clear();
            unsafe {
                EnumWindows(
                    Some(collect),
                    LPARAM(ptr::from_mut(&mut self.pending) as isize),
                )?;
            }
        }
        for hwnd in self.pending.drain(..) {
            if fullscreen(hwnd) {
                if !self.active.contains(&hwnd) {
                    self.active.push(hwnd);
                }
            } else {
                self.active.retain(|w| *w != hwnd);
            }
        }
        Ok(previous != self.paused())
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
