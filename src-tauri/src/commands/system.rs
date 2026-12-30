use crate::error::{AppError, AppResult};
use crate::commands::fs::OpState;
use crate::models::{
    DirStats, DiskSpace, DriveInfo, Failure, FileInfo, PropertiesInfo, PropertiesProgress,
    PropertiesStats, SystemDirs,
};
use crate::util::{is_hidden, to_ms};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use sysinfo::Disks;
use tauri::{AppHandle, Emitter, Manager, State};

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

fn unsupported_properties_scheme(path: &str) -> bool {
    let lower = path.trim_start().to_ascii_lowercase();
    lower.starts_with("smb://")
        || lower.starts_with("webdav://")
        || lower.starts_with("dav://")
        || lower.starts_with("computer://")
}

fn properties_failure(path: &str, err: &AppError) -> Failure {
    Failure {
        path: path.to_string(),
        code: err.code.clone(),
        message: err.message.clone(),
    }
}

fn unsupported_properties_failure(path: &str) -> Failure {
    Failure {
        path: path.to_string(),
        code: "NOT_SUPPORTED".into(),
        message: "properties are not supported for this network location".into(),
    }
}

fn get_file_info_blocking(path: &str) -> AppResult<FileInfo> {
    let p = PathBuf::from(path);
    let link_meta =
        std::fs::symlink_metadata(&p).map_err(|err| AppError::from_io(&err, Some(&p)))?;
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
        .unwrap_or_else(|| path.to_string());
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
}

#[tauri::command]
pub async fn get_file_info(path: String) -> AppResult<FileInfo> {
    if unsupported_properties_scheme(&path) {
        return Err(AppError::new(
            "NOT_SUPPORTED",
            "properties are not supported for this network location",
        ));
    }
    if crate::commands::sftp::is_sftp_path(&path) {
        return crate::commands::sftp::get_file_info(&path).await;
    }
    tauri::async_runtime::spawn_blocking(move || get_file_info_blocking(&path))
        .await
        .map_err(|err| AppError::new("TASK_ERROR", err.to_string()))?
}

fn push_properties_error(out: &mut PropertiesStats, path: &Path, err: &std::io::Error) {
    out.incomplete = true;
    if out.errors.len() < 20 {
        out.errors.push(Failure {
            path: path.to_string_lossy().into_owned(),
            code: AppError::from_io(err, Some(path)).code,
            message: err.to_string(),
        });
    }
}

/// 迭代式遞迴統計，避免深層目錄遞迴爆 stack；不跟隨子孫 symlink。
fn collect_dir_properties(
    dir: &Path,
    out: &mut PropertiesStats,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(&PropertiesStats),
) {
    let mut stack = vec![dir.to_path_buf()];
    let mut seen_since_progress = 0u64;
    while let Some(current) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            out.cancelled = true;
            out.incomplete = true;
            return;
        }
        let entries = match std::fs::read_dir(&current) {
            Ok(entries) => entries,
            Err(err) => {
                push_properties_error(out, &current, &err);
                continue;
            }
        };
        for entry in entries {
            if cancel.load(Ordering::Relaxed) {
                out.cancelled = true;
                out.incomplete = true;
                return;
            }
            let entry = match entry {
                Ok(entry) => entry,
                Err(err) => {
                    push_properties_error(out, &current, &err);
                    continue;
                }
            };
            let path = entry.path();
            let meta = match std::fs::symlink_metadata(&path) {
                Ok(meta) => meta,
                Err(err) => {
                    push_properties_error(out, &path, &err);
                    continue;
                }
            };
            if meta.file_type().is_symlink() {
                out.contained_files += 1;
            } else if meta.is_dir() {
                out.contained_folders += 1;
                stack.push(path);
            } else {
                out.contained_files += 1;
                out.total_size = out.total_size.saturating_add(meta.len());
            }
            seen_since_progress += 1;
            if seen_since_progress >= 512 {
                seen_since_progress = 0;
                on_progress(out);
            }
        }
    }
}

fn collect_dir_stats(dir: &Path, stats: &mut DirStats) {
    let cancel = AtomicBool::new(false);
    let mut out = PropertiesStats::default();
    collect_dir_properties(dir, &mut out, &cancel, &mut |_| {});
    stats.files = out.contained_files;
    stats.folders = out.contained_folders;
    stats.size = out.total_size;
    stats.incomplete = out.incomplete;
}

