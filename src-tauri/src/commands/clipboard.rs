use crate::error::{AppError, AppResult};
use crate::models::{
    ClipboardFiles, ClipboardInspection, ClipboardWriteResult, OpProgress, OpResult,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, State};

#[cfg(target_os = "macos")]
mod platform {
    use objc2::rc::{Retained, autoreleasepool};
    use objc2::runtime::{AnyClass, ProtocolObject};
    use objc2_app_kit::{NSPasteboard, NSPasteboardWriting};
    use objc2_foundation::{NSArray, NSString, NSURL};

    const CUT_TYPE: &str = "com.filemgra.cut";

    pub fn write(
        paths: &[String],
        cut: bool,
    ) -> Result<crate::models::ClipboardWriteResult, String> {
        let count = paths.len();
        autoreleasepool(|_| {
            let pb = NSPasteboard::generalPasteboard();
            pb.clearContents();
            if !paths.is_empty() {
                let urls: Vec<Retained<NSURL>> = paths
                    .iter()
                    .map(|p| NSURL::fileURLWithPath(&NSString::from_str(p)))
                    .collect();
                let objects: Vec<Retained<ProtocolObject<dyn NSPasteboardWriting>>> = urls
                    .into_iter()
                    .map(ProtocolObject::from_retained)
                    .collect();
                let arr = NSArray::from_retained_slice(&objects);
                if !pb.writeObjects(&arr) {
                    return Err("NSPasteboard writeObjects failed".to_string());
                }
                if cut {
                    let key = NSString::from_str(CUT_TYPE);
                    pb.setString_forType(&NSString::from_str("1"), &key);
                }
            }
            Ok(crate::models::ClipboardWriteResult {
                entry_count: count,
                virtual_available: false,
                warning: None,
            })
        })
    }

    pub fn read() -> Result<Option<(Vec<String>, bool)>, String> {
        autoreleasepool(|_| {
            let pb = NSPasteboard::generalPasteboard();
            let Some(url_cls) = AnyClass::get(c"NSURL") else {
                return Ok(None);
            };
            let classes = NSArray::from_slice(&[url_cls]);
            let Some(objects) = (unsafe { pb.readObjectsForClasses_options(&classes, None) })
            else {
                return Ok(None);
            };
            let mut paths = Vec::new();
            for obj in objects.iter() {
                if let Some(url) = obj.downcast_ref::<NSURL>()
                    && let Some(path) = url.path()
                {
                    let s = path.to_string();
                    if !s.is_empty() {
                        paths.push(s);
                    }
                }
            }
            let cut = pb
                .stringForType(&NSString::from_str(CUT_TYPE))
                .map(|v| v.to_string() == "1")
                .unwrap_or(false);
            if paths.is_empty() {
                Ok(None)
            } else {
                Ok(Some((paths, cut)))
            }
        })
    }
}

#[cfg(target_os = "windows")]
mod platform {
    pub use super::super::clipboard_windows::{
        flush, inspect, paste_virtual, read, write, PasteProgress,
    };
}

#[cfg(target_os = "linux")]
mod platform {
    use crate::util::percent_encode_path;
    use std::io::Write;
    use std::process::{Command, Stdio};

    fn percent_decode(input: &str) -> String {
        let bytes = input.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%' && i + 2 < bytes.len() {
                if let Ok(v) = u8::from_str_radix(&input[i + 1..i + 3], 16) {
                    out.push(v);
                    i += 3;
                    continue;
                }
            }
            out.push(bytes[i]);
            i += 1;
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    fn uri_to_path(uri: &str) -> Option<String> {
        let rest = uri.strip_prefix("file://")?;
        // 去掉可能的 host（通常為空）
        let path = if let Some(idx) = rest.find('/') {
            &rest[idx..]
        } else {
            return None;
        };
        Some(percent_decode(path))
    }

    fn path_to_uri(path: &str) -> String {
        format!("file://{}", percent_encode_path(path))
    }

    fn use_wayland() -> bool {
        std::env::var_os("WAYLAND_DISPLAY").is_some()
    }

