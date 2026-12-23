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

/// 依路徑字串解析 Windows 路徑所屬的磁碟區識別字串（純字串處理，不做 I/O）。
/// - `C:\...` → `c:`
/// - `\\host\share\...`、`\\?\UNC\host\share\...` → `\\host\share`
/// 無法辨識時回傳 None。
#[cfg_attr(not(windows), allow(dead_code))]
pub fn windows_volume_key(path: &str) -> Option<String> {
    let mut p = path.trim().replace('/', "\\");
    if let Some(rest) = p.strip_prefix("\\\\?\\UNC\\") {
        p = format!("\\\\{rest}");
    } else if let Some(rest) = p.strip_prefix("\\\\?\\") {
        p = rest.to_string();
    }
    if let Some(rest) = p.strip_prefix("\\\\") {
        let mut parts = rest.split('\\').filter(|s| !s.is_empty());
        let host = parts.next()?;
        let share = parts.next()?;
        return Some(format!("\\\\{host}\\{share}").to_ascii_lowercase());
    }
    let bytes = p.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        return Some(format!("{}:", (bytes[0] as char).to_ascii_lowercase()));
    }
    None
}

/// 判斷來源與目的地是否位於同一磁碟區（同一檔案系統）。
/// - Unix／macOS：比較 `st_dev`
/// - Windows：比較磁碟代號，或 UNC 的 `\\host\share`
/// 無法判斷時回傳 false（視為不同磁碟區，會採用較安全的複製）。
pub fn same_volume(src: &Path, dst: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // 來源以 symlink_metadata 判斷（移動的是連結本身）；目的地為目錄，追蹤連結
        match (std::fs::symlink_metadata(src), std::fs::metadata(dst)) {
            (Ok(a), Ok(b)) => a.dev() == b.dev(),
            _ => false,
        }
    }
    #[cfg(windows)]
    {
        match (
            windows_volume_key(&src.to_string_lossy()),
            windows_volume_key(&dst.to_string_lossy()),
        ) {
            (Some(a), Some(b)) => a == b,
            _ => false,
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (src, dst);
        false
    }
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
    cached_meta: Option<std::fs::Metadata>,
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
        // cached_meta 來自 DirEntry::metadata()：Windows 是 FindNextFile 已回傳的
        // 資料，不需逐檔 stat（3 萬檔逐檔 symlink_metadata 實測約 2.9 秒）。
        // 符號連結仍要追蹤目標，改用 fs::metadata。
        let meta = if is_symlink {
            std::fs::metadata(path).ok()
        } else if cached_meta.is_some() {
            cached_meta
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
    make_entry_with(path, None, None, EntryFields::all())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_volume_key_parses_drive_and_unc() {
        assert_eq!(windows_volume_key("C:\\a\\b").as_deref(), Some("c:"));
        assert_eq!(windows_volume_key("d:/x").as_deref(), Some("d:"));
        assert_eq!(
            windows_volume_key("\\\\Host\\Share\\dir\\f").as_deref(),
            Some("\\\\host\\share")
        );
        assert_eq!(
            windows_volume_key("\\\\?\\UNC\\host\\share\\x").as_deref(),
            Some("\\\\host\\share")
        );
        assert_eq!(windows_volume_key("\\\\?\\E:\\x").as_deref(), Some("e:"));
        assert_eq!(windows_volume_key("/unix/path"), None);
    }

    #[test]
    fn same_volume_true_for_siblings_in_same_dir() {
        let dir = std::env::temp_dir().join(format!("same_volume_{}", unique_id("t")));
        std::fs::create_dir_all(dir.join("a")).unwrap();
        std::fs::create_dir_all(dir.join("b")).unwrap();
        let file = dir.join("a").join("f.txt");
        std::fs::write(&file, b"x").unwrap();
        assert!(same_volume(&file, &dir.join("b")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