/// 遞迴統計目錄內的檔案數、子資料夾數與總容量
#[tauri::command]
pub async fn dir_stats(path: String) -> AppResult<DirStats> {
    if unsupported_properties_scheme(&path) {
        return Err(AppError::new(
            "NOT_SUPPORTED",
            "properties are not supported for this network location",
        ));
    }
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
                incomplete: false,
            });
        }
        let mut stats = DirStats::default();
        collect_dir_stats(&p, &mut stats);
        Ok(stats)
    })
    .await
    .map_err(|err| AppError::new("TASK_ERROR", err.to_string()))?
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum LocationStyle {
    Unix,
    WindowsDrive(String),
    Unc(String),
    Sftp(String),
}

fn split_path_components(path: &str) -> (LocationStyle, Vec<String>) {
    let trimmed = path.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("sftp://") {
        let rest = &trimmed[7..];
        let (authority, remote) = match rest.find('/') {
            Some(index) => (&rest[..index], &rest[index..]),
            None => (rest, "/"),
        };
        let mut components = Vec::new();
        for part in remote.split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    components.pop();
                }
                _ => components.push(part.to_string()),
            }
        }
        return (
            LocationStyle::Sftp(authority.to_ascii_lowercase()),
            components,
        );
    }
    let normalized = trimmed.replace('\\', "/");
    if let Some(rest) = normalized.strip_prefix("//") {
        let mut parts = rest.split('/').filter(|part| !part.is_empty());
        let host = parts.next().unwrap_or_default();
        let share = parts.next().unwrap_or_default();
        let root = if share.is_empty() {
            format!("//{host}")
        } else {
            format!("//{host}/{share}")
        };
        let mut components = Vec::new();
        for part in parts {
            match part {
                "." => {}
                ".." => {
                    components.pop();
                }
                _ => components.push(part.to_string()),
            }
        }
        return (LocationStyle::Unc(root.to_ascii_lowercase()), components);
    }
    let bytes = normalized.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        let drive = format!("{}:", (bytes[0] as char).to_ascii_uppercase());
        let mut components = Vec::new();
        for part in normalized[2..].split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    components.pop();
                }
                _ => components.push(part.to_string()),
            }
        }
        return (LocationStyle::WindowsDrive(drive), components);
    }
    let mut components = Vec::new();
    for part in normalized.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                components.pop();
            }
            _ => components.push(part.to_string()),
        }
    }
    (LocationStyle::Unix, components)
}

fn render_location(style: &LocationStyle, components: &[String]) -> String {
    match style {
        LocationStyle::Unix => {
            if components.is_empty() {
                "/".into()
            } else {
                format!("/{}", components.join("/"))
            }
        }
        LocationStyle::WindowsDrive(drive) => {
            if components.is_empty() {
                format!("{drive}\\")
            } else {
                format!("{drive}\\{}", components.join("\\"))
            }
        }
        LocationStyle::Unc(root) => {
            let root = root.replace('/', "\\");
            if components.is_empty() {
                root
            } else {
                format!("{}\\{}", root, components.join("\\"))
            }
        }
        LocationStyle::Sftp(authority) => {
            if components.is_empty() {
                format!("sftp://{authority}/")
            } else {
                format!("sftp://{authority}/{}", components.join("/"))
            }
        }
    }
}

/// Explorer 的 Location：選取項目的共同父目錄；跨磁碟／跨主機回 None。
fn common_parent_location(paths: &[String]) -> Option<String> {
    let mut iter = paths.iter();
    let first = iter.next()?;
    let (style, mut common) = split_path_components(first);
    if !common.is_empty() {
        common.pop();
    }
    for path in iter {
        let (other_style, mut parent) = split_path_components(path);
        if other_style != style {
            return None;
        }
        if !parent.is_empty() {
            parent.pop();
        }
        let windows_like = matches!(
            style,
            LocationStyle::WindowsDrive(_) | LocationStyle::Unc(_)
        );
        let mut index = 0;
        while index < common.len() && index < parent.len() {
            let equal = if windows_like {
                common[index].eq_ignore_ascii_case(&parent[index])
            } else {
                common[index] == parent[index]
            };
            if !equal {
                break;
            }
            index += 1;
        }
        common.truncate(index);
    }
    Some(render_location(&style, &common))
}

