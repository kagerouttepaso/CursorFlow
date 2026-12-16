//! インストール版だけがGitHubに問い合わせる。通信、確認画面、検証は描画を止めない。
mod http;
mod signature;

use serde::Deserialize;
use std::{
    env,
    ffi::OsString,
    fs::{self, File},
    io::{Read, Write},
    os::windows::{ffi::OsStringExt, fs::OpenOptionsExt},
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
};
use windows::{
    Win32::{
        Foundation::*,
        System::Registry::*,
        UI::{Controls::*, WindowsAndMessaging::*},
    },
    core::{HSTRING, PCWSTR, w},
};

pub const READY: u32 = WM_APP + 4;
pub const TIMER: usize = 4;
const CURRENT: &str = env!("CARGO_PKG_VERSION");
const MAX_SETUP: usize = 32 * 1024 * 1024;
const MANIFEST: &str = "CursorFlow-Update.json";
type Result<T> = std::result::Result<T, Failure>;

#[derive(Debug)]
enum Failure {
    Network,
    Invalid,
    Storage,
}
impl From<windows::core::Error> for Failure {
    fn from(_: windows::core::Error) -> Self {
        Self::Network
    }
}
impl From<std::io::Error> for Failure {
    fn from(_: std::io::Error) -> Self {
        Self::Storage
    }
}

