use crate::error::{AppError, AppResult};
use crate::models::{DirStats, DiskSpace, DriveInfo, FileInfo, SystemDirs};
use crate::util::{is_hidden, to_ms};
use std::path::{Path, PathBuf};
use sysinfo::Disks;
use tauri::{AppHandle, Manager};

#[tauri::command]
pub fn home_dir(app: AppHandle) -> AppResult<String> {
    app.path()
        .home_dir()
        .map(|path| path.to_string_lossy().into_owned())
        .map_err(|err| AppError::new("NO_HOME", err.to_string()))
}

#[tauri::command]
pub fn get_system_dirs(app: AppHandle) -> AppResult<SystemDirs> {
    let path = app.path();
    Ok(SystemDirs {
        home: path
            .home_dir()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default(),
        desktop: path.desktop_dir().ok().map(|p| p.to_string_lossy().into_owned()),
        documents: path.document_dir().ok().map(|p| p.to_string_lossy().into_owned()),
        downloads: path.download_dir().ok().map(|p| p.to_string_lossy().into_owned()),
        pictures: path.picture_dir().ok().map(|p| p.to_string_lossy().into_owned()),
        music: path.audio_dir().ok().map(|p| p.to_string_lossy().into_owned()),
        videos: path.video_dir().ok().map(|p| p.to_string_lossy().into_owned()),
    })
}

#[tauri::command]
pub async fn list_drives() -> Vec<DriveInfo> {
    tauri::async_runtime::spawn_blocking(list_drives_blocking)
        .await
        .unwrap_or_default()
}

fn list_drives_blocking() -> Vec<DriveInfo> {
    let Ok(disks) = Disks::new_with_refreshed_list() else {
        return Vec::new();
    };
    let mut drives: Vec<DriveInfo> = disks
        .iter()
        .map(|disk| DriveInfo {
            name: disk.name().to_string_lossy().into_owned(),
            path: disk.mount_point().to_string_lossy().into_owned(),
            file_system: disk.file_system().to_string_lossy().into_owned(),
            total_space: disk.total_space(),
            available_space: disk.available_space(),
            is_removable: disk.is_removable(),
            is_system: false,
        })
        .collect();
    drives.sort_by(|a, b| a.path.cmp(&b.path));
    drives
}

#[cfg(windows)]
fn find_disk(path: &Path) -> Option<DiskSpace> {
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    use windows::core::PCWSTR;

    let raw = path.to_string_lossy();
    // 網路位置（UNC／網路磁碟）不查磁碟空間：避免網路中斷時阻塞，也避免枚舉系統磁碟。
    if crate::util::is_network_path(&raw) {
        return None;
    }
    let wide: Vec<u16> = raw.encode_utf16().chain(std::iter::once(0)).collect();
    let mut available = 0u64;
    let mut total = 0u64;
    unsafe {
        GetDiskFreeSpaceExW(
            PCWSTR(wide.as_ptr()),
            Some(&mut available),
            Some(&mut total),
            None,
        )
        .ok()?;
    }
    let mount_point = raw
        .get(..3)
        .filter(|prefix| prefix.as_bytes().get(1) == Some(&b':'))
        .map(|prefix| prefix.to_string())
        .unwrap_or(raw.into_owned());
    Some(DiskSpace {
        total,
        available,
        mount_point,
    })
}

#[cfg(not(windows))]
fn find_disk(path: &Path) -> Option<DiskSpace> {
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path));
    let disks = Disks::new_with_refreshed_list().ok()?;
    disks
        .iter()
        .filter(|disk| target.starts_with(disk.mount_point()))
        .max_by_key(|disk| disk.mount_point().as_os_str().len())
        .map(|disk| DiskSpace {
            total: disk.total_space(),
            available: disk.available_space(),
            mount_point: disk.mount_point().to_string_lossy().into_owned(),
        })
}

#[tauri::command]
pub async fn disk_space(path: String) -> AppResult<DiskSpace> {
    tauri::async_runtime::spawn_blocking(move || {
        find_disk(Path::new(&path))
            .ok_or_else(|| AppError::new("NO_DISK", "no disk found for path"))
    })
    .await
    .map_err(|err| AppError::new("TASK_ERROR", err.to_string()))?
}

#[tauri::command]
pub async fn get_file_info(path: String) -> AppResult<FileInfo> {
    if crate::commands::sftp::is_sftp_path(&path) {
        return crate::commands::sftp::get_file_info(&path).await;
    }
    tauri::async_runtime::spawn_blocking(move || {
        let p = PathBuf::from(&path);
        let link_meta = std::fs::symlink_metadata(&p).map_err(|err| AppError::from_io(&err, Some(&p)))?;
        let is_symlink = link_meta.file_type().is_symlink();
        let link_target = if is_symlink {
            std::fs::read_link(&p)
                .ok()
                .map(|t| t.to_string_lossy().into_owned())
        } else {
            None
        };
        let meta = if is_symlink {
            std::fs::metadata(&p).unwrap_or_else(|_| link_meta.clone())
        } else {
            link_meta.clone()
        };
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.clone());
        let is_dir = meta.is_dir();
        let extension = if is_dir {
            None
        } else {
            p.extension().map(|e| e.to_string_lossy().to_lowercase())
        };
        let mode = {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                Some(format!("{:o}", meta.permissions().mode() & 0o7777))
            }
            #[cfg(not(unix))]
            {
                None
            }
        };
        Ok(FileInfo {
            is_hidden: is_hidden(&name, &meta),
            name,
            path: p.to_string_lossy().into_owned(),
            is_dir,
            is_symlink,
            size: if is_dir { 0 } else { meta.len() },
            created: to_ms(meta.created()),
            modified: to_ms(meta.modified()),
            accessed: to_ms(meta.accessed()),
            readonly: meta.permissions().readonly(),
            extension,
            mode,
            link_target,
        })
    })
    .await
    .map_err(|err| AppError::new("TASK_ERROR", err.to_string()))?
}

fn collect_dir_stats(dir: &Path, stats: &mut DirStats) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            // 不跟隨符號連結，避免無限迴圈；連結本身計入檔案數
            stats.files += 1;
            continue;
        }
        if meta.is_dir() {
            stats.folders += 1;
            collect_dir_stats(&path, stats);
        } else {
            stats.files += 1;
            stats.size = stats.size.saturating_add(meta.len());
        }
    }
}

/// 遞迴統計目錄內的檔案數、子資料夾數與總容量
#[tauri::command]
pub async fn dir_stats(path: String) -> AppResult<DirStats> {
    if crate::commands::sftp::is_sftp_path(&path) {
        return crate::commands::sftp::dir_stats(&path).await;
    }
    tauri::async_runtime::spawn_blocking(move || {
        let p = PathBuf::from(&path);
        // 與 get_file_info 一致：最上層若為指向目錄的符號連結，跟隨至目標目錄統計
        let meta = std::fs::metadata(&p).map_err(|err| AppError::from_io(&err, Some(&p)))?;
        if !meta.is_dir() {
            return Ok(DirStats {
                files: 1,
                folders: 0,
                size: meta.len(),
            });
        }
        let mut stats = DirStats::default();
        collect_dir_stats(&p, &mut stats);
        Ok(stats)
    })
    .await
    .map_err(|err| AppError::new("TASK_ERROR", err.to_string()))?
}
