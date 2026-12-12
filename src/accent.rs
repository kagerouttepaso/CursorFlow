use windows::{
    Foundation::TypedEventHandler,
    UI::ViewManagement::{UIColorType, UISettings},
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        Graphics::Gdi::{COLOR_HIGHLIGHT, GetSysColor},
        System::WinRT::{RO_INIT_SINGLETHREADED, RoInitialize, RoUninitialize},
        UI::WindowsAndMessaging::{PostMessageW, WM_APP},
    },
};
pub const CHANGED: u32 = WM_APP + 3;

// Windowsの配色変更を通知で受ける。描画のたびにOSには問い合わせない。
pub struct Accent {
    settings: Option<UISettings>,
    token: Option<i64>,
    initialized: bool,
}

impl Accent {
    pub fn watch(hwnd: HWND) -> Self {
        let initialized = unsafe { RoInitialize(RO_INIT_SINGLETHREADED) }.is_ok();
        let settings = UISettings::new().ok();
        let handle = hwnd.0 as usize;
        let token = settings.as_ref().and_then(|s| {
            s.ColorValuesChanged(&TypedEventHandler::new(move |_, _| {
                // イベントのスレッドでは一切の画面・設定データを参照しない。
                unsafe {
                    let _ = PostMessageW(Some(HWND(handle as _)), CHANGED, WPARAM(0), LPARAM(0));
                }
                Ok(())
            }))
            .ok()
        });
        Self {
            settings,
            token,
            initialized,
        }
    }

    pub fn rgb(&self) -> [u8; 3] {
        if let Some(color) = self
            .settings
            .as_ref()
            .and_then(|s| s.GetColorValue(UIColorType::Accent).ok())
        {
            return [color.R, color.G, color.B];
        }
        // WinRTを使えない端末ではWindowsの選択色を使う。
        let [r, g, b, _] = unsafe { GetSysColor(COLOR_HIGHLIGHT) }.to_le_bytes();
        [r, g, b]
    }
}
impl Drop for Accent {
    fn drop(&mut self) {
        if let Some(settings) = self.settings.take()
            && let Some(token) = self.token
        {
            let _ = settings.RemoveColorValuesChanged(token);
        }
        if self.initialized {
            unsafe { RoUninitialize() };
        }
    }
}
