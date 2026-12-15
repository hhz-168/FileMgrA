use crate::error::{AppError, AppResult};
use crate::models::{ConflictInfo, DirEntryInfo, DirListing, Failure, ListFields, OpProgress, OpResult};
use crate::util::{EntryFields, make_entry_with, validate_name};
use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::{self, File};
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

#[tauri::command(async)]
pub fn list_dir(path: String, fields: Option<ListFields>) -> AppResult<DirListing> {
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

    let mut entries: Vec<DirEntryInfo> = Vec::new();
    let mut truncated = false;
    for entry in read_dir.flatten() {
        if entries.len() >= MAX_ENTRIES {
            truncated = true;
            break;
        }
        let file_type = entry.file_type().ok();
        if let Some(info) = make_entry_with(&entry.path(), file_type, entry_fields) {
            entries.push(info);
        }
    }

    entries.sort_by_cached_key(|entry| (!entry.is_dir, entry.name.to_lowercase()));

    Ok(DirListing {
        parent: dir.parent().map(|p| p.to_string_lossy().into_owned()),
        path: dir.to_string_lossy().into_owned(),
        entries,
        truncated,
    })
}

#[tauri::command]
pub async fn mkdir(parent: String, name: String) -> AppResult<String> {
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

#[tauri::command]
pub async fn rename(path: String, new_name: String) -> AppResult<String> {
    tauri::async_runtime::spawn_blocking(move || {
        validate_name(&new_name)?;
        let src = PathBuf::from(&path);
        let meta = fs::symlink_metadata(&src).map_err(|err| AppError::from_io(&err, Some(&src)))?;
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
        let _ = meta;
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

#[tauri::command]
pub async fn delete_to_trash(paths: Vec<String>) -> AppResult<OpResult> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut result = OpResult::default();
        for path in paths {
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

#[tauri::command(async)]
pub fn check_conflicts(sources: Vec<String>, dest_dir: String) -> AppResult<Vec<ConflictInfo>> {
    let dest_dir = PathBuf::from(&dest_dir);
    let mut conflicts = Vec::new();
    for source in sources {
        let src = PathBuf::from(&source);
        let Some(name) = src.file_name() else { continue };
        let dest = dest_dir.join(name);
        if fs::symlink_metadata(&dest).is_ok() {
            let is_dir = fs::symlink_metadata(&dest)
                .map(|m| m.is_dir())
                .unwrap_or(false);
            conflicts.push(ConflictInfo {
                name: name.to_string_lossy().into_owned(),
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

fn resolve_dest(
    src_name: &OsStr,
    dest_dir: &Path,
    policy: &str,
    is_dir: bool,
) -> AppResult<Option<PathBuf>> {
    let dest = dest_dir.join(src_name);
    if fs::symlink_metadata(&dest).is_err() {
        return Ok(Some(dest));
    }
    match policy {
        "skip" => Ok(None),
        "overwrite" => {
            remove_any(&dest)?;
            Ok(Some(dest))
        }
        _ => Ok(Some(unique_path(dest_dir, src_name, is_dir))),
    }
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
    writer.flush().map_err(|err| AppError::from_io(&err, Some(dst)))?;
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
        Err(_) => {
            // 跨磁碟或無法 rename：改為複製後刪除
            copy_entry(ctx, src, dst)?;
            remove_any(src)
        }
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
    cancels.lock().unwrap().insert(op_id.clone(), cancel.clone());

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
        if is_dir {
            let src_canon = fs::canonicalize(&src).unwrap_or_else(|_| src.clone());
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
        let Some(dst) = resolved else {
            result.skipped.push(source.clone());
            ctx.current += 1;
            continue;
        };

        let op_result = if kind == "copy" {
            copy_entry(&mut ctx, &src, &dst)
        } else {
            move_entry(&mut ctx, &src, &dst)
        };
        match op_result {
            Ok(()) => {
                result.succeeded.push(source.clone());
                result.destinations.push(dst.to_string_lossy().into_owned());
            }
            Err(err) if err.code == "CANCELLED" => {
                result.cancelled = true;
                break;
            }
            Err(err) => {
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
    let cancels = state.cancels.clone();
    run_operation(app, cancels, op_id, "move", sources, dest_dir, policy).await
}

#[tauri::command]
pub fn cancel_operation(state: State<'_, OpState>, op_id: String) {
    if let Some(flag) = state.cancels.lock().unwrap().get(&op_id) {
        flag.store(true, Ordering::Relaxed);
    }
}