fn canonical_like(path: &Path) -> PathBuf {
    if let Ok(canonical) = std::fs::canonicalize(path) {
        return canonical;
    }
    if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
        if let Ok(parent) = std::fs::canonicalize(parent) {
            return parent.join(name);
        }
    }
    path.to_path_buf()
}

fn local_dedup_key(path: &str) -> Vec<String> {
    let canonical = canonical_like(Path::new(path));
    let raw = canonical.to_string_lossy();
    let stripped = if let Some(rest) = raw.strip_prefix("\\\\?\\UNC\\") {
        format!("\\\\{rest}")
    } else if let Some(rest) = raw.strip_prefix("\\\\?\\") {
        rest.to_string()
    } else {
        raw.into_owned()
    };
    let (style, components) = split_path_components(&stripped);
    let mut key = vec![format!("{style:?}")];
    key.extend(components.into_iter().map(|part| {
        #[cfg(windows)]
        {
            part.to_ascii_lowercase()
        }
        #[cfg(not(windows))]
        {
            part
        }
    }));
    key
}

fn sftp_dedup_key(path: &str) -> Vec<String> {
    let (style, components) = split_path_components(path);
    let mut key = vec![format!("{style:?}")];
    key.extend(components);
    key
}

#[derive(Debug)]
struct PropertiesRoot {
    path: String,
    info: FileInfo,
    key: Vec<String>,
}

/// 父子同時選取（或重複選取）只保留最上層，避免大小與內容重複計算。
fn dedupe_roots(roots: Vec<PropertiesRoot>) -> Vec<PropertiesRoot> {
    let mut order: Vec<usize> = (0..roots.len()).collect();
    order.sort_by_key(|&index| roots[index].key.len());
    let mut kept: Vec<usize> = Vec::new();
    for index in order {
        let root = &roots[index];
        let covered = kept.iter().any(|&kept_index| {
            let parent = &roots[kept_index];
            parent.key == root.key
                || (parent.info.is_dir
                    && root.key.len() > parent.key.len()
                    && root.key.starts_with(&parent.key))
        });
        if !covered {
            kept.push(index);
        }
    }
    kept.sort_unstable();
    let mut roots: Vec<Option<PropertiesRoot>> = roots.into_iter().map(Some).collect();
    kept.into_iter()
        .filter_map(|index| roots[index].take())
        .collect()
}

fn local_properties_stats(
    paths: &[String],
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(u64, u64, &PropertiesStats),
) -> PropertiesStats {
    let mut out = PropertiesStats::default();
    let mut roots = Vec::new();
    for path in paths {
        if cancel.load(Ordering::Relaxed) {
            out.cancelled = true;
            out.incomplete = true;
            return out;
        }
        match get_file_info_blocking(path) {
            Ok(info) => roots.push(PropertiesRoot {
                path: path.clone(),
                key: local_dedup_key(path),
                info,
            }),
            Err(err) => {
                out.incomplete = true;
                if out.errors.len() < 20 {
                    out.errors.push(properties_failure(path, &err));
                }
            }
        }
    }
    let roots = dedupe_roots(roots);
    let total_roots = roots.len() as u64;
    for (index, root) in roots.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            out.cancelled = true;
            out.incomplete = true;
            break;
        }
        if root.info.is_dir {
            let processed = index as u64;
            collect_dir_properties(Path::new(&root.path), &mut out, cancel, &mut |stats| {
                on_progress(processed, total_roots, stats)
            });
        } else {
            out.contained_files += 1;
            out.total_size = out.total_size.saturating_add(root.info.size);
        }
        on_progress(index as u64 + 1, total_roots, &out);
        if out.cancelled {
            break;
        }
    }
    out
}

