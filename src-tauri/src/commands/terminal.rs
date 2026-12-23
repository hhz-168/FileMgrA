//! Shell panel 後端：PTY 終端機（portable-pty）與 Serial COM port（serialport）。
//! 每個分頁一個 session，以 id 識別；輸出經 `terminal-output` 事件串流到前端
//! （base64 編碼、批次送出避免大量輸出卡 UI），結束時送 `terminal-exit`。

use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use base64::Engine;
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use crate::error::{AppError, AppResult};

enum SessionKind {
    Pty {
        writer: Box<dyn Write + Send>,
        master: Box<dyn MasterPty + Send>,
        child: Box<dyn Child + Send + Sync>,
    },
    Serial {
        writer: Box<dyn serialport::SerialPort>,
        log: Arc<Mutex<Option<SerialLog>>>,
        send_cancel: Arc<AtomicBool>,
    },
}

#[derive(Default)]
pub struct TerminalState {
    sessions: Mutex<HashMap<String, SessionKind>>,
}

impl TerminalState {
    /// 關閉全部 session（app 結束時呼叫）
    pub fn kill_all(&self) {
        let sessions: Vec<SessionKind> = {
            let mut map = self.sessions.lock().unwrap();
            map.drain().map(|(_, v)| v).collect()
        };
        for session in sessions {
            close_session(session);
        }
    }
}

