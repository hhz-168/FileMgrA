//! Client side of the daemon: named-pipe IPC and on-demand UAC launch.
//!
//! [`ensure_daemon`] implements the "start on first search" contract:
//! 1. Ping the pipe; if a daemon answers, reuse it (no UAC).
//! 2. Otherwise launch `filemgr-searchd.exe` elevated via
//!    `ShellExecuteExW("runas")`, which triggers UAC.
//! 3. Poll the pipe until the new daemon is serving (or report an error).

#![cfg(windows)]

use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, HANDLE, HWND};
use windows::Win32::UI::Shell::{
    SEE_MASK_NOCLOSEPROCESS, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW,
};
use windows::core::PCWSTR;

use crate::protocol::{
    DEFAULT_PIPE_NAME, PongInfo, Request, Response, SearchQuery, SearchResponse, StatusInfo,
};
use crate::win::{err_code, to_wide};

const ERROR_FILE_NOT_FOUND: i32 = 2;
const ERROR_PIPE_BUSY: i32 = 231;

fn open_pipe(pipe_name: &str, timeout: Duration) -> Result<File, String> {
    let deadline = Instant::now() + timeout;
    loop {
        match OpenOptions::new().read(true).write(true).open(pipe_name) {
            Ok(file) => return Ok(file),
            Err(err) => {
                let raw = err.raw_os_error().unwrap_or(0);
                if raw == ERROR_PIPE_BUSY && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(30));
                    continue;
                }
                if raw == ERROR_FILE_NOT_FOUND {
                    return Err("搜尋服務未執行".to_string());
                }
                return Err(format!("無法連線到搜尋服務（錯誤碼 {raw}）"));
            }
        }
    }
}

/// Send one request over the pipe and read one JSON-line response.
pub fn send_request(pipe_name: &str, request: &Request) -> Result<Response, String> {
    let file = open_pipe(pipe_name, Duration::from_secs(2))?;
    send_on_file(file, request)
}

fn send_on_file(file: File, request: &Request) -> Result<Response, String> {
    let read_file = file
        .try_clone()
        .map_err(|e| format!("無法複製管道控制代碼: {e}"))?;
    let mut reader = BufReader::new(read_file);
    let mut writer = file;

    let mut payload = serde_json::to_string(request).map_err(|e| format!("序列化請求失敗: {e}"))?;
    payload.push('\n');
    writer
        .write_all(payload.as_bytes())
        .map_err(|e| format!("寫入管道失敗: {e}"))?;
    let _ = writer.flush();

    let mut line = String::new();
    let n = reader
        .read_line(&mut line)
        .map_err(|e| format!("讀取回應失敗: {e}"))?;
    if n == 0 {
        return Err("搜尋服務未回應即關閉連線".to_string());
    }
    serde_json::from_str::<Response>(line.trim()).map_err(|e| format!("解析回應失敗: {e}"))
}

/// Probe the daemon without launching it.
pub fn ping_with_connect_timeout(pipe_name: &str, timeout: Duration) -> Result<PongInfo, String> {
    let file = open_pipe(pipe_name, timeout)?;
    let response = send_on_file(file, &Request::Ping)?;
    if !response.ok {
        return Err(response.error.unwrap_or_else(|| "Ping 失敗".into()));
    }
    response.pong.ok_or_else(|| "搜尋服務未回傳 Pong".into())
}

/// Probe the daemon on the default pipe without launching it.
pub fn ping() -> Result<PongInfo, String> {
    ping_with_connect_timeout(DEFAULT_PIPE_NAME, Duration::from_millis(400))
}

/// Send a search query to the default daemon (it must already be running).
pub fn search(query: &SearchQuery) -> Result<SearchResponse, String> {
    let response = send_request(DEFAULT_PIPE_NAME, &Request::Search(query.clone()))?;
    if !response.ok {
        return Err(response.error.unwrap_or_else(|| "搜尋失敗".into()));
    }
    response.search.ok_or_else(|| "搜尋服務未回傳結果".into())
}

/// Query daemon status (daemon must already be running).
pub fn status() -> Result<StatusInfo, String> {
    let response = send_request(DEFAULT_PIPE_NAME, &Request::Status)?;
    if !response.ok {
        return Err(response.error.unwrap_or_else(|| "取得狀態失敗".into()));
    }
    response.status.ok_or_else(|| "搜尋服務未回傳狀態".into())
}

/// Launch `exe_path` with the `runas` verb (UAC elevation).
fn launch_elevated(exe_path: &Path, args: &str) -> Result<(), String> {
    let exe_wide = to_wide(&exe_path.to_string_lossy());
    let verb_wide = to_wide("runas");
    let params_wide = to_wide(args);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        hwnd: HWND::default(),
        lpVerb: PCWSTR(verb_wide.as_ptr()),
        lpFile: PCWSTR(exe_wide.as_ptr()),
        lpParameters: PCWSTR(params_wide.as_ptr()),
        lpDirectory: PCWSTR::null(),
        nShow: 1,
        ..Default::default()
    };
    unsafe {
        match ShellExecuteExW(&mut info) {
            Ok(()) => {
                if !info.hProcess.0.is_null() && info.hProcess != HANDLE::default() {
                    let _ = CloseHandle(info.hProcess);
                }
                Ok(())
            }
            Err(err) => {
                let code = err_code(&err);
                if code == ERROR_CANCELLED.0 {
                    Err("使用者取消了 UAC 提權，無法啟動搜尋服務".to_string())
                } else {
                    Err(format!("啟動搜尋服務失敗（錯誤碼 {code}）"))
                }
            }
        }
    }
}

/// Ensure the daemon is running: reuse an existing instance, otherwise launch
/// `daemon_exe` elevated and wait until it answers on the pipe.
pub fn ensure_daemon(
    daemon_exe: &Path,
    pipe_name: &str,
    wait_timeout: Duration,
) -> Result<PongInfo, String> {
    if let Ok(pong) = ping_with_connect_timeout(pipe_name, Duration::from_millis(250)) {
        return Ok(pong);
    }
    if !daemon_exe.is_file() {
        return Err(format!("找不到搜尋服務程式: {}", daemon_exe.display()));
    }
    launch_elevated(daemon_exe, "--daemon")?;

    let deadline = Instant::now() + wait_timeout;
    loop {
        if let Ok(pong) = ping_with_connect_timeout(pipe_name, Duration::from_millis(250)) {
            return Ok(pong);
        }
        if Instant::now() >= deadline {
            return Err("搜尋服務啟動逾時（UAC 已確認但服務未在時限內就緒）".to_string());
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}
