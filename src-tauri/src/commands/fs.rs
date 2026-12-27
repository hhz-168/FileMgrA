use crate::error::{AppError, AppResult};
use crate::models::{
    ConflictInfo, DirEntryInfo, DirListing, Failure, ListFields, OpProgress, OpResult,
};
use crate::util::{EntryFields, make_entry_with, same_volume, validate_name};
use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tauri::{AppHandle, Emitter, State};

const MAX_ENTRIES: usize = 50_000;

#[derive(Clone, Default)]
pub struct OpState {
    pub cancels: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
}

fn is_cancelled(flag: &Arc<AtomicBool>) -> bool {
    flag.load(Ordering::Relaxed)
}

/// Windows UNC 路徑只剩伺服器名稱時（`\\host` 或 `\\host\`）回傳 host。
#[cfg(windows)]
fn unc_server_root(path: &str) -> Option<&str> {
    let rest = path.strip_prefix("\\\\")?;
    let trimmed = rest.trim_end_matches(['\\', '/']);
    if trimmed.is_empty() || trimmed.contains('\\') || trimmed.contains('/') {
        return None;
    }
    Some(trimmed)
}

/// Windows UNC 路徑只到共用資料夾根層（`\\host\share`）時回傳 `\\host` 作為上層。
#[cfg(windows)]
fn unc_share_parent(path: &Path) -> Option<String> {
    let raw = path.to_string_lossy();
    let rest = raw.strip_prefix("\\\\")?;
    let trimmed = rest.trim_end_matches(['\\', '/']);
    let mut parts = trimmed.split('\\');
    let host = parts.next()?;
    let share = parts.next()?;
    if parts.next().is_some() || host.is_empty() || share.is_empty() {
        return None;
    }
    Some(format!("\\\\{}", host))
}

/// 前端效能埋點：僅在 FILEMGRA_PERF 設定時輸出到 stderr，平時零成本。
#[tauri::command]
pub fn perf_log(msg: String) {
    if std::env::var_os("FILEMGRA_PERF").is_some() {
        eprintln!("[perf] {msg}");
    }
}

/// list_dir 的精簡 IPC 格式：entry 以 tuple 傳輸
/// [name, flags(bit0=isDir, bit1=isSymlink, bit2=isHidden), size, modified]，
/// path 由前端以 listing.path + name 重組、extension 由 name 推導。
/// 3 萬檔時 JSON 約 4.5MB → 1.4MB，序列化/傳輸/parse 都明顯變快。
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactListing {
    pub path: String,
    pub parent: Option<String>,
    pub entries: Vec<(String, u8, u64, Option<u64>)>,
    pub truncated: bool,
}

impl From<DirListing> for CompactListing {
    fn from(listing: DirListing) -> Self {
        Self {
            path: listing.path,
            parent: listing.parent,
            truncated: listing.truncated,
            entries: listing
                .entries
                .into_iter()
                .map(|entry| {
                    let flags = (entry.is_dir as u8)
                        | ((entry.is_symlink as u8) << 1)
                        | ((entry.is_hidden as u8) << 2);
                    (entry.name, flags, entry.size, entry.modified)
                })
                .collect(),
        }
    }
}

#[tauri::command]
pub async fn list_dir(
    path: String,
    fields: Option<ListFields>,
) -> AppResult<CompactListing> {
    if crate::commands::sftp::is_sftp_path(&path) {
        return crate::commands::sftp::list_dir(&path, fields)
            .await
            .map(CompactListing::from);
    }
    // 放到背景執行緒：中斷的 SMB/UNC 路徑可能讓 read_dir / NetShareEnum 阻塞數十秒，
    // 不可佔用 Tauri 主執行緒或 async 執行緒，否則整個視窗會停住。
    tauri::async_runtime::spawn_blocking(move || list_dir_blocking(path, fields))
        .await
        .map_err(|err| AppError::new("TASK_ERROR", err.to_string()))?
        .map(CompactListing::from)
}

