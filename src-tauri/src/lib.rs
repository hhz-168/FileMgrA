use serde::Serialize;
use std::path::PathBuf;
use std::time::UNIX_EPOCH;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct DirEntryInfo {
    name: String,
    path: String,
    is_dir: bool,
    is_symlink: bool,
    is_hidden: bool,
    size: u64,
    /// Unix epoch 毫秒
    modified: Option<u64>,
    extension: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct DirListing {
    path: String,
    parent: Option<String>,
    entries: Vec<DirEntryInfo>,
}

#[tauri::command]
fn home_dir(app: tauri::AppHandle) -> Result<String, String> {
    use tauri::Manager;

    app.path()
        .home_dir()
        .map(|path| path.to_string_lossy().into_owned())
        .map_err(|err| err.to_string())
}

#[tauri::command]
fn list_dir(path: String) -> Result<DirListing, String> {
    let dir = PathBuf::from(&path);
    let read_dir = std::fs::read_dir(&dir)
        .map_err(|err| format!("無法讀取 {}：{err}", dir.display()))?;

    let mut entries = Vec::new();
    for entry in read_dir.flatten() {
        let entry_path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();

        let Ok(link_meta) = std::fs::symlink_metadata(&entry_path) else {
            continue;
        };
        let is_symlink = link_meta.file_type().is_symlink();
        let target_meta = if is_symlink {
            std::fs::metadata(&entry_path).ok()
        } else {
            Some(link_meta.clone())
        };

        // 失效的符號連結：仍列出來，但當成無法讀取的一般檔案
        let Some(meta) = target_meta else {
            entries.push(DirEntryInfo {
                is_hidden: is_hidden(&name, &link_meta),
                path: entry_path.to_string_lossy().into_owned(),
                name,
                is_dir: false,
                is_symlink,
                size: 0,
                modified: None,
                extension: None,
            });
            continue;
        };

        let is_dir = meta.is_dir();
        let extension = if is_dir {
            None
        } else {
            entry_path
                .extension()
                .map(|ext| ext.to_string_lossy().to_lowercase())
        };
        let modified = meta.modified().ok().and_then(|time| {
            time.duration_since(UNIX_EPOCH)
                .ok()
                .map(|duration| duration.as_millis() as u64)
        });

        entries.push(DirEntryInfo {
            is_hidden: is_hidden(&name, &meta),
            path: entry_path.to_string_lossy().into_owned(),
            name,
            is_dir,
            is_symlink,
            size: if is_dir { 0 } else { meta.len() },
            modified,
            extension,
        });
    }

    // 資料夾排前面，其次依名稱不分大小寫排序
    entries.sort_by_cached_key(|entry| (!entry.is_dir, entry.name.to_lowercase()));

    Ok(DirListing {
        parent: dir.parent().map(|parent| parent.to_string_lossy().into_owned()),
        path: dir.to_string_lossy().into_owned(),
        entries,
    })
}

fn is_hidden(name: &str, meta: &std::fs::Metadata) -> bool {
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

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![home_dir, list_dir])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
