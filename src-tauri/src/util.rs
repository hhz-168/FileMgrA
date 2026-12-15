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
    if name.starts_with('.') {
        return true;
    }

    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // FILE_ATTRIBUTE_HIDDEN = 0x2
        meta.file_attributes() & 0x2 != 0
    }

    #[cfg(not(windows))]
    {
        let _ = meta;
        false
    }
}

pub fn make_entry(path: &Path) -> Option<DirEntryInfo> {
    let name = path.file_name()?.to_string_lossy().into_owned();
    let link_meta = std::fs::symlink_metadata(path).ok()?;
    let is_symlink = link_meta.file_type().is_symlink();
    let target_meta = if is_symlink {
        std::fs::metadata(path).ok()
    } else {
        Some(link_meta.clone())
    };

    let Some(meta) = target_meta else {
        // 失效的符號連結：仍列出來
        return Some(DirEntryInfo {
            is_hidden: is_hidden(&name, &link_meta),
            path: path.to_string_lossy().into_owned(),
            name,
            is_dir: false,
            is_symlink,
            size: 0,
            modified: None,
            extension: None,
        });
    };

    let is_dir = meta.is_dir();
    let extension = if is_dir {
        None
    } else {
        path.extension()
            .map(|ext| ext.to_string_lossy().to_lowercase())
    };
    let modified = to_ms(meta.modified());

    Some(DirEntryInfo {
        is_hidden: is_hidden(&name, &meta),
        path: path.to_string_lossy().into_owned(),
        name,
        is_dir,
        is_symlink,
        size: if is_dir { 0 } else { meta.len() },
        modified,
        extension,
    })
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
        return Err(AppError::new("INVALID_NAME", "name contains invalid characters"));
    }
    #[cfg(windows)]
    {
        if name
            .chars()
            .any(|c| c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
            || name.ends_with('.')
            || name.ends_with(' ')
        {
            return Err(AppError::new("INVALID_NAME", "name contains invalid characters"));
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