pub(crate) fn list_dir_blocking(path: String, fields: Option<ListFields>) -> AppResult<DirListing> {
    // Windows：`\\host` 無法用一般檔案 API 列舉，改以 NetShareEnum 列出共用資料夾
    #[cfg(windows)]
    if let Some(host) = unc_server_root(&path) {
        let shares = crate::commands::network::windows_list_shares(host)?;
        let entries: Vec<DirEntryInfo> = shares
            .into_iter()
            .map(|(name, _remark)| DirEntryInfo {
                path: format!("\\\\{}\\{}", host, name),
                name,
                is_dir: true,
                is_symlink: false,
                is_hidden: false,
                size: 0,
                modified: None,
                extension: None,
            })
            .collect();
        return Ok(DirListing {
            path: format!("\\\\{}", host),
            parent: None,
            entries,
            truncated: false,
        });
    }

    let dir = PathBuf::from(&path);
    let read_dir = fs::read_dir(&dir).map_err(|err| AppError::from_io(&err, Some(&dir)))?;
    let wanted = fields.unwrap_or(ListFields {
        size: true,
        modified: true,
    });
    let entry_fields = EntryFields {
        size: wanted.size,
        modified: wanted.modified,
    };

    let perf_t0 = Instant::now();
    let mut entries: Vec<DirEntryInfo> = Vec::new();
    let mut truncated = false;
    for entry in read_dir.flatten() {
        if entries.len() >= MAX_ENTRIES {
            truncated = true;
            break;
        }
        let file_type = entry.file_type().ok();
        let cached_meta = entry.metadata().ok();
        if let Some(info) =
            make_entry_with(&entry.path(), file_type, cached_meta, entry_fields)
        {
            entries.push(info);
        }
    }

    if std::env::var_os("FILEMGRA_PERF").is_some() {
        eprintln!(
            "[perf] list_dir {} entries={} enum+meta={:?}",
            path,
            entries.len(),
            perf_t0.elapsed()
        );
    }

    #[cfg(windows)]
    let parent = dir
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .or_else(|| unc_share_parent(&dir));
    #[cfg(not(windows))]
    let parent = dir.parent().map(|p| p.to_string_lossy().into_owned());

    Ok(DirListing {
        parent,
        path: dir.to_string_lossy().into_owned(),
        entries,
        truncated,
    })
}

#[tauri::command]
pub async fn mkdir(parent: String, name: String) -> AppResult<String> {
    validate_name(&name)?;
    if crate::commands::sftp::is_sftp_path(&parent) {
        return crate::commands::sftp::mkdir(&parent, &name).await;
    }
    tauri::async_runtime::spawn_blocking(move || {
        validate_name(&name)?;
        let dir = PathBuf::from(&parent).join(&name);
        if fs::symlink_metadata(&dir).is_ok() {
            return Err(AppError::new("ALREADY_EXISTS", "already exists")
                .with_params(serde_json::json!({ "name": name })));
        }
        fs::create_dir(&dir).map_err(|err| AppError::from_io(&err, Some(&dir)))?;
        Ok(dir.to_string_lossy().into_owned())
    })
    .await
    .map_err(|err| AppError::new("TASK_ERROR", err.to_string()))?
}

/// 建立空白檔案（同名已存在時回傳 ALREADY_EXISTS）。
#[tauri::command]
pub async fn create_file(parent: String, name: String) -> AppResult<String> {
    validate_name(&name)?;
    if crate::commands::sftp::is_sftp_path(&parent) {
        return crate::commands::sftp::create_file(&parent, &name).await;
    }
    tauri::async_runtime::spawn_blocking(move || {
        validate_name(&name)?;
        let file_path = PathBuf::from(&parent).join(&name);
        if fs::symlink_metadata(&file_path).is_ok() {
            return Err(AppError::new("ALREADY_EXISTS", "already exists")
                .with_params(serde_json::json!({ "name": name })));
        }
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&file_path)
            .map_err(|err| {
                if err.kind() == std::io::ErrorKind::AlreadyExists {
                    AppError::new("ALREADY_EXISTS", "already exists")
                        .with_params(serde_json::json!({ "name": name }))
                } else {
                    AppError::from_io(&err, Some(&file_path))
                }
            })?;
        Ok(file_path.to_string_lossy().into_owned())
    })
    .await
    .map_err(|err| AppError::new("TASK_ERROR", err.to_string()))?
}

#[tauri::command]
pub async fn rename(path: String, new_name: String) -> AppResult<String> {
    validate_name(&new_name)?;
    if crate::commands::sftp::is_sftp_path(&path) {
        return crate::commands::sftp::rename(&path, &new_name).await;
    }
    tauri::async_runtime::spawn_blocking(move || {
        validate_name(&new_name)?;
        let src = PathBuf::from(&path);
        fs::symlink_metadata(&src).map_err(|err| AppError::from_io(&err, Some(&src)))?;
        let parent = src
            .parent()
            .ok_or_else(|| AppError::new("INVALID_PATH", "cannot rename root"))?;
        let dest = parent.join(&new_name);

        if fs::symlink_metadata(&dest).is_ok() {
            let same = match (fs::canonicalize(&src), fs::canonicalize(&dest)) {
                (Ok(a), Ok(b)) => a == b,
                _ => false,
            };
            if !same {
                return Err(AppError::new("ALREADY_EXISTS", "already exists")
                    .with_params(serde_json::json!({ "name": new_name })));
            }
        }
        fs::rename(&src, &dest).map_err(|err| AppError::from_io(&err, Some(&src)))?;
        Ok(dest.to_string_lossy().into_owned())
    })
    .await
    .map_err(|err| AppError::new("TASK_ERROR", err.to_string()))?
}