    /// 依序嘗試可用的剪貼簿工具：Wayland 用 wl-copy，X11 用 xclip，最後退回 xsel
    fn write_candidates<'a>(mime: &'a str) -> Vec<(&'static str, Vec<&'a str>)> {
        if use_wayland() {
            return vec![("wl-copy", vec!["--type", mime])];
        }
        vec![
            ("xclip", vec!["-selection", "clipboard", "-t", mime, "-i"]),
            ("xsel", vec!["--clipboard", "--input"]),
        ]
    }

    fn read_candidates<'a>(mime: &'a str) -> Vec<(&'static str, Vec<&'a str>)> {
        if use_wayland() {
            return vec![("wl-paste", vec!["--no-newline", "--type", mime])];
        }
        vec![
            ("xclip", vec!["-selection", "clipboard", "-t", mime, "-o"]),
            ("xsel", vec!["--clipboard", "--output"]),
        ]
    }

    fn write_mime(mime: &str, content: &str) -> Result<(), String> {
        let candidates = write_candidates(mime);
        let mut last_err = String::new();
        for (program, args) in candidates {
            let spawn = Command::new(program)
                .args(&args)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
            let mut child = match spawn {
                Ok(child) => child,
                Err(err) => {
                    last_err = format!("{program}: {err}");
                    continue;
                }
            };
            if let Some(mut stdin) = child.stdin.take() {
                if let Err(err) = stdin.write_all(content.as_bytes()) {
                    last_err = format!("{program}: {err}");
                    continue;
                }
            }
            match child.wait() {
                Ok(status) if status.success() => return Ok(()),
                Ok(status) => last_err = format!("{program} exited with {status}"),
                Err(err) => last_err = format!("{program}: {err}"),
            }
        }
        Err(if last_err.is_empty() {
            "no clipboard tool found (install wl-clipboard or xclip)".to_string()
        } else {
            last_err
        })
    }

    fn read_mime(mime: &str) -> Option<String> {
        for (program, args) in read_candidates(mime) {
            let Ok(output) = Command::new(program).args(&args).output() else {
                continue;
            };
            if !output.status.success() || output.stdout.is_empty() {
                continue;
            }
            return Some(String::from_utf8_lossy(&output.stdout).into_owned());
        }
        None
    }

    pub fn write(
        paths: &[String],
        cut: bool,
    ) -> Result<crate::models::ClipboardWriteResult, String> {
        if paths.is_empty() {
            return Ok(crate::models::ClipboardWriteResult {
                entry_count: 0,
                virtual_available: false,
                warning: None,
            });
        }
        let uris: Vec<String> = paths.iter().map(|p| path_to_uri(p)).collect();
        let uri_list = uris.join("\r\n");
        let result = if cut {
            let content = format!("cut\n{}", uris.join("\n"));
            write_mime("x-special/gnome-copied-files", &content)
                .or_else(|_| write_mime("text/uri-list", &uri_list))
        } else {
            write_mime("text/uri-list", &uri_list)
        };
        result.map(|_| crate::models::ClipboardWriteResult {
            entry_count: paths.len(),
            virtual_available: false,
            warning: None,
        })
    }

    pub fn read() -> Result<Option<(Vec<String>, bool)>, String> {
        let mut cut = false;
        let mut paths: Vec<String> = Vec::new();
        if let Some(content) = read_mime("x-special/gnome-copied-files") {
            let mut lines = content.lines();
            if let Some(first) = lines.next() {
                if first.trim() == "cut" {
                    cut = true;
                }
            }
            for line in lines {
                if let Some(p) = uri_to_path(line.trim()) {
                    paths.push(p);
                }
            }
        }
        if paths.is_empty() {
            if let Some(content) = read_mime("text/uri-list") {
                for line in content.lines() {
                    let line = line.trim();
                    if line.is_empty() || line.starts_with('#') {
                        continue;
                    }
                    if let Some(p) = uri_to_path(line) {
                        paths.push(p);
                    }
                }
            }
        }
        if paths.is_empty() {
            return Ok(None);
        }
        Ok(Some((paths, cut)))
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
mod platform {
    pub fn write(
        _paths: &[String],
        _cut: bool,
    ) -> Result<crate::models::ClipboardWriteResult, String> {
        Ok(crate::models::ClipboardWriteResult {
            entry_count: 0,
            virtual_available: false,
            warning: None,
        })
    }
    pub fn read() -> Result<Option<(Vec<String>, bool)>, String> {
        Ok(None)
    }
}

fn clipboard_error(err: String) -> AppError {
    AppError::new("CLIPBOARD_FAILED", err)
}

/// 將檔案路徑以各平台原生檔案剪貼簿格式寫入系統剪貼簿。
/// Windows 同時提供 CF_HDROP 與虛擬檔案格式，遠端桌面工具也能貼上。
#[tauri::command]
pub async fn write_file_clipboard(
    paths: Vec<String>,
    cut: bool,
) -> AppResult<ClipboardWriteResult> {
    tauri::async_runtime::spawn_blocking(move || {
        let existing: Vec<String> = paths
            .into_iter()
            .filter(|p| Path::new(p).exists())
            .collect();
        if existing.is_empty() {
            return Err(clipboard_error(
                "none of the copied paths exist".into(),
            ));
        }
        platform::write(&existing, cut).map_err(clipboard_error)
    })
    .await
    .map_err(|err| AppError::new("TASK_ERROR", err.to_string()))?
}

/// 讀取系統剪貼簿中的檔案清單與剪下標記
#[tauri::command]
pub fn read_file_clipboard() -> AppResult<Option<ClipboardFiles>> {
    let result = platform::read().map_err(clipboard_error)?;
    Ok(result.and_then(|(paths, cut)| {
        let existing: Vec<String> = paths
            .into_iter()
            .filter(|p| Path::new(p).exists())
            .collect();
        if existing.is_empty() {
            None
        } else {
            Some(ClipboardFiles {
                paths: existing,
                cut,
            })
        }
    }))
}

/// 虛擬檔案相對路徑消毒：拒絕絕對路徑與 `..` 跳脫，非法字元/保留名改寫。
pub fn sanitize_relative_path(raw: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("empty path".into());
    }
    // 絕對路徑 / UNC / 磁碟機代號一律拒絕
    if trimmed.starts_with(['\\', '/'])
        || (trimmed.len() >= 2
            && trimmed.as_bytes()[1] == b':'
            && trimmed.as_bytes()[0].is_ascii_alphabetic())
    {
        return Err("absolute paths are not allowed".into());
    }
    let mut out = PathBuf::new();
    for component in trimmed.split(['\\', '/']) {
        if component.is_empty() || component == "." {
            continue;
        }
        if component == ".." {
            return Err("path traversal is not allowed".into());
        }
        out.push(sanitize_component(component));
    }
    if out.as_os_str().is_empty() {
        return Err("empty path".into());
    }
    Ok(out)
}