#[tauri::command]
pub async fn properties_info(
    state: State<'_, OpState>,
    op_id: String,
    paths: Vec<String>,
) -> AppResult<PropertiesInfo> {
    let cancel = state
        .cancels
        .lock()
        .unwrap()
        .entry(op_id)
        .or_insert_with(|| Arc::new(AtomicBool::new(false)))
        .clone();
    let mut results: Vec<Option<Result<FileInfo, Failure>>> =
        std::iter::repeat_with(|| None).take(paths.len()).collect();
    let local: Vec<(usize, String)> = paths
        .iter()
        .enumerate()
        .filter(|(_, path)| {
            !unsupported_properties_scheme(path)
                && !crate::commands::sftp::is_sftp_path(path)
        })
        .map(|(index, path)| (index, path.clone()))
        .collect();
    if !local.is_empty() {
        let cancel_clone = cancel.clone();
        let local_results = tauri::async_runtime::spawn_blocking(move || {
            let mut results = Vec::new();
            for (index, path) in local {
                if cancel_clone.load(Ordering::Relaxed) {
                    break;
                }
                let result = get_file_info_blocking(&path)
                    .map_err(|err| properties_failure(&path, &err));
                results.push((index, result));
            }
            results
        })
        .await
        .map_err(|err| AppError::new("TASK_ERROR", err.to_string()))?;
        for (index, result) in local_results {
            results[index] = Some(result);
        }
    }
    for (index, path) in paths.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        if results[index].is_some() {
            continue;
        }
        results[index] = Some(if unsupported_properties_scheme(path) {
            Err(unsupported_properties_failure(path))
        } else {
            crate::commands::sftp::get_file_info(path)
                .await
                .map_err(|err| properties_failure(path, &err))
        });
    }

    let mut info = PropertiesInfo::default();
    let mut successful_paths = Vec::new();
    for result in results.into_iter().flatten() {
        match result {
            Ok(item) => {
                if item.is_dir {
                    info.selected_folders += 1;
                } else {
                    info.selected_files += 1;
                }
                successful_paths.push(item.path.clone());
                info.items.push(item);
            }
            Err(failure) => info.errors.push(failure),
        }
    }
    info.location = common_parent_location(&successful_paths);
    Ok(info)
}

fn begin_properties_stats_state(state: &OpState, op_id: String) -> Arc<AtomicBool> {
    state
        .cancels
        .lock()
        .unwrap()
        .entry(op_id)
        .or_insert_with(|| Arc::new(AtomicBool::new(false)))
        .clone()
}

fn end_properties_stats_state(state: &OpState, op_id: &str) {
    state.cancels.lock().unwrap().remove(op_id);
}

#[tauri::command]
pub fn begin_properties_stats(state: State<'_, OpState>, op_id: String) {
    let _ = begin_properties_stats_state(&state, op_id);
}

/// 關閉屬性窗時前端呼叫：取消旗標本身由 cancel_operation 設定，
/// 這裡釋放 registry 項目；執行中任務持有 Arc 旗標，仍會收到取消。
#[tauri::command]
pub fn end_properties_stats(state: State<'_, OpState>, op_id: String) {
    end_properties_stats_state(&state, &op_id);
}

fn merge_properties_stats(target: &mut PropertiesStats, source: PropertiesStats) {
    target.contained_files += source.contained_files;
    target.contained_folders += source.contained_folders;
    target.total_size = target.total_size.saturating_add(source.total_size);
    target.incomplete |= source.incomplete;
    target.cancelled |= source.cancelled;
    for error in source.errors {
        if target.errors.len() < 20 {
            target.errors.push(error);
        }
    }
}

#[tauri::command]
pub async fn properties_stats(
    app: AppHandle,
    state: State<'_, OpState>,
    op_id: String,
    paths: Vec<String>,
) -> AppResult<PropertiesStats> {
    let cancel = state
        .cancels
        .lock()
        .unwrap()
        .entry(op_id.clone())
        .or_insert_with(|| Arc::new(AtomicBool::new(false)))
        .clone();
    let result = properties_stats_inner(app, &op_id, paths, &cancel).await;
    state.cancels.lock().unwrap().remove(&op_id);
    result
}