fn remove_any(path: &Path) -> AppResult<()> {
    let meta = fs::symlink_metadata(path).map_err(|err| AppError::from_io(&err, Some(path)))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        fs::remove_file(path).map_err(|err| AppError::from_io(&err, Some(path)))
    } else {
        fs::remove_dir_all(path).map_err(|err| AppError::from_io(&err, Some(path)))
    }
}

fn set_local_permissions(path: &str, mode: u32) -> AppResult<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let p = PathBuf::from(path);
        // 使用 fs::set_permissions（chmod），對符號連結會作用在目標上，與 SFTP 行為一致
        let perms = <fs::Permissions as PermissionsExt>::from_mode(mode & 0o777);
        fs::set_permissions(&p, perms).map_err(|err| AppError::from_io(&err, Some(&p)))
    }
    #[cfg(not(unix))]
    {
        let _ = (path, mode);
        Err(AppError::new(
            "PERMISSIONS_UNSUPPORTED",
            "此平台不支援 POSIX 權限",
        ))
    }
}

/// 變更本機（Linux／macOS）或 SFTP／SCP 檔案的 POSIX 權限（僅支援 000–777）。
#[tauri::command]
pub async fn set_file_permissions(paths: Vec<String>, mode: u32) -> AppResult<OpResult> {
    if mode > 0o777 {
        return Err(AppError::new("INVALID_INPUT", "mode must be between 000 and 777"));
    }
    let mut result = OpResult::default();
    let mut local_paths = Vec::new();
    for path in paths {
        if crate::commands::sftp::is_sftp_path(&path) {
            match crate::commands::sftp::set_permissions(&path, mode).await {
                Ok(()) => result.succeeded.push(path),
                Err(err) => result.failed.push(Failure {
                    path,
                    code: err.code,
                    message: err.message,
                }),
            }
        } else {
            local_paths.push(path);
        }
    }
    if !local_paths.is_empty() {
        let local_result = tauri::async_runtime::spawn_blocking(move || {
            let mut result = OpResult::default();
            for path in local_paths {
                match set_local_permissions(&path, mode) {
                    Ok(()) => result.succeeded.push(path),
                    Err(err) => result.failed.push(Failure {
                        path,
                        code: err.code,
                        message: err.message,
                    }),
                }
            }
            result
        })
        .await
        .map_err(|err| AppError::new("TASK_ERROR", err.to_string()))?;
        result.succeeded.extend(local_result.succeeded);
        result.failed.extend(local_result.failed);
    }
    Ok(result)
}

#[tauri::command]
pub async fn delete_to_trash(paths: Vec<String>) -> AppResult<OpResult> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut result = OpResult::default();
        for path in paths {
            // 網路位置（UNC、SMB、WebDAV、SFTP、遠端磁碟）沒有可用的回收桶，
            // 直接回報不支援，由前端改用永久刪除；不嘗試 trash，避免系統回傳難懂的錯誤
            if crate::util::is_network_path(&path) {
                result.failed.push(Failure {
                    path,
                    code: "NOT_SUPPORTED".into(),
                    message: "網路位置不支援移至回收桶，請使用永久刪除".into(),
                });
                continue;
            }
            match trash::delete(&path) {
                Ok(()) => result.succeeded.push(path),
                Err(err) => {
                    let message = err.to_string();
                    result.failed.push(Failure {
                        path,
                        code: "TRASH_FAILED".into(),
                        message,
                    });
                }
            }
        }
        Ok(result)
    })
    .await
    .map_err(|err| AppError::new("TASK_ERROR", err.to_string()))?
}