fn sanitize_component(component: &str) -> String {
    let mut cleaned: String = component
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    while cleaned.ends_with(['.', ' ']) {
        cleaned.pop();
    }
    if cleaned.is_empty() {
        return "_".into();
    }
    let stem = cleaned
        .split('.')
        .next()
        .unwrap_or("")
        .to_ascii_uppercase();
    const RESERVED: &[&str] = &[
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7",
        "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    if RESERVED.contains(&stem.as_str()) {
        cleaned.push('_');
    }
    cleaned
}

#[cfg(not(target_os = "windows"))]
fn inspect_platform(dest_dir: Option<&Path>) -> Result<ClipboardInspection, String> {
    let _ = dest_dir;
    match platform::read()? {
        Some((paths, cut)) => {
            let existing: Vec<String> = paths
                .into_iter()
                .filter(|p| Path::new(p).exists())
                .collect();
            if existing.is_empty() {
                Ok(ClipboardInspection {
                    kind: "none".into(),
                    paths: Vec::new(),
                    cut: false,
                    entries: Vec::new(),
                    conflicts: Vec::new(),
                    sequence: None,
                    total_bytes: 0,
                    has_file_data: true,
                })
            } else {
                Ok(ClipboardInspection {
                    kind: "paths".into(),
                    paths: existing,
                    cut,
                    entries: Vec::new(),
                    conflicts: Vec::new(),
                    sequence: None,
                    total_bytes: 0,
                    has_file_data: true,
                })
            }
        }
        None => Ok(ClipboardInspection {
            kind: "none".into(),
            paths: Vec::new(),
            cut: false,
            entries: Vec::new(),
            conflicts: Vec::new(),
            sequence: None,
            total_bytes: 0,
            has_file_data: false,
        }),
    }
}

