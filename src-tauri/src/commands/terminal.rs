//! Shell panel 後端：PTY 終端機（portable-pty）與 Serial COM port（serialport）。
//! 每個分頁一個 session，以 id 識別；輸出經 `terminal-output` 事件串流到前端
//! （base64 編碼、批次送出避免大量輸出卡 UI），結束時送 `terminal-exit`。

use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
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
        SessionKind::Serial { writer } => {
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

/// 讀取迴圈：累積到 16KB 或 8ms 就送出一批，避免逐 byte 發事件。
fn spawn_reader<R: Read + Send + 'static>(app: AppHandle, id: String, mut reader: R) {
    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        let mut pending: Vec<u8> = Vec::new();
        let mut last_flush = Instant::now();
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    pending.extend_from_slice(&buf[..n]);
                    if pending.len() >= 16 * 1024 || last_flush.elapsed() >= Duration::from_millis(8)
                    {
                        flush(&app, &id, &mut pending);
                        last_flush = Instant::now();
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::TimedOut => {
                    if !pending.is_empty() {
                        flush(&app, &id, &mut pending);
                        last_flush = Instant::now();
                    }
                }
                Err(_) => break,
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

fn default_shell() -> (String, Vec<String>) {
    #[cfg(target_os = "windows")]
    {
        // 優先 PowerShell 7（pwsh），沒有就用內建 Windows PowerShell
        let on_path = |name: &str| {
            std::env::var_os("PATH")
                .map(|paths| {
                    std::env::split_paths(&paths).any(|dir| dir.join(name).is_file())
                })
                .unwrap_or(false)
        };
        if on_path("pwsh.exe") {
            return ("pwsh.exe".into(), vec!["-NoLogo".into()]);
        }
        ("powershell.exe".into(), vec!["-NoLogo".into()])
    }
    #[cfg(not(target_os = "windows"))]
    {
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".into());
        (shell, vec!["-l".into()])
    }
}

fn shell_label(program: &str) -> String {
    let base = program
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(program)
        .trim_end_matches(".exe");
    match base.to_lowercase().as_str() {
        "pwsh" => "PowerShell".into(),
        "powershell" => "Windows PowerShell".into(),
        "cmd" => "Command Prompt".into(),
        "zsh" => "zsh".into(),
        "bash" => "bash".into(),
        "fish" => "fish".into(),
        other => other.to_string(),
    }
}

#[tauri::command]
pub fn terminal_spawn_shell(
    app: AppHandle,
    state: State<'_, Arc<TerminalState>>,
    id: String,
    cwd: Option<String>,
    cols: u16,
    rows: u16,
) -> AppResult<String> {
    let (program, args) = default_shell();
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: rows.max(2),
            cols: cols.max(2),
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|e| AppError::new("TERMINAL_SPAWN_FAILED", e.to_string()))?;

    let mut cmd = CommandBuilder::new(&program);
    cmd.args(&args);
    if let Some(dir) = cwd.filter(|d| std::path::Path::new(d).is_dir()) {
        cmd.cwd(dir);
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
    Ok(shell_label(&program))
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
    spawn_reader(app, id.clone(), reader);
    state
        .sessions
        .lock()
        .unwrap()
        .insert(id, SessionKind::Serial { writer: opened });
    Ok(())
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
        SessionKind::Serial { writer } => writer,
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
    fn opening_missing_serial_port_errors() {
        let result = serialport::new("COM_DOES_NOT_EXIST_999", 115200)
            .timeout(std::time::Duration::from_millis(100))
            .open();
        assert!(result.is_err());
    }
}
