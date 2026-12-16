//! 更新の通信はワーカー内だけで完結させる。認証情報やアプリの設定は送らない。
use super::{Failure, Result};
use std::{
    ffi::c_void,
    ptr,
    time::{Duration, Instant},
};
use windows::{
    Win32::Networking::WinHttp::*,
    core::{HSTRING, PCWSTR, w},
};

struct Handle(*mut c_void);
impl Handle {
    fn new(p: *mut c_void) -> Result<Self> {
        if p.is_null() {
            Err(Failure::Network)
        } else {
            Ok(Self(p))
        }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

pub(super) fn get(host: PCWSTR, path: &str, limit: usize) -> Result<Vec<u8>> {
    let start = Instant::now();
    unsafe {
        let session = Handle::new(WinHttpOpen(
            w!("CursorFlow"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            None,
            None,
            0,
        ))?;
        WinHttpSetTimeouts(session.0, 5000, 8000, 8000, 15000)?;
        let connection = Handle::new(WinHttpConnect(session.0, host, 443, 0))?;
        let request = Handle::new(WinHttpOpenRequest(
            connection.0,
            w!("GET"),
            &HSTRING::from(path),
            None,
            None,
            ptr::null(),
            WINHTTP_FLAG_SECURE | WINHTTP_FLAG_REFRESH,
        ))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(request.0, ptr::null_mut())?;
        let mut status = 0u32;
        let mut len = 4;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            None,
            Some(ptr::from_mut(&mut status).cast()),
            &mut len,
            ptr::null_mut(),
        )?;
        if status != 200 {
            return Err(Failure::Network);
        }
        let mut out = Vec::new();
        let mut buf = [0u8; 16384];
        loop {
            let mut n = 0;
            WinHttpReadData(request.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n)?;
            if n == 0 {
                return Ok(out);
            }
            if out.len() + n as usize > limit || start.elapsed() > Duration::from_secs(90) {
                return Err(Failure::Network);
            }
            out.extend_from_slice(&buf[..n as usize]);
        }
    }
}