#[cfg(target_os = "windows")]
fn inspect_platform(dest_dir: Option<&Path>) -> Result<ClipboardInspection, String> {
    platform::inspect(dest_dir)
}

/// app 結束時把 OLE 剪貼簿落地（Windows）；其他平台無操作。
pub fn flush_clipboard() {
    #[cfg(target_os = "windows")]
    platform::flush();
}

/// 檢查系統剪貼簿中的檔案：本機路徑（CF_HDROP/file URL）或虛擬檔案串流。
#[tauri::command]
pub async fn inspect_file_clipboard(
    dest_dir: Option<String>,
) -> AppResult<ClipboardInspection> {
    tauri::async_runtime::spawn_blocking(move || {
        inspect_platform(dest_dir.as_deref().map(Path::new)).map_err(clipboard_error)
    })
    .await
    .map_err(|err| AppError::new("TASK_ERROR", err.to_string()))?
}

/// 貼上虛擬檔案（RustDesk/AnyDesk/RDP 的 FileGroupDescriptorW/FileContents）。
#[tauri::command]
pub async fn paste_virtual_clipboard(
    app: AppHandle,
    state: State<'_, crate::commands::fs::OpState>,
    op_id: String,
    dest_dir: String,
    policy: String,
    sequence: Option<u32>,
) -> AppResult<OpResult> {
    let cancels = state.cancels.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let cancel = Arc::new(AtomicBool::new(false));
        cancels
            .lock()
            .unwrap()
            .insert(op_id.clone(), cancel.clone());
        let result = paste_virtual_blocking(&app, &op_id, &dest_dir, &policy, sequence, &cancel);
        cancels.lock().unwrap().remove(&op_id);
        result
    })
    .await
    .map_err(|err| AppError::new("TASK_ERROR", err.to_string()))?
}

#[cfg(target_os = "windows")]
fn paste_virtual_blocking(
    app: &AppHandle,
    op_id: &str,
    dest_dir: &str,
    policy: &str,
    sequence: Option<u32>,
    cancel: &AtomicBool,
) -> AppResult<OpResult> {
    let mut progress = |p: platform::PasteProgress| {
        let _ = app.emit(
            "op-progress",
            OpProgress {
                op_id: op_id.to_string(),
                kind: "copy".into(),
                current: p.current,
                total: p.total,
                current_file: p.current_file,
                bytes_done: p.bytes_done,
                bytes_total: p.bytes_total,
                done: p.done,
            },
        );
    };
    platform::paste_virtual(Path::new(dest_dir), policy, sequence, cancel, &mut progress)
        .map_err(clipboard_error)
}

#[cfg(not(target_os = "windows"))]
fn paste_virtual_blocking(
    _app: &AppHandle,
    _op_id: &str,
    _dest_dir: &str,
    _policy: &str,
    _sequence: Option<u32>,
    _cancel: &AtomicBool,
) -> AppResult<OpResult> {
    Err(AppError::new(
        "UNSUPPORTED",
        "virtual-file clipboard paste is only supported on Windows",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_rejects_traversal_and_absolute() {
        assert!(sanitize_relative_path("..\\evil.txt").is_err());
        assert!(sanitize_relative_path("a\\..\\..\\evil.txt").is_err());
        assert!(sanitize_relative_path("C:\\evil.txt").is_err());
        assert!(sanitize_relative_path("\\\\server\\share\\evil.txt").is_err());
        assert!(sanitize_relative_path("/etc/passwd").is_err());
        assert!(sanitize_relative_path("").is_err());
    }

    #[test]
    fn sanitize_keeps_nested_and_chinese() {
        let path = sanitize_relative_path("資料夾\\子目錄\\檔案 名.txt").unwrap();
        assert_eq!(
            path,
            PathBuf::from("資料夾").join("子目錄").join("檔案 名.txt")
        );
    }

    #[test]
    fn sanitize_rewrites_illegal_and_reserved() {
        assert_eq!(
            sanitize_relative_path("a<b>c:d.txt").unwrap(),
            PathBuf::from("a_b_c_d.txt")
        );
        assert_eq!(
            sanitize_relative_path("CON.txt").unwrap(),
            PathBuf::from("CON.txt_")
        );
        assert_eq!(
            sanitize_relative_path("name... ").unwrap(),
            PathBuf::from("name")
        );
    }
}
