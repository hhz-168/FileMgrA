use crate::error::{AppError, AppResult};
use crate::models::ClipboardFiles;
use std::path::Path;

#[cfg(target_os = "macos")]
mod platform {
    use objc2::rc::{autoreleasepool, Retained};
    use objc2::runtime::{AnyClass, ProtocolObject};
    use objc2_app_kit::{NSPasteboard, NSPasteboardWriting};
    use objc2_foundation::{NSArray, NSString, NSURL};

    const CUT_TYPE: &str = "com.filemgra.cut";

    pub fn write(paths: &[String], cut: bool) -> Result<(), String> {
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
            Ok(())
        })
    }

    pub fn read() -> Result<Option<(Vec<String>, bool)>, String> {
        autoreleasepool(|_| {
            let pb = NSPasteboard::generalPasteboard();
            let Some(url_cls) = AnyClass::get(c"NSURL") else {
                return Ok(None);
            };
            let classes = NSArray::from_slice(&[url_cls]);
            let Some(objects) =
                (unsafe { pb.readObjectsForClasses_options(&classes, None) })
            else {
                return Ok(None);
            };
            let mut paths = Vec::new();
            for obj in objects.iter() {
                if let Some(url) = obj.downcast_ref::<NSURL>() {
                    if let Some(path) = url.path() {
                        let s = path.to_string();
                        if !s.is_empty() {
                            paths.push(s);
                        }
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

    pub fn clear() -> Result<(), String> {
        autoreleasepool(|_| {
            let pb = NSPasteboard::generalPasteboard();
            pb.clearContents();
            Ok(())
        })
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use std::mem::size_of;
    use std::os::windows::ffi::OsStrExt;
    use windows::core::{BOOL, PCWSTR};
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable,
        OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    use windows::Win32::System::Ole::{CF_HDROP, DROPEFFECT_COPY, DROPEFFECT_MOVE};
    use windows::Win32::UI::Shell::{DragQueryFileW, DROPFILES, HDROP};

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn alloc_bytes(len: usize) -> Result<windows::Win32::Foundation::HGLOBAL, String> {
        unsafe { GlobalAlloc(GMEM_MOVEABLE, len).map_err(|e| e.message()) }
    }

    pub fn write(paths: &[String], cut: bool) -> Result<(), String> {
        if paths.is_empty() {
            return clear();
        }
        unsafe {
            OpenClipboard(None).map_err(|e| format!("OpenClipboard: {}", e.message()))?;
            let result = (|| -> Result<(), String> {
                EmptyClipboard().map_err(|e| format!("EmptyClipboard: {}", e.message()))?;

                let mut data: Vec<u16> = Vec::new();
                for p in paths {
                    data.extend(std::ffi::OsStr::new(p).encode_wide());
                    data.push(0);
                }
                data.push(0);

                let header = size_of::<DROPFILES>();
                let bytes = header + data.len() * 2;
                let hglobal = alloc_bytes(bytes)?;
                let ptr = GlobalLock(hglobal);
                if ptr.is_null() {
                    return Err("GlobalLock failed".into());
                }
                let df = DROPFILES {
                    pFiles: header as u32,
                    pt: Default::default(),
                    fNC: BOOL(0),
                    fWide: BOOL(1),
                };
                std::ptr::write_unaligned(ptr as *mut DROPFILES, df);
                std::ptr::copy_nonoverlapping(
                    data.as_ptr() as *const u8,
                    (ptr as *mut u8).add(header),
                    data.len() * 2,
                );
                let _ = GlobalUnlock(hglobal);
                SetClipboardData(CF_HDROP.0 as u32, Some(HANDLE(hglobal.0)))
                    .map_err(|e| format!("SetClipboardData(CF_HDROP): {}", e.message()))?;

                let fmt_name = wide("Preferred DropEffect");
                let fmt = RegisterClipboardFormatW(PCWSTR(fmt_name.as_ptr()));
                if fmt != 0 {
                    let h2 = alloc_bytes(4)?;
                    let p2 = GlobalLock(h2);
                    if !p2.is_null() {
                        *(p2 as *mut u32) = if cut {
                            DROPEFFECT_MOVE.0
                        } else {
                            DROPEFFECT_COPY.0
                        };
                        let _ = GlobalUnlock(h2);
                        SetClipboardData(fmt, Some(HANDLE(h2.0)))
                            .map_err(|e| format!("SetClipboardData(DropEffect): {}", e.message()))?;
                    }
                }
                Ok(())
            })();
            let _ = CloseClipboard();
            result
        }
    }

    pub fn read() -> Result<Option<(Vec<String>, bool)>, String> {
        unsafe {
            if IsClipboardFormatAvailable(CF_HDROP.0 as u32).is_err() {
                return Ok(None);
            }
            OpenClipboard(None).map_err(|e| format!("OpenClipboard: {}", e.message()))?;
            let result = (|| -> Result<Option<(Vec<String>, bool)>, String> {
                let handle = match GetClipboardData(CF_HDROP.0 as u32) {
                    Ok(h) => h,
                    Err(_) => return Ok(None),
                };
                let hdrop = HDROP(handle.0);
                let count = DragQueryFileW(hdrop, u32::MAX, None);
                if count == 0 {
                    return Ok(None);
                }
                let mut paths = Vec::new();
                for i in 0..count {
                    let len = DragQueryFileW(hdrop, i, None) as usize;
                    if len == 0 {
                        continue;
                    }
                    let mut buf = vec![0u16; len + 1];
                    let written = DragQueryFileW(hdrop, i, Some(&mut buf)) as usize;
                    if written > 0 {
                        buf.truncate(written);
                        paths.push(String::from_utf16_lossy(&buf));
                    }
                }
                let mut cut = false;
                let fmt_name = wide("Preferred DropEffect");
                let fmt = RegisterClipboardFormatW(PCWSTR(fmt_name.as_ptr()));
                if fmt != 0 && IsClipboardFormatAvailable(fmt).is_ok() {
                    if let Ok(effect_handle) = GetClipboardData(fmt) {
                        let hglobal = windows::Win32::Foundation::HGLOBAL(effect_handle.0);
                        let ptr = GlobalLock(hglobal);
                        if !ptr.is_null() {
                            let effect = *(ptr as *const u32);
                            cut = (effect & DROPEFFECT_MOVE.0) != 0;
                            let _ = GlobalUnlock(hglobal);
                        }
                    }
                }
                if paths.is_empty() {
                    Ok(None)
                } else {
                    Ok(Some((paths, cut)))
                }
            })();
            let _ = CloseClipboard();
            result
        }
    }

    pub fn clear() -> Result<(), String> {
        unsafe {
            OpenClipboard(None).map_err(|e| format!("OpenClipboard: {}", e.message()))?;
            let res = EmptyClipboard().map_err(|e| format!("EmptyClipboard: {}", e.message()));
            let _ = CloseClipboard();
            res
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use std::io::Write;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};

    fn percent_encode_path(path: &str) -> String {
        let mut out = String::new();
        for &b in path.as_bytes() {
            let ch = b as char;
            if b.is_ascii_alphanumeric() || matches!(ch, '/' | '-' | '_' | '.' | '~') {
                out.push(ch);
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
        }
        out
    }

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

    fn write_mime(mime: &str, content: &str) -> Result<(), String> {
        let (program, args): (&str, Vec<&str>) = if use_wayland() {
            ("wl-copy", vec!["--type", mime])
        } else {
            ("xclip", vec!["-selection", "clipboard", "-t", mime, "-i"])
        };
        let mut child = Command::new(program)
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("{program}: {e}"))?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(content.as_bytes())
                .map_err(|e| e.to_string())?;
        }
        let status = child.wait().map_err(|e| e.to_string())?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("{program} exited with {status}"))
        }
    }

    fn read_mime(mime: &str) -> Option<String> {
        let (program, args): (&str, Vec<&str>) = if use_wayland() {
            ("wl-paste", vec!["--no-newline", "--type", mime])
        } else {
            ("xclip", vec!["-selection", "clipboard", "-t", mime, "-o"])
        };
        let output = Command::new(program).args(&args).output().ok()?;
        if !output.status.success() {
            return None;
        }
        Some(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    pub fn write(paths: &[String], cut: bool) -> Result<(), String> {
        if paths.is_empty() {
            return clear();
        }
        let uris: Vec<String> = paths.iter().map(|p| path_to_uri(p)).collect();
        let uri_list = uris.join("\r\n");
        let mime = if cut {
            let content = format!("cut\n{}", uris.join("\n"));
            return write_mime("x-special/gnome-copied-files", &content)
                .or_else(|_| write_mime("text/uri-list", &uri_list));
        } else {
            "text/uri-list"
        };
        write_mime(mime, &uri_list)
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
        } else if !cut {
            // 只有 x-special 是 copy 時仍可
        }
        if paths.is_empty() {
            // x-special 不存在但 text/uri-list 有內容的情況已處理
            return Ok(None);
        }
        let _ = PathBuf::new();
        Ok(Some((paths, cut)))
    }

    pub fn clear() -> Result<(), String> {
        let (program, args): (&str, Vec<&str>) = if use_wayland() {
            ("wl-copy", vec!["--clear"])
        } else {
            ("xclip", vec!["-selection", "clipboard", "-i", "-t", "text/plain"])
        };
        if program == "xclip" {
            // 無法真正清空 xclip 選擇，寫入空字串即可
            let mut child = match Command::new(program)
                .args(&args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                Ok(c) => c,
                Err(_) => return Ok(()),
            };
            let _ = child.wait();
            return Ok(());
        }
        let _ = Command::new(program)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        Ok(())
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
mod platform {
    pub fn write(_paths: &[String], _cut: bool) -> Result<(), String> {
        Ok(())
    }
    pub fn read() -> Result<Option<(Vec<String>, bool)>, String> {
        Ok(None)
    }
    pub fn clear() -> Result<(), String> {
        Ok(())
    }
}

fn clipboard_error(err: String) -> AppError {
    AppError::new("CLIPBOARD_FAILED", err)
}

/// 將檔案路徑以各平台原生檔案剪貼簿格式寫入系統剪貼簿（Finder／檔案總管可貼上）
#[tauri::command]
pub fn write_file_clipboard(paths: Vec<String>, cut: bool) -> AppResult<()> {
    let existing: Vec<String> = paths
        .into_iter()
        .filter(|p| Path::new(p).exists())
        .collect();
    platform::write(&existing, cut).map_err(clipboard_error)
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

/// 清除系統剪貼簿（剪下／移動完成後呼叫）
#[tauri::command]
pub fn clear_file_clipboard() -> AppResult<()> {
    platform::clear().map_err(clipboard_error)
}