pub fn installed() -> bool {
    let mut value = [0u16; 512];
    let mut bytes = size_of_val(&value) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\CursorFlow"),
            w!("InstallLocation"),
            RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY,
            None,
            Some(value.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if status != ERROR_SUCCESS || bytes <= 2 {
        return false;
    }
    let dir = PathBuf::from(OsString::from_wide(&value[..bytes as usize / 2 - 1]));
    env::current_exe().is_ok_and(|exe| exe == dir.join("CursorFlow.exe"))
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    name: String,
    digest: Option<String>,
    size: usize,
}
#[derive(Deserialize)]
struct Signed {
    payload: String,
    signature: String,
}
#[derive(Deserialize)]
struct Update {
    version: String,
    sha256: String,
    notes: String,
}

fn version(s: &str) -> Option<[u32; 3]> {
    let mut parts = s.split('.');
    let mut out = [0; 3];
    for n in &mut out {
        let part = parts.next()?;
        *n = part.parse().ok()?;
        if n.to_string() != part {
            return None;
        }
    }
    parts.next().is_none().then_some(out)
}

fn asset(tag: &str, name: &str, limit: usize) -> Result<Vec<u8>> {
    // 不明なリポジトリや任意のURLへ向かわない。タグは数値3つ、名前は固定の規則から作る。
    http::get(
        w!("github.com"),
        &format!("/kagerouttepaso/CursorFlow/releases/download/{tag}/{name}"),
        limit,
    )
}

fn latest(skip: Option<&str>) -> Result<Option<Update>> {
    let data = http::get(
        w!("api.github.com"),
        "/repos/kagerouttepaso/CursorFlow/releases/latest",
        512 * 1024,
    )?;
    check(&data, CURRENT, skip, asset)
}

fn check(
    data: &[u8],
    current: &str,
    skip: Option<&str>,
    download: impl FnOnce(&str, &str, usize) -> Result<Vec<u8>>,
) -> Result<Option<Update>> {
    let release: Release = serde_json::from_slice(data).map_err(|_| Failure::Invalid)?;
    let tag = &release.tag_name;
    let next = tag.strip_prefix('v').ok_or(Failure::Invalid)?;
    if release.draft
        || release.prerelease
        || skip == Some(next)
        || version(next).ok_or(Failure::Invalid)? <= version(current).ok_or(Failure::Invalid)?
    {
        return Ok(None);
    }
    let find = |name: &str| {
        release
            .assets
            .iter()
            .find(|a| a.name == name)
            .ok_or(Failure::Invalid)
    };
    let setup = find(&format!("CursorFlow-Setup-{next}.exe"))?;
    let manifest = find(MANIFEST)?;
    if !(1..=MAX_SETUP).contains(&setup.size) || manifest.size > 32768 {
        return Err(Failure::Invalid);
    }
    let bytes = download(tag, MANIFEST, 32768)?;
    let signed: Signed = serde_json::from_slice(&bytes).map_err(|_| Failure::Invalid)?;
    signature::verify(&signed.payload, &signed.signature)?;
    let update: Update = serde_json::from_str(&signed.payload).map_err(|_| Failure::Invalid)?;
    if update.version != next
        || setup
            .digest
            .as_deref()
            .and_then(|d| d.strip_prefix("sha256:"))
            != Some(&update.sha256)
    {
        return Err(Failure::Invalid);
    }
    Ok(Some(update))
}

fn prompt(update: &Update) -> i32 {
    let title = HSTRING::from(format!("CursorFlow {} に更新しますか？", update.version));
    let body = HSTRING::from(format!(
        "現在のバージョン　{CURRENT}\n\n{}\n\n設定を引き継ぎ、更新後に CursorFlow を再起動します。",
        update.notes
    ));
    let buttons = [
        TASKDIALOG_BUTTON {
            nButtonID: 100,
            pszButtonText: w!("はい、更新する"),
        },
        TASKDIALOG_BUTTON {
            nButtonID: 101,
            pszButtonText: w!("あとで"),
        },
        TASKDIALOG_BUTTON {
            nButtonID: 102,
            pszButtonText: w!("このバージョンはスキップ"),
        },
    ];
    let dialog = TASKDIALOGCONFIG {
        cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
        dwFlags: TDF_ALLOW_DIALOG_CANCELLATION | TDF_USE_COMMAND_LINKS_NO_ICON,
        pszWindowTitle: w!("CursorFlow の更新"),
        pszMainInstruction: PCWSTR(title.as_ptr()),
        pszContent: PCWSTR(body.as_ptr()),
        cButtons: buttons.len() as u32,
        pButtons: buttons.as_ptr(),
        nDefaultButton: 101,
        ..Default::default()
    };
    let mut id = 0;
    unsafe {
        let _ = TaskDialogIndirect(&dialog, Some(&mut id), None, None);
    }
    id
}

pub struct Installer {
    path: PathBuf,
    // 検証からプロセス生成まで、書き込み・削除を許さず同じファイルを保持する。
    _lock: File,
}

fn staging() -> Result<PathBuf> {
    Ok(env::current_exe()?.with_file_name("CursorFlow-Update.exe"))
}

// セットアップの終了直後はファイルを削除できないことがある。次回の更新時にも片付ける。
pub fn cleanup() {
    if let Ok(path) = staging() {
        let _ = fs::remove_file(path);
    }
}
impl Installer {
    fn prepare(update: Update) -> Result<Self> {
        let tag = format!("v{}", update.version);
        let name = format!("CursorFlow-Setup-{}.exe", update.version);
        let bytes = asset(&tag, &name, MAX_SETUP)?;
        Self::stage(&staging()?, &bytes, &update.sha256)
    }

    fn stage(path: &Path, bytes: &[u8], hash: &str) -> Result<Self> {
        signature::matches(bytes, hash)?;
        if path.exists() {
            fs::remove_file(path)?;
        }
        let mut file = File::options()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(path)?;
        file.write_all(bytes)?;
        drop(file);
        let lock = File::options().read(true).share_mode(1).open(path)?;
        let mut on_disk = Vec::with_capacity(bytes.len());
        (&lock)
            .take(MAX_SETUP as u64 + 1)
            .read_to_end(&mut on_disk)?;
        signature::matches(&on_disk, hash)?;
        Ok(Self {
            path: path.to_owned(),
            _lock: lock,
        })
    }

    pub fn launch(self) -> bool {
        installed()
            && Command::new(&self.path)
                .arg("/S")
                .arg(format!("/UPDATE={}", std::process::id()))
                .spawn()
                .is_ok()
    }
}

pub enum Action {
    Done,
    Skip(String),
    Install(Installer),
}

pub fn notify(text: &str) {
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            w!("CursorFlow の更新"),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}
fn run(manual: bool, skip: Option<&str>, cancel: &AtomicBool) -> Action {
    let update = latest(skip);
    if cancel.load(Ordering::Acquire) {
        return Action::Done;
    }
    let update = match update {
        Ok(Some(u)) => u,
        other => {
            if manual {
                notify(match other {
                    Ok(None) => "CursorFlow は最新の状態です。",
                    Err(Failure::Network) => {
                        "GitHub に接続できませんでした。時間をおいて再度お試しください。"
                    }
                    _ => "更新情報の署名または内容を確認できませんでした。更新は行いません。",
                });
            }
            return Action::Done;
        }
    };
    match prompt(&update) {
        100 => match Installer::prepare(update) {
            Ok(file) => Action::Install(file),
            Err(err) => {
                notify(match err {
                    Failure::Invalid => {
                        "ダウンロードしたファイルが署名済みの更新情報と一致しません。更新を中止しました。"
                    }
                    Failure::Network => {
                        "更新をダウンロードできませんでした。時間をおいて再度お試しください。"
                    }
                    Failure::Storage => {
                        "セットアップを保存できませんでした。空き容量とアクセス権を確認してください。"
                    }
                });
                Action::Done
            }
        },
        102 => Action::Skip(update.version),
        _ => Action::Done,
    }
}

#[derive(Default)]
pub struct Updater {
    job: Option<Receiver<Action>>,
    automatic: Option<Arc<AtomicBool>>,
}

impl Updater {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    pub fn schedule(&mut self, hwnd: HWND, cfg: &crate::config::Preset) {
        if !cfg.installed {
            return;
        }
        if cfg.disable_updates {
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER);
            }
            if let Some(cancel) = &self.automatic {
                cancel.store(true, Ordering::Release);
            }
        } else {
            unsafe {
                SetTimer(Some(hwnd), TIMER, 86_400_000, None);
            }
            self.start(hwnd, cfg, false);
        }
    }

    pub fn start(&mut self, hwnd: HWND, cfg: &crate::config::Preset, manual: bool) {
        if self.busy() || !cfg.installed || (!manual && cfg.disable_updates) {
            return;
        }
        let skip = if manual {
            None
        } else {
            cfg.skipped_version.clone()
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.automatic = (!manual).then(|| cancel.clone());
        let (tx, rx) = mpsc::channel();
        let target = hwnd.0 as usize;
        if std::thread::Builder::new()
            .spawn(move || {
                let action = run(manual, skip.as_deref(), &cancel);
                if tx.send(action).is_ok() {
                    unsafe {
                        let _ = PostMessageW(Some(HWND(target as _)), READY, WPARAM(0), LPARAM(0));
                    }
                }
            })
            .is_ok()
        {
            self.job = Some(rx);
        } else if manual {
            notify("更新の確認を開始できませんでした。");
        }
    }

    pub fn finish(&mut self) -> Option<Action> {
        let action = self.job.as_ref()?.try_recv().ok()?;
        self.job = None;
        self.automatic = None;
        Some(action)
    }
}

#[cfg(test)]
mod tests;