#[tauri::command]
pub async fn delete_permanent(paths: Vec<String>) -> AppResult<OpResult> {
    if paths.iter().any(|p| crate::commands::sftp::is_sftp_path(p)) {
        let mut result = OpResult::default();
        for path in paths {
            let outcome = if crate::commands::sftp::is_sftp_path(&path) {
                crate::commands::sftp::remove_any(&path).await
            } else {
                remove_any(&PathBuf::from(&path))
            };
            match outcome {
                Ok(()) => result.succeeded.push(path),
                Err(err) => result.failed.push(Failure {
                    path,
                    code: err.code,
                    message: err.message,
                }),
            }
        }
        return Ok(result);
    }
    tauri::async_runtime::spawn_blocking(move || {
        let mut result = OpResult::default();
        for path in paths {
            let p = PathBuf::from(&path);
            match remove_any(&p) {
                Ok(()) => result.succeeded.push(path),
                Err(err) => result.failed.push(Failure {
                    path,
                    code: err.code,
                    message: err.message,
                }),
            }
        }
        Ok(result)
    })
    .await
    .map_err(|err| AppError::new("TASK_ERROR", err.to_string()))?
}

#[tauri::command]
pub async fn check_conflicts(sources: Vec<String>, dest_dir: String) -> AppResult<Vec<ConflictInfo>> {
    if crate::commands::sftp::is_sftp_path(&dest_dir) {
        return crate::commands::sftp::check_conflicts(&sources, &dest_dir).await;
    }
    let dest_dir = PathBuf::from(&dest_dir);
    let mut conflicts = Vec::new();
    for source in sources {
        let Some(name) = crate::commands::sftp::name_of(&source) else {
            continue;
        };
        let dest = dest_dir.join(&name);
        if fs::symlink_metadata(&dest).is_ok() {
            let is_dir = fs::symlink_metadata(&dest)
                .map(|m| m.is_dir())
                .unwrap_or(false);
            conflicts.push(ConflictInfo {
                name,
                dest_path: dest.to_string_lossy().into_owned(),
                is_dir,
            });
        }
    }
    Ok(conflicts)
}

struct OpCtx {
    app: AppHandle,
    op_id: String,
    kind: &'static str,
    cancel: Arc<AtomicBool>,
    current: u64,
    total: u64,
    bytes_done: u64,
    bytes_total: u64,
    last_emit: Instant,
}

impl OpCtx {
    fn check_cancel(&self) -> AppResult<()> {
        if is_cancelled(&self.cancel) {
            Err(AppError::new("CANCELLED", "cancelled"))
        } else {
            Ok(())
        }
    }

    fn emit(&mut self, current_file: &str, force: bool) {
        if !force && self.last_emit.elapsed().as_millis() < 80 {
            return;
        }
        self.last_emit = Instant::now();
        let _ = self.app.emit(
            "op-progress",
            OpProgress {
                op_id: self.op_id.clone(),
                kind: self.kind.to_string(),
                current: self.current,
                total: self.total,
                current_file: current_file.to_string(),
                bytes_done: self.bytes_done,
                bytes_total: self.bytes_total,
                done: false,
            },
        );
    }

    fn emit_done(&self, current_file: &str) {
        let _ = self.app.emit(
            "op-progress",
            OpProgress {
                op_id: self.op_id.clone(),
                kind: self.kind.to_string(),
                current: self.current,
                total: self.total,
                current_file: current_file.to_string(),
                bytes_done: self.bytes_done,
                bytes_total: self.bytes_total,
                done: true,
            },
        );
    }
}

fn calc_bytes(path: &Path, flag: &Arc<AtomicBool>) -> u64 {
    if is_cancelled(flag) {
        return 0;
    }
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    if meta.file_type().is_symlink() {
        return 0;
    }
    if meta.is_file() {
        return meta.len();
    }
    if meta.is_dir() {
        let Ok(read_dir) = fs::read_dir(path) else {
            return 0;
        };
        let mut total = 0;
        for entry in read_dir.flatten() {
            total += calc_bytes(&entry.path(), flag);
        }
        return total;
    }
    0
}

fn unique_path(dest_dir: &Path, name: &OsStr, is_dir: bool) -> PathBuf {
    let name_str = name.to_string_lossy().into_owned();
    let (stem, ext) = if !is_dir {
        let path = Path::new(&name_str);
        match path.extension().and_then(|e| e.to_str()) {
            Some(ext) => (
                path.file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| name_str.clone()),
                Some(ext.to_string()),
            ),
            None => (name_str.clone(), None),
        }
    } else {
        (name_str.clone(), None)
    };

    let mut index = 1u32;
    loop {
        let candidate_name = match &ext {
            Some(ext) => format!("{stem} ({index}).{ext}"),
            None => format!("{stem} ({index})"),
        };
        let candidate = dest_dir.join(candidate_name);
        if fs::symlink_metadata(&candidate).is_err() {
            return candidate;
        }
        index += 1;
    }
}