async fn properties_stats_inner(
    app: AppHandle,
    op_id: &str,
    paths: Vec<String>,
    cancel: &Arc<AtomicBool>,
) -> AppResult<PropertiesStats> {
    let mut out = PropertiesStats::default();
    let mut local_paths = Vec::new();
    let mut sftp_paths = Vec::new();
    for path in paths {
        if unsupported_properties_scheme(&path) {
            out.incomplete = true;
            if out.errors.len() < 20 {
                out.errors.push(unsupported_properties_failure(&path));
            }
        } else if crate::commands::sftp::is_sftp_path(&path) {
            sftp_paths.push(path);
        } else {
            local_paths.push(path);
        }
    }
    let total_selected = (local_paths.len() + sftp_paths.len()) as u64;

    if !local_paths.is_empty() && !cancel.load(Ordering::Relaxed) {
        let cancel_clone = cancel.clone();
        let app_clone = app.clone();
        let op_id_clone = op_id.to_string();
        let local_stats = tauri::async_runtime::spawn_blocking(move || {
            local_properties_stats(&local_paths, &cancel_clone, &mut |processed, _total, stats| {
                let _ = app_clone.emit(
                    "properties-progress",
                    PropertiesProgress {
                        op_id: op_id_clone.clone(),
                        processed_roots: processed,
                        total_roots: total_selected,
                        contained_files: stats.contained_files,
                        contained_folders: stats.contained_folders,
                        total_size: stats.total_size,
                    },
                );
            })
        })
        .await
        .map_err(|err| AppError::new("TASK_ERROR", err.to_string()))?;
        merge_properties_stats(&mut out, local_stats);
    }

    if !sftp_paths.is_empty() && !out.cancelled {
        let mut roots = Vec::new();
        for path in &sftp_paths {
            if cancel.load(Ordering::Relaxed) {
                out.cancelled = true;
                out.incomplete = true;
                break;
            }
            match crate::commands::sftp::get_file_info(path).await {
                Ok(info) => roots.push(PropertiesRoot {
                    path: path.clone(),
                    key: sftp_dedup_key(path),
                    info,
                }),
                Err(err) => {
                    out.incomplete = true;
                    if out.errors.len() < 20 {
                        out.errors.push(properties_failure(path, &err));
                    }
                }
            }
        }
        let roots = dedupe_roots(roots);
        for root in roots {
            if cancel.load(Ordering::Relaxed) {
                out.cancelled = true;
                out.incomplete = true;
                break;
            }
            if root.info.is_dir {
                let base_files = out.contained_files;
                let base_folders = out.contained_folders;
                let base_size = out.total_size;
                let app_progress = app.clone();
                let op_progress = op_id.to_string();
                match crate::commands::sftp::dir_stats_cancellable(
                    &root.path,
                    cancel,
                    &mut |stats| {
                        let _ = app_progress.emit(
                            "properties-progress",
                            PropertiesProgress {
                                op_id: op_progress.clone(),
                                processed_roots: total_selected.saturating_sub(1),
                                total_roots: total_selected,
                                contained_files: base_files + stats.files,
                                contained_folders: base_folders + stats.folders,
                                total_size: base_size.saturating_add(stats.size),
                            },
                        );
                    },
                )
                .await
                {
                    Ok(stats) => {
                        out.contained_files += stats.files;
                        out.contained_folders += stats.folders;
                        out.total_size = out.total_size.saturating_add(stats.size);
                        out.incomplete |= stats.incomplete;
                    }
                    Err(err) => {
                        out.incomplete = true;
                        if out.errors.len() < 20 {
                            out.errors.push(properties_failure(&root.path, &err));
                        }
                    }
                }
            } else {
                out.contained_files += 1;
                out.total_size = out.total_size.saturating_add(root.info.size);
            }
            let _ = app.emit(
                "properties-progress",
                PropertiesProgress {
                    op_id: op_id.to_string(),
                    processed_roots: total_selected,
                    total_roots: total_selected,
                    contained_files: out.contained_files,
                    contained_folders: out.contained_folders,
                    total_size: out.total_size,
                },
            );
        }
    }

    if cancel.load(Ordering::Relaxed) {
        out.cancelled = true;
        out.incomplete = true;
    }
    Ok(out)
}

#[cfg(test)]
mod properties_tests {
    use super::*;
    use std::fs;

