use crate::error::{AppError, AppResult};
use crate::models::DirEntryInfo;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn to_ms(time: std::io::Result<SystemTime>) -> Option<u64> {
    time.ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
}

pub fn is_hidden(name: &str, meta: &std::fs::Metadata) -> bool {
    name.starts_with('.') || has_hidden_attr(meta)
}

/// 是否為網路路徑（UNC `\\host\...` 或 Windows 對應到網路磁碟的代號）。
/// 網路路徑的 I/O 可能在網路中斷時長時間阻塞，呼叫端應避免在主執行緒操作。
pub fn is_network_path(path: &str) -> bool {
    let trimmed = path.trim_start();
    if trimmed.starts_with("\\\\") || trimmed.starts_with("//") {
        return true;
    }
    if trimmed.to_ascii_lowercase().starts_with("sftp://") {
        return true;
    }
    #[cfg(windows)]
    {
        use windows::Win32::Storage::FileSystem::GetDriveTypeW;
        use windows::Win32::System::WindowsProgramming::DRIVE_REMOTE;
        use windows::core::PCWSTR;
        let bytes = trimmed.as_bytes();
        if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
            let root: Vec<u16> = vec![bytes[0] as u16, b':' as u16, b'\\' as u16, 0];
            return unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) } == DRIVE_REMOTE;
        }
    }
    false
}

/// 產生以時間戳為基礎的唯一 ID（prefix-<毫秒>）
pub fn unique_id(prefix: &str) -> String {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    format!("{prefix}-{ms}")
}

/// 依 RFC 3986 對檔案路徑做 percent-encoding（保留 `/`）
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn percent_encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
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

/// 列表需要向後端抓取哪些欄位（其餘欄位可省去 stat 系統呼叫）
#[derive(Debug, Clone, Copy)]
pub struct EntryFields {
    pub size: bool,
    pub modified: bool,
}

impl EntryFields {
    pub fn all() -> Self {
        Self {
            size: true,
            modified: true,
        }
    }
}

#[cfg(windows)]
fn has_hidden_attr(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    // FILE_ATTRIBUTE_HIDDEN = 0x2
    meta.file_attributes() & 0x2 != 0
}

#[cfg(not(windows))]
fn has_hidden_attr(_meta: &std::fs::Metadata) -> bool {
    false
}

/// 建立 DirEntryInfo。可傳入 read_dir 已取得的 file_type 以避免額外 stat；
/// 依 `fields` 決定是否需要讀取檔案大小與修改時間。
pub fn make_entry_with(
    path: &Path,
    file_type: Option<std::fs::FileType>,
    fields: EntryFields,
) -> Option<DirEntryInfo> {
    let name = path.file_name()?.to_string_lossy().into_owned();
    let ft = match file_type {
        Some(ft) => ft,
        None => std::fs::symlink_metadata(path).ok()?.file_type(),
    };
    let is_symlink = ft.is_symlink();
    let mut is_dir = ft.is_dir();
    let mut is_hidden = name.starts_with('.');
    let mut size = 0u64;
    let mut modified = None;

    let need_meta = is_symlink || fields.size || fields.modified || cfg!(windows);
    if need_meta {
        let meta = if is_symlink {
            std::fs::metadata(path).ok()
        } else {
            std::fs::symlink_metadata(path).ok()
        };
        match meta {
            Some(meta) => {
                if is_symlink {
                    is_dir = meta.is_dir();
                }
                if fields.size {
                    size = if is_dir { 0 } else { meta.len() };
                }
                if fields.modified {
                    modified = to_ms(meta.modified());
                }
                if !is_hidden && has_hidden_attr(&meta) {
                    is_hidden = true;
                }
            }
            None => {
                if !is_symlink {
                    return None;
                }
                // 失效的符號連結：仍列出來
                if fields.modified
                    && let Ok(link_meta) = std::fs::symlink_metadata(path)
                {
                    modified = to_ms(link_meta.modified());
                    if !is_hidden && has_hidden_attr(&link_meta) {
                        is_hidden = true;
                    }
                }
            }
        }
    }

    let extension = if is_dir {
        None
    } else {
        path.extension()
            .map(|ext| ext.to_string_lossy().to_lowercase())
    };

    Some(DirEntryInfo {
        name,
        path: path.to_string_lossy().into_owned(),
        is_dir,
        is_symlink,
        is_hidden,
        size,
        modified,
        extension,
    })
}

pub fn make_entry(path: &Path) -> Option<DirEntryInfo> {
    make_entry_with(path, None, EntryFields::all())
}

/// 驗證單一檔名／資料夾名稱（不可包含路徑分隔符與非法字元）
pub fn validate_name(name: &str) -> AppResult<()> {
    if name.trim().is_empty() {
        return Err(AppError::new("INVALID_NAME", "name is empty"));
    }
    if name == "." || name == ".." {
        return Err(AppError::new("INVALID_NAME", "invalid name"));
    }
    if name.contains('/') || name.contains('\\') || name.contains('\0') {
        return Err(AppError::new(
            "INVALID_NAME",
            "name contains invalid characters",
        ));
    }
    #[cfg(windows)]
    {
        if name
            .chars()
            .any(|c| c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
            || name.ends_with('.')
            || name.ends_with(' ')
        {
            return Err(AppError::new(
                "INVALID_NAME",
                "name contains invalid characters",
            ));
        }
        let base = name.split('.').next().unwrap_or(name).to_uppercase();
        let reserved = [
            "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7",
            "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
        ];
        if reserved.contains(&base.as_str()) {
            return Err(AppError::new("INVALID_NAME", "reserved name"));
        }
    }
    Ok(())
}