struct DestTarget {
    final_path: PathBuf,
    /// 目標已存在且策略為覆蓋：先寫到暫存路徑，成功後再替換，避免失敗時兩邊都沒了
    replace: bool,
}

fn resolve_dest(
    src_name: &OsStr,
    dest_dir: &Path,
    policy: &str,
    is_dir: bool,
) -> AppResult<Option<DestTarget>> {
    let dest = dest_dir.join(src_name);
    if fs::symlink_metadata(&dest).is_err() {
        return Ok(Some(DestTarget {
            final_path: dest,
            replace: false,
        }));
    }
    match policy {
        "skip" => Ok(None),
        "overwrite" => Ok(Some(DestTarget {
            final_path: dest,
            replace: true,
        })),
        _ => Ok(Some(DestTarget {
            final_path: unique_path(dest_dir, src_name, is_dir),
            replace: false,
        })),
    }
}

fn unique_temp_path(dest_dir: &Path, src_name: &OsStr) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let raw = src_name.to_string_lossy();
    let short: String = raw.chars().take(48).collect();
    let nonce = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    dest_dir.join(format!(
        ".filemgra-tmp-{}-{nanos}-{nonce}-{short}",
        std::process::id()
    ))
}

/// 清掉操作中途產生的殘缺目的檔／資料夾（不存在時忽略）
fn cleanup_partial(path: &Path) {
    if fs::symlink_metadata(path).is_ok() {
        let _ = remove_any(path);
    }
}

fn is_cross_device(err: &std::io::Error) -> bool {
    #[cfg(unix)]
    {
        // EXDEV
        err.raw_os_error() == Some(18)
    }
    #[cfg(windows)]
    {
        // ERROR_NOT_SAME_DEVICE
        err.raw_os_error() == Some(17)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = err;
        false
    }
}

/// 判斷覆蓋 `dest` 是否會波及來源本身（來源位於目標內部時，刪除目標會連來源一起刪掉）
fn overwrite_hits_source(src_canon: &Path, dest_canon: &Path) -> bool {
    src_canon != dest_canon && src_canon.starts_with(dest_canon)
}

fn copy_file_stream(ctx: &mut OpCtx, src: &Path, dst: &Path) -> AppResult<()> {
    let mut reader = File::open(src).map_err(|err| AppError::from_io(&err, Some(src)))?;
    let mut writer = File::create(dst).map_err(|err| AppError::from_io(&err, Some(dst)))?;
    let mut buf = vec![0u8; 256 * 1024];
    let display = src.to_string_lossy().into_owned();
    loop {
        ctx.check_cancel()?;
        let n = reader
            .read(&mut buf)
            .map_err(|err| AppError::from_io(&err, Some(src)))?;
        if n == 0 {
            break;
        }
        writer
            .write_all(&buf[..n])
            .map_err(|err| AppError::from_io(&err, Some(dst)))?;
        ctx.bytes_done += n as u64;
        ctx.emit(&display, false);
    }
    writer
        .flush()
        .map_err(|err| AppError::from_io(&err, Some(dst)))?;
    if let Ok(meta) = fs::metadata(src) {
        let _ = fs::set_permissions(dst, meta.permissions());
    }
    Ok(())
}

fn copy_symlink(src: &Path, dst: &Path) -> AppResult<()> {
    let target = fs::read_link(src).map_err(|err| AppError::from_io(&err, Some(src)))?;
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&target, dst).map_err(|err| AppError::from_io(&err, Some(dst)))
    }
    #[cfg(windows)]
    {
        let is_dir = fs::metadata(src).map(|m| m.is_dir()).unwrap_or(false);
        if is_dir {
            std::os::windows::fs::symlink_dir(&target, dst)
                .map_err(|err| AppError::from_io(&err, Some(dst)))
        } else {
            std::os::windows::fs::symlink_file(&target, dst)
                .map_err(|err| AppError::from_io(&err, Some(dst)))
        }
    }
}

fn copy_entry(ctx: &mut OpCtx, src: &Path, dst: &Path) -> AppResult<()> {
    ctx.check_cancel()?;
    let meta = fs::symlink_metadata(src).map_err(|err| AppError::from_io(&err, Some(src)))?;
    if meta.file_type().is_symlink() {
        return copy_symlink(src, dst);
    }
    if meta.is_dir() {
        fs::create_dir_all(dst).map_err(|err| AppError::from_io(&err, Some(dst)))?;
        let read_dir = fs::read_dir(src).map_err(|err| AppError::from_io(&err, Some(src)))?;
        for entry in read_dir.flatten() {
            ctx.check_cancel()?;
            let child_src = entry.path();
            let child_dst = dst.join(entry.file_name());
            copy_entry(ctx, &child_src, &child_dst)?;
        }
        let _ = fs::set_permissions(dst, meta.permissions());
        Ok(())
    } else {
        copy_file_stream(ctx, src, dst)
    }
}