    fn tmp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "filemgra-properties-{}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn stats_for(paths: &[PathBuf]) -> PropertiesStats {
        let paths: Vec<String> = paths
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect();
        local_properties_stats(&paths, &AtomicBool::new(false), &mut |_, _, _| {})
    }

    #[test]
    fn multi_selection_aggregates_files_and_folder_contents() {
        let dir = tmp_dir("aggregate");
        fs::write(dir.join("a.txt"), b"abc").unwrap();
        fs::write(dir.join("b.log"), b"12345").unwrap();
        fs::create_dir_all(dir.join("folder/sub")).unwrap();
        fs::write(dir.join("folder/c.bin"), b"1234567").unwrap();
        fs::write(dir.join("folder/sub/d.bin"), b"xy").unwrap();

        let stats = stats_for(&[dir.join("a.txt"), dir.join("b.log"), dir.join("folder")]);
        assert_eq!(stats.contained_files, 4);
        assert_eq!(stats.contained_folders, 1);
        assert_eq!(stats.total_size, 17);
        assert!(!stats.incomplete);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn parent_and_child_selection_does_not_double_count() {
        let dir = tmp_dir("dedupe");
        fs::create_dir_all(dir.join("folder/sub")).unwrap();
        fs::write(dir.join("folder/a.txt"), b"1234").unwrap();
        fs::write(dir.join("folder/sub/b.txt"), b"12").unwrap();

        let stats = stats_for(&[
            dir.join("folder/sub/b.txt"),
            dir.join("folder"),
            dir.join("folder/a.txt"),
            dir.join("folder"),
        ]);
        assert_eq!(stats.contained_files, 2);
        assert_eq!(stats.contained_folders, 1);
        assert_eq!(stats.total_size, 6);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn empty_folder_contributes_zero_contents() {
        let dir = tmp_dir("empty");
        fs::create_dir(dir.join("empty")).unwrap();
        fs::write(dir.join("a.txt"), b"abc").unwrap();
        let stats = stats_for(&[dir.join("empty"), dir.join("a.txt")]);
        assert_eq!(stats.contained_files, 1);
        assert_eq!(stats.contained_folders, 0);
        assert_eq!(stats.total_size, 3);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn readonly_mixed_selection_is_visible_from_items() {
        let dir = tmp_dir("readonly");
        let readonly = dir.join("readonly.txt");
        let writable = dir.join("writable.txt");
        fs::write(&readonly, b"x").unwrap();
        fs::write(&writable, b"y").unwrap();
        let mut permissions = fs::metadata(&readonly).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&readonly, permissions).unwrap();

        let readonly_info = get_file_info_blocking(&readonly.to_string_lossy()).unwrap();
        let writable_info = get_file_info_blocking(&writable.to_string_lossy()).unwrap();
        assert!(readonly_info.readonly);
        assert!(!writable_info.readonly);

        let mut permissions = fs::metadata(&readonly).unwrap().permissions();
        permissions.set_readonly(false);
        let _ = fs::set_permissions(&readonly, permissions);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn common_parent_location_matches_explorer_semantics() {
        assert_eq!(
            common_parent_location(&[
                "/home/ken/docs/a.txt".into(),
                "/home/ken/docs/sub/b.txt".into(),
            ]),
            Some("/home/ken/docs".into())
        );
        assert_eq!(
            common_parent_location(&["C:\\Users\\Ken\\a.txt".into(), "D:\\b.txt".into()]),
            None
        );
        assert_eq!(
            common_parent_location(&[
                "sftp://host/home/ken/a.txt".into(),
                "sftp://host/home/ken/sub/b.txt".into(),
            ]),
            Some("sftp://host/home/ken".into())
        );
    }

    #[test]
    fn progress_reports_partial_counts_before_completion() {
        let dir = tmp_dir("progress");
        for index in 0..600 {
            fs::write(dir.join(format!("f{index}.txt")), b"x").unwrap();
        }
        let paths = vec![dir.to_string_lossy().into_owned()];
        let mut partials = Vec::new();
        let stats = local_properties_stats(
            &paths,
            &AtomicBool::new(false),
            &mut |_processed, _total, stats| partials.push(stats.contained_files),
        );
        assert_eq!(stats.contained_files, 600);
        assert!(partials.iter().any(|count| *count > 0 && *count < 600));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn rapid_begin_cancel_end_cycles_release_registry() {
        let state = OpState::default();
        for index in 0..50 {
            let op_id = format!("properties-{index}");
            let cancel = begin_properties_stats_state(&state, op_id.clone());
            cancel.store(true, Ordering::Relaxed);
            end_properties_stats_state(&state, &op_id);
            assert!(cancel.load(Ordering::Relaxed));
        }
        assert!(state.cancels.lock().unwrap().is_empty());
    }

    #[test]
    fn cancelled_stats_stops_without_counting() {
        let dir = tmp_dir("cancelled");
        fs::write(dir.join("a.txt"), b"abc").unwrap();
        let paths = vec![dir.join("a.txt").to_string_lossy().into_owned()];
        let stats = local_properties_stats(&paths, &AtomicBool::new(true), &mut |_, _, _| {});
        assert!(stats.cancelled);
        assert_eq!(stats.contained_files, 0);
        let _ = fs::remove_dir_all(dir);
    }
}