fn close_session(session: SessionKind) {
    match session {
        SessionKind::Pty { mut child, .. } => {
            let _ = child.kill();
            let _ = child.wait();
        }
        SessionKind::Serial { writer, send_cancel, .. } => {
            send_cancel.store(true, Ordering::Relaxed);
            drop(writer);
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct OutputEvent {
    id: String,
    /// base64 編碼的原始 bytes（終端機輸出不保證是合法 UTF-8 分段）
    data: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ExitEvent {
    id: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SerialPortInfo {
    pub name: String,
    pub description: String,
}

pub struct SerialLog {
    file: std::fs::File,
    timestamps: bool,
    at_line_start: bool,
}

fn log_timestamp() -> String {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::System::SystemInformation::GetLocalTime;
        let t = unsafe { GetLocalTime() };
        format!(
            "[{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}] ",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
        )
    }
    #[cfg(not(target_os = "windows"))]
    {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        let secs = now.as_secs() % 86400;
        format!(
            "[{:02}:{:02}:{:02}.{:03} UTC] ",
            secs / 3600,
            (secs / 60) % 60,
            secs % 60,
            now.subsec_millis()
        )
    }
}

impl SerialLog {
    fn write_chunk(&mut self, chunk: &[u8]) {
        if !self.timestamps {
            let _ = self.file.write_all(chunk);
            let _ = self.file.flush();
            return;
        }
        for &byte in chunk {
            if self.at_line_start {
                let _ = self.file.write_all(log_timestamp().as_bytes());
                self.at_line_start = false;
            }
            let _ = self.file.write_all(&[byte]);
            if byte == b'\n' {
                self.at_line_start = true;
            }
        }
        let _ = self.file.flush();
    }
}

/// 讀取迴圈：累積到 16KB 或 8ms 就送出一批，避免逐 byte 發事件。
/// 讀取與送出分兩個執行緒：PTY reader 是 blocking read，沒有 timeout，
/// 若在同一個迴圈裡靠「下一次 read 時檢查 elapsed」決定 flush，
/// 快速 shell（如 Linux bash）在 8ms 內送完 prompt 後安靜下來，
/// prompt 就會卡在 pending 裡直到下一次輸出——畫面看起來像游標跑到下一行
/// （Enter 的換行先送出、新 prompt 還沒送）。送出執行緒用 recv_timeout
/// 保證串流安靜 8ms 後一定 flush。
fn spawn_reader<R: Read + Send + 'static>(app: AppHandle, id: String, reader: R) {
    spawn_reader_with_log(app, id, reader, None);
}

fn spawn_reader_with_log<R: Read + Send + 'static>(
    app: AppHandle,
    id: String,
    mut reader: R,
    log: Option<Arc<Mutex<Option<SerialLog>>>>,
) {
    let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if tx.send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
                // Serial reader 有設 read timeout：逾時不是結束，繼續等資料
                Err(err) if err.kind() == std::io::ErrorKind::TimedOut => continue,
                Err(_) => break,
            }
        }
    });
    std::thread::spawn(move || {
        let mut pending: Vec<u8> = Vec::new();
        let mut last_flush = Instant::now();
        loop {
            match rx.recv_timeout(Duration::from_millis(8)) {
                Ok(chunk) => {
                    if let Some(log) = &log {
                        if let Ok(mut guard) = log.lock() {
                            if let Some(state) = guard.as_mut() {
                                state.write_chunk(&chunk);
                            }
                        }
                    }
                    pending.extend_from_slice(&chunk);
                    if pending.len() >= 16 * 1024 || last_flush.elapsed() >= Duration::from_millis(8)
                    {
                        flush(&app, &id, &mut pending);
                        last_flush = Instant::now();
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    if !pending.is_empty() {
                        flush(&app, &id, &mut pending);
                        last_flush = Instant::now();
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        if !pending.is_empty() {
            flush(&app, &id, &mut pending);
        }
        let _ = app.emit("terminal-exit", ExitEvent { id });
    });
}

fn flush(app: &AppHandle, id: &str, pending: &mut Vec<u8>) {
    let data = base64::engine::general_purpose::STANDARD.encode(&pending);
    pending.clear();
    let _ = app.emit(
        "terminal-output",
        OutputEvent {
            id: id.to_string(),
            data,
        },
    );
}

/// Shell profile（VS Code 式）：前端只傳 id，實際指令由後端偵測結果決定。
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShellProfile {
    pub id: String,
    pub label: String,
    /// 是否可「以系統管理員身分開啟」（僅 Windows 的 PowerShell/cmd）
    pub can_elevate: bool,
}

#[derive(Clone)]
struct ProfileDef {
    id: String,
    label: String,
    program: String,
    args: Vec<String>,
    env: Vec<(String, String)>,
    can_elevate: bool,
    /// WSL 發行版名稱（cwd 需經 `wsl.exe --cd` 傳入）
    wsl_distro: Option<String>,
}

impl ProfileDef {
    fn to_public(&self) -> ShellProfile {
        ShellProfile {
            id: self.id.clone(),
            label: self.label.clone(),
            can_elevate: self.can_elevate,
        }
    }
}

#[cfg(target_os = "windows")]
fn find_on_path(name: &str) -> Option<std::path::PathBuf> {
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

#[cfg(target_os = "windows")]
fn system32() -> std::path::PathBuf {
    let root = std::env::var_os("SystemRoot")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"));
    root.join("System32")
}

/// `wsl.exe -l -q` 輸出為 UTF-16LE，逐行一個發行版名稱。
#[cfg(target_os = "windows")]
fn decode_utf16le(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    String::from_utf16_lossy(&units)
}

#[cfg(target_os = "windows")]
fn wsl_distros(wsl_exe: &std::path::Path) -> Vec<String> {
    let Ok(output) = std::process::Command::new(wsl_exe)
        .args(["-l", "-q"])
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    decode_utf16le(&output.stdout)
        .lines()
        .map(|line| line.trim().trim_matches('\u{feff}').trim().to_string())
        .filter(|line| !line.is_empty())
        .collect()
}

fn detect_profiles() -> Vec<ProfileDef> {
    let mut profiles: Vec<ProfileDef> = Vec::new();
    #[cfg(target_os = "windows")]
    {
        // PowerShell 7（pwsh）：PATH 或標準安裝路徑
        let pwsh = find_on_path("pwsh.exe").or_else(|| {
            let candidate = std::path::PathBuf::from(r"C:\Program Files\PowerShell\7\pwsh.exe");
            candidate.is_file().then_some(candidate)
        });
        if let Some(path) = pwsh {
            profiles.push(ProfileDef {
                id: "pwsh".into(),
                label: "PowerShell".into(),
                program: path.to_string_lossy().into_owned(),
                args: vec!["-NoLogo".into()],
                env: Vec::new(),
                can_elevate: true,
                wsl_distro: None,
            });
        }
        // Windows PowerShell（內建）
        let powershell = system32().join(r"WindowsPowerShell\v1.0\powershell.exe");
        if powershell.is_file() {
            profiles.push(ProfileDef {
                id: "powershell".into(),
                label: "Windows PowerShell".into(),
                program: powershell.to_string_lossy().into_owned(),
                args: vec!["-NoLogo".into()],
                env: Vec::new(),
                can_elevate: true,
                wsl_distro: None,
            });
        }
        // 命令提示字元（cmd）：chcp 65001 避免中文亂碼
        let cmd = system32().join("cmd.exe");
        if cmd.is_file() {
            profiles.push(ProfileDef {
                id: "cmd".into(),
                label: "Command Prompt".into(),
                program: cmd.to_string_lossy().into_owned(),
                args: vec!["/K".into(), "chcp 65001 >nul".into()],
                env: Vec::new(),
                can_elevate: true,
                wsl_distro: None,
            });
        }
        // Git Bash（有裝才出現）
        let git_bash_candidates = [
            std::path::PathBuf::from(r"C:\Program Files\Git\bin\bash.exe"),
            std::path::PathBuf::from(r"C:\Program Files (x86)\Git\bin\bash.exe"),
            std::env::var_os("LOCALAPPDATA")
                .map(|dir| std::path::PathBuf::from(dir).join(r"Programs\Git\bin\bash.exe"))
                .unwrap_or_default(),
        ];
        if let Some(path) = git_bash_candidates.iter().find(|p| p.is_file()) {
            profiles.push(ProfileDef {
                id: "git-bash".into(),
                label: "Git Bash".into(),
                program: path.to_string_lossy().into_owned(),
                args: vec!["--login".into(), "-i".into()],
                env: Vec::new(),
                can_elevate: false,
                wsl_distro: None,
            });
        }
        // WSL 各發行版
        let wsl = system32().join("wsl.exe");
        if wsl.is_file() {
            for distro in wsl_distros(&wsl) {
                profiles.push(ProfileDef {
                    id: format!("wsl:{distro}"),
                    label: format!("WSL: {distro}"),
                    program: wsl.to_string_lossy().into_owned(),
                    args: vec!["-d".into(), distro.clone()],
                    env: Vec::new(),
                    can_elevate: false,
                    wsl_distro: Some(distro),
                });
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        // $SHELL 優先，其次常見 shell（有裝才列），以名稱去重
        let mut seen: Vec<String> = Vec::new();
        let mut candidates: Vec<String> = Vec::new();
        if let Ok(shell) = std::env::var("SHELL") {
            if !shell.is_empty() {
                candidates.push(shell);
            }
        }
        for name in ["zsh", "bash", "fish", "sh"] {
            for dir in ["/bin", "/usr/bin", "/usr/local/bin", "/opt/homebrew/bin"] {
                candidates.push(format!("{dir}/{name}"));
            }
        }
        for path in candidates {
            if !std::path::Path::new(&path).is_file() {
                continue;
            }
            let name = path.rsplit('/').next().unwrap_or(&path).to_string();
            if seen.contains(&name) {
                continue;
            }
            seen.push(name.clone());
            profiles.push(ProfileDef {
                id: format!("unix:{name}"),
                label: name,
                program: path,
                args: vec!["-l".into()],
                env: Vec::new(),
                can_elevate: false,
                wsl_distro: None,
            });
        }
        if profiles.is_empty() {
            profiles.push(ProfileDef {
                id: "unix:sh".into(),
                label: "sh".into(),
                program: "/bin/sh".into(),
                args: vec!["-l".into()],
                env: Vec::new(),
                can_elevate: false,
                wsl_distro: None,
            });
        }
    }
    profiles
}

/// Profile 偵測快取：Windows 偵測含 `wsl.exe -l -q` 子行程，
/// 每次 spawn/list 都重跑會卡 UI（冷啟動可達數秒），只偵測一次。
fn cached_profiles() -> &'static Vec<ProfileDef> {
    static CACHE: OnceLock<Vec<ProfileDef>> = OnceLock::new();
    CACHE.get_or_init(detect_profiles)
}

fn resolve_profile(profile_id: Option<&str>) -> Option<ProfileDef> {
    let mut profiles = cached_profiles().clone();
    if let Some(id) = profile_id {
        if let Some(index) = profiles.iter().position(|profile| profile.id == id) {
            return Some(profiles.swap_remove(index));
        }
    }
    profiles.into_iter().next()
}

#[tauri::command]
pub async fn terminal_list_shell_profiles() -> Vec<ShellProfile> {
    // async + spawn_blocking：同步 command 在主執行緒跑，
    // wsl.exe 偵測冷啟動會凍結整個 UI 數秒。
    tauri::async_runtime::spawn_blocking(|| {
        cached_profiles()
            .iter()
            .map(ProfileDef::to_public)
            .collect()
    })
    .await
    .unwrap_or_default()
}

#[tauri::command]
pub async fn terminal_spawn_shell(
    app: AppHandle,
    state: State<'_, Arc<TerminalState>>,
    id: String,
    profile_id: Option<String>,
    cwd: Option<String>,
    cols: u16,
    rows: u16,
) -> AppResult<String> {
    // PTY spawn（尤其 WSL 冷啟動）放背景執行緒，不凍結 UI。
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        spawn_shell_blocking(app, state, id, profile_id, cwd, cols, rows)
    })
    .await
    .map_err(|err| AppError::new("TERMINAL_SPAWN_FAILED", err.to_string()))?
}

fn spawn_shell_blocking(
    app: AppHandle,
    state: Arc<TerminalState>,
    id: String,
    profile_id: Option<String>,
    cwd: Option<String>,
    cols: u16,
    rows: u16,
) -> AppResult<String> {
    let profile = resolve_profile(profile_id.as_deref()).ok_or_else(|| {
        AppError::new("TERMINAL_SPAWN_FAILED", "no shell profile available")
    })?;
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: rows.max(2),
            cols: cols.max(2),
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|e| AppError::new("TERMINAL_SPAWN_FAILED", e.to_string()))?;

    let cwd = cwd.filter(|d| std::path::Path::new(d).is_dir());
    let mut cmd = CommandBuilder::new(&profile.program);
    cmd.args(&profile.args);
    if profile.wsl_distro.is_some() {
        // wsl.exe --cd 接受 Windows 路徑並自動轉換（已實測）
        if let Some(dir) = &cwd {
            cmd.arg("--cd");
            cmd.arg(dir);
        }
    } else if let Some(dir) = &cwd {
        cmd.cwd(dir);
    }
    for (key, value) in &profile.env {
        cmd.env(key, value);
    }
    if profile.id == "git-bash" {
        // 讓 Git Bash --login 停留在 cwd 而不是跳回 home
        cmd.env("CHERE_INVOKING", "1");
    }
    cmd.env("TERM", "xterm-256color");

    let child = pair
        .slave
        .spawn_command(cmd)
        .map_err(|e| AppError::new("TERMINAL_SPAWN_FAILED", e.to_string()))?;
    drop(pair.slave);

    let reader = pair
        .master
        .try_clone_reader()
        .map_err(|e| AppError::new("TERMINAL_SPAWN_FAILED", e.to_string()))?;
    let writer = pair
        .master
        .take_writer()
        .map_err(|e| AppError::new("TERMINAL_SPAWN_FAILED", e.to_string()))?;

    spawn_reader(app, id.clone(), reader);
    state.sessions.lock().unwrap().insert(
        id,
        SessionKind::Pty {
            writer,
            master: pair.master,
            child,
        },
    );
    Ok(profile.label)
}

/// Windows 命令列參數引號（ShellExecute 參數串用）
#[cfg(target_os = "windows")]
fn quote_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '"', '\t']) {
        return arg.to_string();
    }
    let mut quoted = String::from("\"");
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        match ch {
            '\\' => backslashes += 1,
            '"' => {
                quoted.push_str(&"\\".repeat(backslashes * 2 + 1));
                quoted.push('"');
                backslashes = 0;
            }
            _ => {
                quoted.push_str(&"\\".repeat(backslashes));
                backslashes = 0;
                quoted.push(ch);
            }
        }
    }
    quoted.push_str(&"\\".repeat(backslashes * 2));
    quoted.push('"');
    quoted
}