fn move_entry(ctx: &mut OpCtx, src: &Path, dst: &Path) -> AppResult<()> {
    ctx.check_cancel()?;
    match fs::rename(src, dst) {
        Ok(()) => Ok(()),
        // 只有跨磁碟（EXDEV／ERROR_NOT_SAME_DEVICE）才退回「複製後刪除」，
        // 其他原因（如權限不足）直接回報錯誤，避免留下半套檔案
        Err(err) if is_cross_device(&err) => {
            copy_entry(ctx, src, dst)?;
            if let Err(remove_err) = remove_any(src) {
                cleanup_partial(dst);
                return Err(remove_err);
            }
            Ok(())
        }
        Err(err) => Err(AppError::from_io(&err, Some(src))),
    }
}

fn run_operation_blocking(
    app: AppHandle,
    cancels: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
    op_id: String,
    kind: &'static str,
    sources: Vec<String>,
    dest_dir: String,
    policy: String,
) -> AppResult<OpResult> {
    let cancel = Arc::new(AtomicBool::new(false));
    cancels
        .lock()
        .unwrap()
        .insert(op_id.clone(), cancel.clone());

    let dest_dir_path = PathBuf::from(&dest_dir);
    if !dest_dir_path.is_dir() {
        cancels.lock().unwrap().remove(&op_id);
        return Err(AppError::new("NOT_FOUND", "destination is not a directory")
            .with_params(serde_json::json!({ "path": dest_dir })));
    }

    let mut bytes_total = 0u64;
    for source in &sources {
        if is_cancelled(&cancel) {
            break;
        }
        bytes_total += calc_bytes(Path::new(source), &cancel);
    }

    let mut ctx = OpCtx {
        app,
        op_id: op_id.clone(),
        kind,
        cancel: cancel.clone(),
        current: 0,
        total: sources.len() as u64,
        bytes_done: 0,
        bytes_total,
        last_emit: Instant::now() - std::time::Duration::from_secs(1),
    };

    let mut result = OpResult::default();
    for source in &sources {
        if is_cancelled(&cancel) {
            result.cancelled = true;
            break;
        }
        let src = PathBuf::from(source);
        let Some(name) = src.file_name() else {
            result.failed.push(Failure {
                path: source.clone(),
                code: "INVALID_PATH".into(),
                message: "invalid source path".into(),
            });
            ctx.current += 1;
            continue;
        };
        let meta = match fs::symlink_metadata(&src) {
            Ok(m) => m,
            Err(err) => {
                result.failed.push(Failure {
                    path: source.clone(),
                    code: "NOT_FOUND".into(),
                    message: err.to_string(),
                });
                ctx.current += 1;
                continue;
            }
        };
        let is_dir = meta.is_dir() && !meta.file_type().is_symlink();
        let same_parent = src
            .parent()
            .and_then(|p| fs::canonicalize(p).ok())
            .zip(fs::canonicalize(&dest_dir_path).ok())
            .map(|(a, b)| a == b)
            .unwrap_or(false);
        if same_parent && kind == "move" {
            result.skipped.push(source.clone());
            ctx.current += 1;
            continue;
        }
        let src_canon = fs::canonicalize(&src).unwrap_or_else(|_| src.clone());
        if is_dir {
            let dest_canon =
                fs::canonicalize(&dest_dir_path).unwrap_or_else(|_| dest_dir_path.clone());
            if dest_canon.starts_with(&src_canon) {
                result.failed.push(Failure {
                    path: source.clone(),
                    code: "INVALID_INPUT".into(),
                    message: "cannot copy or move a directory into itself".into(),
                });
                ctx.current += 1;
                continue;
            }
        }
        // 在同一目錄「複製」時，即使選了覆蓋也不可刪除來源本身，改為重新命名副本
        let effective_policy = if same_parent && kind == "copy" && policy == "overwrite" {
            "rename"
        } else {
            policy.as_str()
        };
        let resolved = match resolve_dest(name, &dest_dir_path, effective_policy, is_dir) {
            Ok(resolved) => resolved,
            Err(err) => {
                result.failed.push(Failure {
                    path: source.clone(),
                    code: err.code,
                    message: err.message,
                });
                ctx.current += 1;
                continue;
            }
        };
        let Some(target) = resolved else {
            result.skipped.push(source.clone());
            ctx.current += 1;
            continue;
        };

        // 覆蓋時若目標資料夾包含來源本身，刪除目標會連來源一起刪掉，直接拒絕
        if target.replace {
            let dest_canon =
                fs::canonicalize(&target.final_path).unwrap_or_else(|_| target.final_path.clone());
            if overwrite_hits_source(&src_canon, &dest_canon) {
                result.failed.push(Failure {
                    path: source.clone(),
                    code: "INVALID_INPUT".into(),
                    message: "cannot overwrite a folder that contains the source".into(),
                });
                ctx.current += 1;
                continue;
            }
        }

        // 覆蓋情境先寫到同目錄的暫存路徑，完整成功後才替換目標
        let work_path = if target.replace {
            unique_temp_path(&dest_dir_path, name)
        } else {
            target.final_path.clone()
        };
        let op_result = if kind == "copy" {
            copy_entry(&mut ctx, &src, &work_path)
        } else {
            move_entry(&mut ctx, &src, &work_path)
        };
        match op_result {
            Ok(()) => {
                let mut keep_work = false;
                let finalize = if target.replace {
                    match remove_any(&target.final_path) {
                        Ok(()) => match fs::rename(&work_path, &target.final_path) {
                            Ok(()) => Ok(()),
                            Err(err) => {
                                // 保留暫存檔中的完整內容，避免資料遺失
                                keep_work = true;
                                Err(AppError::from_io(&err, Some(&target.final_path)))
                            }
                        },
                        Err(err) => Err(err),
                    }
                } else {
                    Ok(())
                };
                match finalize {
                    Ok(()) => {
                        result.succeeded.push(source.clone());
                        result
                            .destinations
                            .push(target.final_path.to_string_lossy().into_owned());
                    }
                    Err(err) => {
                        if !keep_work {
                            if kind == "move" {
                                // 移動在覆寫前已把來源搬到暫存路徑；替換目標失敗時必須還原來源，
                                // 絕不能刪掉 work_path（否則原始檔案會連同新舊內容一起遺失）。
                                // 若還原本身也失敗，保留暫存檔不動，至少不讓資料消失。
                                let _ = fs::rename(&work_path, &src);
                            } else {
                                cleanup_partial(&work_path);
                            }
                        }
                        result.failed.push(Failure {
                            path: source.clone(),
                            code: err.code,
                            message: err.message,
                        });
                    }
                }
            }
            Err(err) if err.code == "CANCELLED" => {
                cleanup_partial(&work_path);
                result.cancelled = true;
                break;
            }
            Err(err) => {
                cleanup_partial(&work_path);
                result.failed.push(Failure {
                    path: source.clone(),
                    code: err.code,
                    message: err.message,
                });
            }
        }
        ctx.current += 1;
        ctx.emit(source, true);
    }

    ctx.emit_done(if result.cancelled { "" } else { "done" });
    cancels.lock().unwrap().remove(&op_id);
    Ok(result)
}

