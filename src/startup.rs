use std::{env, io, os::windows::ffi::OsStrExt};
use windows::{
    Win32::{Foundation::*, System::Registry::*},
    core::{PCWSTR, w},
};

// インストーラーの登録と同じ値を読む。設定ファイルには実行パスやオン・オフを複製しない。
const RUN: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const NAME: PCWSTR = w!("CursorFlow");
// Run のコマンド長の上限に終端の NUL を加える。
const CAPACITY: usize = 260 + 1;

fn command() -> io::Result<Vec<u16>> {
    let path = env::current_exe()?;
    let mut value = vec![b'"' as u16];
    value.extend(path.as_os_str().encode_wide());
    value.extend([b'"' as u16, 0]);
    if value.len() > CAPACITY {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(value)
}

fn check(result: WIN32_ERROR) -> io::Result<()> {
    if result == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(result.0 as i32))
    }
}

fn registered(command: &[u16]) -> io::Result<bool> {
    let mut value = [0u16; CAPACITY];
    let mut bytes = size_of_val(&value) as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN,
            NAME,
            RRF_RT_REG_SZ,
            None,
            Some(value.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if result == ERROR_FILE_NOT_FOUND {
        return Ok(false);
    }
    check(result)?;
    // 別フォルダーのポータブル版など、他の実行ファイルの登録を変更しない。
    if bytes as usize != size_of_val(command) || &value[..command.len()] != command {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    Ok(true)
}

pub fn enabled() -> io::Result<bool> {
    registered(&command()?)
}

pub fn set(enabled: bool) -> io::Result<()> {
    let command = command()?;
    if registered(&command)? == enabled {
        return Ok(());
    }
    unsafe {
        if enabled {
            check(RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN,
                NAME,
                REG_SZ.0,
                Some(command.as_ptr().cast()),
                size_of_val(command.as_slice()) as u32,
            ))
        } else {
            check(RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, NAME))
        }
    }
}