/// 以系統管理員身分（UAC）開新外部視窗；提權 process 無法嵌回 panel。
/// 使用者取消 UAC 視為成功（不報錯）。
#[tauri::command]
pub fn terminal_open_elevated(profile_id: String, cwd: Option<String>) -> AppResult<()> {
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (profile_id, cwd);
        Err(AppError::new(
            "TERMINAL_ELEVATED_UNSUPPORTED",
            "elevated terminal is Windows only",
        ))
    }
    #[cfg(target_os = "windows")]
    {
        use windows::core::{w, PCWSTR};
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        let profile = resolve_profile(Some(&profile_id))
            .filter(|profile| profile.can_elevate)
            .ok_or_else(|| {
                AppError::new(
                    "TERMINAL_ELEVATED_UNSUPPORTED",
                    format!("profile {profile_id} cannot be elevated"),
                )
            })?;
        let cwd = cwd
            .filter(|d| std::path::Path::new(d).is_dir())
            .unwrap_or_else(|| {
                std::env::var("USERPROFILE").unwrap_or_else(|_| r"C:\".into())
            });

        // 優先 Windows Terminal（wt.exe），沒有就直接開 shell 本身
        let wt = find_on_path("wt.exe").or_else(|| {
            let candidate = std::env::var_os("LOCALAPPDATA").map(|dir| {
                std::path::PathBuf::from(dir).join(r"Microsoft\WindowsApps\wt.exe")
            })?;
            candidate.is_file().then_some(candidate)
        });
        let (file, params) = match wt {
            Some(wt) => {
                let mut params = format!("-d {}", quote_arg(&cwd));
                params.push(' ');
                params.push_str(&quote_arg(&profile.program));
                for arg in &profile.args {
                    params.push(' ');
                    params.push_str(&quote_arg(arg));
                }
                (wt.to_string_lossy().into_owned(), params)
            }
            None => {
                let params = profile
                    .args
                    .iter()
                    .map(|arg| quote_arg(arg))
                    .collect::<Vec<_>>()
                    .join(" ");
                (profile.program.clone(), params)
            }
        };

        let wide = |text: &str| -> Vec<u16> {
            text.encode_utf16().chain(std::iter::once(0)).collect()
        };
        let file_wide = wide(&file);
        let params_wide = wide(&params);
        let cwd_wide = wide(&cwd);
        let result = unsafe {
            ShellExecuteW(
                None,
                w!("runas"),
                PCWSTR(file_wide.as_ptr()),
                PCWSTR(params_wide.as_ptr()),
                PCWSTR(cwd_wide.as_ptr()),
                SW_SHOWNORMAL,
            )
        };
        if result.0 as isize > 32 {
            return Ok(());
        }
        let error = std::io::Error::last_os_error();
        // ERROR_CANCELLED：使用者在 UAC 按了取消，不吵人
        if error.raw_os_error() == Some(1223) {
            return Ok(());
        }
        Err(AppError::new(
            "TERMINAL_ELEVATED_FAILED",
            format!("{file}: {error}"),
        ))
    }
}