async fn run_operation(
    app: AppHandle,
    cancels: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
    op_id: String,
    kind: &'static str,
    sources: Vec<String>,
    dest_dir: String,
    policy: String,
) -> AppResult<OpResult> {
    tauri::async_runtime::spawn_blocking(move || {
        run_operation_blocking(app, cancels, op_id, kind, sources, dest_dir, policy)
    })
    .await
    .map_err(|err| AppError::new("TASK_ERROR", err.to_string()))?
}

#[tauri::command]
pub async fn copy_files(
    app: AppHandle,
    state: State<'_, OpState>,
    op_id: String,
    sources: Vec<String>,
    dest_dir: String,
    policy: String,
) -> AppResult<OpResult> {
    if sources
        .iter()
        .any(|p| crate::commands::sftp::is_sftp_path(p))
        || crate::commands::sftp::is_sftp_path(&dest_dir)
    {
        return crate::commands::sftp::transfer(
            app,
            state.cancels.clone(),
            op_id,
            "copy",
            sources,
            dest_dir,
            policy,
        )
        .await;
    }
    let cancels = state.cancels.clone();
    run_operation(app, cancels, op_id, "copy", sources, dest_dir, policy).await
}

#[tauri::command]
pub async fn move_files(
    app: AppHandle,
    state: State<'_, OpState>,
    op_id: String,
    sources: Vec<String>,
    dest_dir: String,
    policy: String,
) -> AppResult<OpResult> {
    if sources
        .iter()
        .any(|p| crate::commands::sftp::is_sftp_path(p))
        || crate::commands::sftp::is_sftp_path(&dest_dir)
    {
        return crate::commands::sftp::transfer(
            app,
            state.cancels.clone(),
            op_id,
            "move",
            sources,
            dest_dir,
            policy,
        )
        .await;
    }
    let cancels = state.cancels.clone();
    run_operation(app, cancels, op_id, "move", sources, dest_dir, policy).await
}