#[tauri::command]
pub fn terminal_list_serial_ports() -> AppResult<Vec<SerialPortInfo>> {
    let ports = serialport::available_ports()
        .map_err(|e| AppError::new("SERIAL_LIST_FAILED", e.to_string()))?;
    let mut list: Vec<SerialPortInfo> = ports
        .into_iter()
        .map(|port| {
            let description = match &port.port_type {
                serialport::SerialPortType::UsbPort(info) => {
                    let mut parts: Vec<String> = Vec::new();
                    if let Some(m) = &info.manufacturer {
                        parts.push(m.clone());
                    }
                    if let Some(p) = &info.product {
                        parts.push(p.clone());
                    }
                    if parts.is_empty() {
                        format!("USB {:04x}:{:04x}", info.vid, info.pid)
                    } else {
                        parts.join(" ")
                    }
                }
                serialport::SerialPortType::PciPort => "PCI".into(),
                serialport::SerialPortType::BluetoothPort => "Bluetooth".into(),
                serialport::SerialPortType::Unknown => String::new(),
            };
            SerialPortInfo {
                name: port.port_name,
                description,
            }
        })
        .collect();
    list.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(list)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn terminal_spawn_serial(
    app: AppHandle,
    state: State<'_, Arc<TerminalState>>,
    id: String,
    port: String,
    baud_rate: u32,
    data_bits: u8,
    parity: String,
    stop_bits: u8,
    flow_control: String,
) -> AppResult<()> {
    let data_bits = match data_bits {
        5 => serialport::DataBits::Five,
        6 => serialport::DataBits::Six,
        7 => serialport::DataBits::Seven,
        _ => serialport::DataBits::Eight,
    };
    let parity = match parity.as_str() {
        "odd" => serialport::Parity::Odd,
        "even" => serialport::Parity::Even,
        _ => serialport::Parity::None,
    };
    let stop_bits = if stop_bits == 2 {
        serialport::StopBits::Two
    } else {
        serialport::StopBits::One
    };
    let flow_control = match flow_control.as_str() {
        "hardware" => serialport::FlowControl::Hardware,
        "software" => serialport::FlowControl::Software,
        _ => serialport::FlowControl::None,
    };

    let opened = serialport::new(&port, baud_rate)
        .data_bits(data_bits)
        .parity(parity)
        .stop_bits(stop_bits)
        .flow_control(flow_control)
        .timeout(Duration::from_millis(100))
        .open()
        .map_err(|e| AppError::new("SERIAL_OPEN_FAILED", format!("{port}: {e}")))?;

    let reader = opened
        .try_clone()
        .map_err(|e| AppError::new("SERIAL_OPEN_FAILED", format!("{port}: {e}")))?;
    let log: Arc<Mutex<Option<SerialLog>>> = Arc::new(Mutex::new(None));
    spawn_reader_with_log(app, id.clone(), reader, Some(log.clone()));
    state.sessions.lock().unwrap().insert(
        id,
        SessionKind::Serial {
            writer: opened,
            log,
            send_cancel: Arc::new(AtomicBool::new(false)),
        },
    );
    Ok(())
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct SendProgressEvent {
    id: String,
    sent: u64,
    total: u64,
    done: bool,
    cancelled: bool,
    error: Option<String>,
}

/// Serial log 存檔：path 為 Some 開始（append），None 停止。
#[tauri::command]
pub fn terminal_serial_set_log(
    state: State<'_, Arc<TerminalState>>,
    id: String,
    path: Option<String>,
    timestamps: bool,
) -> AppResult<()> {
    let map = state.sessions.lock().unwrap();
    let Some(SessionKind::Serial { log, .. }) = map.get(&id) else {
        return Err(AppError::new("SERIAL_NOT_CONNECTED", id));
    };
    let mut guard = log.lock().unwrap();
    match path {
        Some(path) => {
            let file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
                .map_err(|e| AppError::new("SERIAL_LOG_FAILED", format!("{path}: {e}")))?;
            *guard = Some(SerialLog {
                file,
                timestamps,
                at_line_start: true,
            });
        }
        None => *guard = None,
    }
    Ok(())
}

/// Serial DTR/RTS 控制線開關。
#[tauri::command]
pub fn terminal_serial_set_control(
    state: State<'_, Arc<TerminalState>>,
    id: String,
    dtr: Option<bool>,
    rts: Option<bool>,
) -> AppResult<()> {
    let mut map = state.sessions.lock().unwrap();
    let Some(SessionKind::Serial { writer, .. }) = map.get_mut(&id) else {
        return Err(AppError::new("SERIAL_NOT_CONNECTED", id));
    };
    if let Some(level) = dtr {
        writer
            .write_data_terminal_ready(level)
            .map_err(|e| AppError::new("SERIAL_CONTROL_FAILED", e.to_string()))?;
    }
    if let Some(level) = rts {
        writer
            .write_request_to_send(level)
            .map_err(|e| AppError::new("SERIAL_CONTROL_FAILED", e.to_string()))?;
    }
    Ok(())
}

/// Serial 傳送檔案：背景串流送出，進度經 terminal-send-progress 事件回報，可取消。
#[tauri::command]
pub fn terminal_serial_send_file(
    app: AppHandle,
    state: State<'_, Arc<TerminalState>>,
    id: String,
    path: String,
) -> AppResult<()> {
    let (mut port, cancel) = {
        let map = state.sessions.lock().unwrap();
        let Some(SessionKind::Serial {
            writer,
            send_cancel,
            ..
        }) = map.get(&id)
        else {
            return Err(AppError::new("SERIAL_NOT_CONNECTED", id));
        };
        cancel_reset(send_cancel);
        (
            writer
                .try_clone()
                .map_err(|e| AppError::new("SERIAL_SEND_FAILED", e.to_string()))?,
            send_cancel.clone(),
        )
    };
    let total = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    std::thread::spawn(move || {
        let emit = |sent: u64, done: bool, cancelled: bool, error: Option<String>| {
            let _ = app.emit(
                "terminal-send-progress",
                SendProgressEvent {
                    id: id.clone(),
                    sent,
                    total,
                    done,
                    cancelled,
                    error,
                },
            );
        };
        let mut file = match std::fs::File::open(&path) {
            Ok(file) => file,
            Err(e) => {
                emit(0, true, false, Some(format!("{path}: {e}")));
                return;
            }
        };
        let mut sent: u64 = 0;
        let mut buf = [0u8; 4096];
        loop {
            if cancel.load(Ordering::Relaxed) {
                emit(sent, true, true, None);
                return;
            }
            match file.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if let Err(e) = port.write_all(&buf[..n]).and_then(|_| port.flush()) {
                        emit(sent, true, false, Some(e.to_string()));
                        return;
                    }
                    sent += n as u64;
                    emit(sent, false, false, None);
                }
                Err(e) => {
                    emit(sent, true, false, Some(e.to_string()));
                    return;
                }
            }
        }
        emit(sent, true, false, None);
    });
    Ok(())
}