/// 拖放／貼上的預設動作判斷（共用規則）：
/// 所有來源與目的地同一磁碟區 → `move`，否則 → `copy`。
/// SFTP 遠端路徑一律視為不同磁碟區；來源為空時回傳 `copy`（較安全）。
fn transfer_kind_for(sources: &[String], dest_dir: &str) -> &'static str {
    if sources.is_empty() || crate::commands::sftp::is_sftp_path(dest_dir) {
        return "copy";
    }
    let dest = Path::new(dest_dir);
    let all_same = sources.iter().all(|src| {
        !crate::commands::sftp::is_sftp_path(src) && same_volume(Path::new(src), dest)
    });
    if all_same { "move" } else { "copy" }
}

/// 回傳預設動作（`"move"` 或 `"copy"`），供前端拖放游標提示與放開時使用。
/// 會做 metadata 呼叫，放到背景執行緒避免網路磁碟阻塞。
#[tauri::command]
pub async fn default_transfer_kind(sources: Vec<String>, dest_dir: String) -> AppResult<String> {
    let kind = tauri::async_runtime::spawn_blocking(move || transfer_kind_for(&sources, &dest_dir))
        .await
        .map_err(|err| AppError::new("TASK_ERROR", err.to_string()))?;
    Ok(kind.to_string())
}

#[tauri::command]
pub fn cancel_operation(state: State<'_, OpState>, op_id: String) {
    if let Some(flag) = state.cancels.lock().unwrap().get(&op_id) {
        flag.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("filemgra-fs-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn unique_path_appends_counter_for_files_and_dirs() {
        let dir = tmp_dir("unique");
        fs::write(dir.join("a.txt"), b"x").unwrap();
        let next = unique_path(&dir, OsStr::new("a.txt"), false);
        assert_eq!(next.file_name().unwrap(), OsStr::new("a (1).txt"));
        fs::create_dir(dir.join("folder")).unwrap();
        let next_dir = unique_path(&dir, OsStr::new("folder"), true);
        assert_eq!(next_dir.file_name().unwrap(), OsStr::new("folder (1)"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn overwrite_hits_source_when_source_is_inside_destination() {
        let root = tmp_dir("overlap");
        let dest = root.join("foo");
        let src = dest.join("foo");
        fs::create_dir_all(&src).unwrap();
        let dest_canon = fs::canonicalize(&dest).unwrap();
        let src_canon = fs::canonicalize(&src).unwrap();
        assert!(overwrite_hits_source(&src_canon, &dest_canon));
        let other = root.join("other");
        fs::create_dir_all(&other).unwrap();
        let other_canon = fs::canonicalize(&other).unwrap();
        assert!(!overwrite_hits_source(&other_canon, &dest_canon));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn unique_temp_path_stays_in_destination_dir() {
        let dir = tmp_dir("temp");
        let temp = unique_temp_path(&dir, OsStr::new("report.pdf"));
        assert_eq!(temp.parent().unwrap(), dir.as_path());
        let name = temp.file_name().unwrap().to_string_lossy().to_string();
        assert!(name.starts_with(".filemgra-tmp-"));
        assert!(fs::symlink_metadata(&temp).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cleanup_partial_removes_created_files_and_dirs() {
        let dir = tmp_dir("cleanup");
        let file = dir.join("partial.bin");
        fs::write(&file, b"data").unwrap();
        cleanup_partial(&file);
        assert!(fs::symlink_metadata(&file).is_err());
        let folder = dir.join("partial-dir");
        fs::create_dir_all(folder.join("nested")).unwrap();
        fs::write(folder.join("nested").join("x"), b"x").unwrap();
        cleanup_partial(&folder);
        assert!(fs::symlink_metadata(&folder).is_err());
        // 不存在的路徑不應出錯
        cleanup_partial(&dir.join("missing"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn cross_device_detects_exdev_only() {
        use std::io::Error;
        assert!(is_cross_device(&Error::from_raw_os_error(18)));
        assert!(!is_cross_device(&Error::from_raw_os_error(13)));
    }
}