fn cancel_reset(cancel: &Arc<AtomicBool>) {
    cancel.store(false, Ordering::Relaxed);
}

#[tauri::command]
pub fn terminal_serial_cancel_send(state: State<'_, Arc<TerminalState>>, id: String) {
    let map = state.sessions.lock().unwrap();
    if let Some(SessionKind::Serial { send_cancel, .. }) = map.get(&id) {
        send_cancel.store(true, Ordering::Relaxed);
    }
}

#[tauri::command]
pub fn terminal_write(
    state: State<'_, Arc<TerminalState>>,
    id: String,
    data: String,
) -> AppResult<()> {
    let mut map = state.sessions.lock().unwrap();
    let Some(session) = map.get_mut(&id) else {
        return Ok(());
    };
    let writer: &mut dyn Write = match session {
        SessionKind::Pty { writer, .. } => writer,
        SessionKind::Serial { writer, .. } => writer,
    };
    writer
        .write_all(data.as_bytes())
        .and_then(|_| writer.flush())
        .map_err(|e| AppError::new("TERMINAL_WRITE_FAILED", e.to_string()))
}

#[tauri::command]
pub fn terminal_resize(
    state: State<'_, Arc<TerminalState>>,
    id: String,
    cols: u16,
    rows: u16,
) -> AppResult<()> {
    let map = state.sessions.lock().unwrap();
    if let Some(SessionKind::Pty { master, .. }) = map.get(&id) {
        master
            .resize(PtySize {
                rows: rows.max(2),
                cols: cols.max(2),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| AppError::new("TERMINAL_RESIZE_FAILED", e.to_string()))?;
    }
    Ok(())
}

#[tauri::command]
pub fn terminal_kill(state: State<'_, Arc<TerminalState>>, id: String) {
    let session = state.sessions.lock().unwrap().remove(&id);
    if let Some(session) = session {
        close_session(session);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn serial_port_enumeration_does_not_panic() {
        let ports = super::terminal_list_serial_ports().expect("list ports");
        for port in &ports {
            assert!(!port.name.is_empty());
        }
    }

    #[test]
    fn shell_profiles_detected_with_unique_ids() {
        let profiles = super::detect_profiles();
        for profile in &profiles {
            eprintln!("profile: {} | {} | elevate={}", profile.id, profile.label, profile.can_elevate);
        }
        assert!(!profiles.is_empty(), "at least one shell profile");
        let mut ids: Vec<&str> = profiles.iter().map(|p| p.id.as_str()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), profiles.len(), "profile ids unique");
        for profile in &profiles {
            assert!(!profile.label.is_empty());
        }
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn wsl_utf16_output_decodes() {
        let text = "Ubuntu-26.04\r\ndocker-desktop\r\n";
        let bytes: Vec<u8> = text.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        assert_eq!(super::decode_utf16le(&bytes), text);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn quote_arg_escapes_spaces_and_quotes() {
        assert_eq!(super::quote_arg("-NoLogo"), "-NoLogo");
        assert_eq!(
            super::quote_arg(r"C:\Program Files\x.exe"),
            r#""C:\Program Files\x.exe""#
        );
        assert_eq!(super::quote_arg("chcp 65001 >nul"), "\"chcp 65001 >nul\"");
    }

    #[test]
    fn opening_missing_serial_port_errors() {
        let result = serialport::new("COM_DOES_NOT_EXIST_999", 115200)
            .timeout(std::time::Duration::from_millis(100))
            .open();
        assert!(result.is_err());
    }
}
