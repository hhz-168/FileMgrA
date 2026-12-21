use crate::error::{AppError, AppResult};
use crate::models::{DirEntryInfo, SearchBatch, SearchDone, SearchOptions};
use crate::util::make_entry;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, State};
use walkdir::WalkDir;

#[derive(Clone, Default)]
pub struct SearchState {
    pub cancels: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
}

fn is_cancelled(flag: &Arc<AtomicBool>) -> bool {
    flag.load(Ordering::Relaxed)
}

fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star, mut mark) = (None, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn matches(query: &str, name: &str, case_sensitive: bool) -> bool {
    let (q, n) = if case_sensitive {
        (query.to_string(), name.to_string())
    } else {
        (query.to_lowercase(), name.to_lowercase())
    };
    if q.contains('*') || q.contains('?') {
        wildcard_match(&q, &n)
    } else {
        n.contains(&q)
    }
}

fn entry_is_hidden(entry: &walkdir::DirEntry) -> bool {
    let name = entry.file_name().to_string_lossy();
    name.starts_with('.')
}

#[tauri::command]
pub fn search_files(
    app: AppHandle,
    state: State<'_, SearchState>,
    search_id: String,
    root: String,
    query: String,
    options: SearchOptions,
) -> AppResult<()> {
    if crate::commands::sftp::is_sftp_path(&root) {
        return Err(AppError::new(
            "NOT_SUPPORTED",
            "SFTP 遠端位置不支援搜尋，請切換到本機目錄",
        ));
    }
    if is_computer_path(&root) && !cfg!(target_os = "windows") {
        return Err(AppError::new("NOT_SUPPORTED", "此位置不支援搜尋"));
    }
    let cancel = Arc::new(AtomicBool::new(false));
    state
        .cancels
        .lock()
        .unwrap()
        .insert(search_id.clone(), cancel.clone());
    let cancels = state.cancels.clone();

    std::thread::spawn(move || {
        let outcome = if query.trim().is_empty() {
            Outcome::default()
        } else if is_computer_path(&root) {
            search_all_drives(&app, &cancel, &search_id, &query, &options)
        } else {
            search_root(
                &app,
                &cancel,
                &search_id,
                &root,
                &query,
                &options,
                max_results(&options),
            )
        };
        let _ = app.emit(
            "search-done",
            SearchDone {
                search_id: search_id.clone(),
                total: outcome.total,
                cancelled: outcome.cancelled,
                error: outcome.error,
            },
        );
        cancels.lock().unwrap().remove(&search_id);
    });

    Ok(())
}

/// 前端「電腦」虛擬檢視的路徑；在此搜尋代表搜尋所有本機磁碟
const COMPUTER_PATH: &str = "computer://";

fn is_computer_path(root: &str) -> bool {
    root.trim().eq_ignore_ascii_case(COMPUTER_PATH)
}

fn max_results(options: &SearchOptions) -> usize {
    if options.max_results == 0 {
        5000
    } else {
        options.max_results
    }
}

#[derive(Default)]
struct Outcome {
    /// 回報給前端的總筆數（索引搜尋可能大於實際傳回的筆數）
    total: usize,
    /// 實際送出的筆數，用來控制多磁碟搜尋的總上限
    emitted: usize,
    cancelled: bool,
    error: Option<String>,
}

/// 單一根目錄搜尋：Windows 上已索引的 NTFS 磁碟區走常駐搜尋服務
/// （首次搜尋會觸發 UAC 啟動；之後直接重用），否則退回傳統目錄掃描。
fn search_root(
    app: &AppHandle,
    cancel: &Arc<AtomicBool>,
    search_id: &str,
    root: &str,
    query: &str,
    options: &SearchOptions,
    limit: usize,
) -> Outcome {
    #[cfg(target_os = "windows")]
    {
        if let Some(drive) = windows_ntfs_drive(root) {
            return match locate_daemon_exe() {
                Some(exe) => native_search(
                    app, cancel, search_id, root, query, options, drive, &exe, limit,
                ),
                None => Outcome {
                    error: Some(
                        "找不到搜尋服務程式 filemgr-searchd.exe（請設定環境變數 FILEMGR_SEARCHD_EXE，或將其放在 FileMgrA 執行檔旁）"
                            .to_string(),
                    ),
                    ..Outcome::default()
                },
            };
        }
    }
    walkdir_search(app, cancel, search_id, root, query, options, limit)
}

/// 依序搜尋所有本機磁碟（固定與可移除磁碟，略過網路磁碟與光碟機），合併結果
fn search_all_drives(
    app: &AppHandle,
    cancel: &Arc<AtomicBool>,
    search_id: &str,
    query: &str,
    options: &SearchOptions,
) -> Outcome {
    let limit = max_results(options);
    let mut out = Outcome::default();
    for root in local_drive_roots() {
        if is_cancelled(cancel) {
            out.cancelled = true;
            break;
        }
        let remaining = limit.saturating_sub(out.emitted);
        if remaining == 0 {
            break;
        }
        let result = search_root(app, cancel, search_id, &root, query, options, remaining);
        out.total += result.total;
        out.emitted += result.emitted;
        if out.error.is_none() {
            out.error = result.error.map(|err| format!("{root}：{err}"));
        }
        if result.cancelled {
            out.cancelled = true;
            break;
        }
    }
    out
}

#[cfg(target_os = "windows")]
fn local_drive_roots() -> Vec<String> {
    use windows::Win32::Storage::FileSystem::GetDriveTypeW;
    use windows::core::PCWSTR;

    const DRIVE_REMOVABLE: u32 = 2;
    const DRIVE_FIXED: u32 = 3;

    (b'A'..=b'Z')
        .filter_map(|letter| {
            let root = format!("{}:\\", letter as char);
            let wide: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();
            let kind = unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) };
            if kind != DRIVE_FIXED && kind != DRIVE_REMOVABLE {
                return None;
            }
            // 讀卡機等沒有插入媒體的可移除磁碟會不存在，略過
            Path::new(&root).exists().then_some(root)
        })
        .collect()
}

#[cfg(not(target_os = "windows"))]
fn local_drive_roots() -> Vec<String> {
    Vec::new()
}

fn walkdir_search(
    app: &AppHandle,
    cancel: &Arc<AtomicBool>,
    search_id: &str,
    root: &str,
    query: &str,
    options: &SearchOptions,
    limit: usize,
) -> Outcome {
    let include_hidden = options.include_hidden;
    let case_sensitive = options.case_sensitive;

    let mut batch: Vec<DirEntryInfo> = Vec::new();
    let mut out = Outcome::default();

    let walker = WalkDir::new(PathBuf::from(root))
        .follow_links(false)
        .into_iter()
        .filter_entry(move |entry| {
            // 根目錄本身一律放行；否則在隱藏資料夾（如 ~/.config）內搜尋會得到 0 筆
            entry.depth() == 0 || include_hidden || !entry_is_hidden(entry)
        });

    for entry in walker {
        if is_cancelled(cancel) {
            out.cancelled = true;
            break;
        }
        let entry = match entry {
            Ok(entry) => entry,
            Err(err) => {
                // 單一項目權限／讀取錯誤略過，繼續搜尋
                if err.depth() == 0 {
                    out.error = Some(err.to_string());
                    break;
                }
                continue;
            }
        };
        if entry.depth() == 0 {
            continue;
        }
        let name = entry.file_name().to_string_lossy();
        if !matches(query, &name, case_sensitive) {
            continue;
        }
        let Some(info) = make_entry(entry.path()) else {
            continue;
        };
        if !include_hidden && info.is_hidden {
            continue;
        }
        batch.push(info);
        out.total += 1;
        out.emitted += 1;
        if batch.len() >= 50 {
            let _ = app.emit(
                "search-batch",
                SearchBatch {
                    search_id: search_id.to_string(),
                    entries: std::mem::take(&mut batch),
                },
            );
        }
        if out.emitted >= limit {
            break;
        }
    }

    if !batch.is_empty() {
        let _ = app.emit(
            "search-batch",
            SearchBatch {
                search_id: search_id.to_string(),
                entries: batch,
            },
        );
    }
    out
}

/// 若 `root` 位於本機 NTFS 固定/可移除磁碟區，回傳其磁碟機代號。
#[cfg(target_os = "windows")]
fn windows_ntfs_drive(root: &str) -> Option<char> {
    let mut chars = root.chars();
    let drive = chars.next()?;
    if !drive.is_ascii_alphabetic() || chars.next()? != ':' {
        return None;
    }
    let drive = drive.to_ascii_uppercase();
    if filemgr_searchd::win::ntfs_volumes().contains(&drive) {
        Some(drive)
    } else {
        None
    }
}

/// 找 `filemgr-searchd.exe`：環境變數 → 同目錄 → 開發模式專案內的 release/debug 建置。
#[cfg(target_os = "windows")]
fn locate_daemon_exe() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("FILEMGR_SEARCHD_EXE") {
        let path = PathBuf::from(p);
        if path.is_file() {
            return Some(path);
        }
    }
    let current = std::env::current_exe().ok()?;
    let dir = current.parent()?;
    let sibling = dir.join("filemgr-searchd.exe");
    if sibling.is_file() {
        return Some(sibling);
    }
    let mut cursor: Option<&Path> = Some(dir);
    for _ in 0..4 {
        cursor = cursor.and_then(|d| d.parent());
        let Some(ancestor) = cursor else {
            break;
        };
        for profile in ["release", "debug"] {
            let candidate = ancestor
                .join("searchd")
                .join("target")
                .join(profile)
                .join("filemgr-searchd.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn hit_to_entry(hit: &filemgr_searchd::protocol::SearchHit) -> DirEntryInfo {
    let path = Path::new(&hit.path);
    if let Some(mut info) = make_entry(path) {
        info.is_dir = hit.is_dir;
        return info;
    }
    let extension = if hit.is_dir {
        None
    } else {
        Path::new(&hit.name)
            .extension()
            .map(|ext| ext.to_string_lossy().to_lowercase())
    };
    DirEntryInfo {
        name: hit.name.clone(),
        path: hit.path.clone(),
        is_dir: hit.is_dir,
        is_symlink: false,
        is_hidden: hit.attributes & 0x2 != 0,
        size: 0,
        modified: None,
        extension,
    }
}

#[cfg(target_os = "windows")]
#[allow(clippy::too_many_arguments)]
fn native_search(
    app: &AppHandle,
    cancel: &Arc<AtomicBool>,
    search_id: &str,
    root: &str,
    query: &str,
    options: &SearchOptions,
    drive: char,
    exe: &Path,
    limit: usize,
) -> Outcome {
    use filemgr_searchd::client;
    use filemgr_searchd::protocol::{DEFAULT_PIPE_NAME, Kind, MatchMode, Request, SearchQuery};
    use std::time::Duration;

    let fail = |message: String| Outcome {
        error: Some(message),
        ..Outcome::default()
    };

    // 首次搜尋：服務未執行時以 UAC 提權啟動；已執行則直接重用。
    if let Err(err) = client::ensure_daemon(exe, DEFAULT_PIPE_NAME, Duration::from_secs(180)) {
        return fail(err);
    }
    if is_cancelled(cancel) {
        return Outcome {
            cancelled: true,
            ..Outcome::default()
        };
    }

    let request = Request::Search(SearchQuery {
        query: query.to_string(),
        mode: MatchMode::Name,
        case_sensitive: options.case_sensitive,
        path: Some(root.to_string()),
        drive: Some(drive.to_string()),
        kind: Kind::Any,
        include_hidden: options.include_hidden,
        max_results: limit,
    });

    let response = match client::send_request(DEFAULT_PIPE_NAME, &request) {
        Ok(response) => response,
        Err(err) => return fail(err),
    };
    if !response.ok {
        return fail(response.error.unwrap_or_else(|| "搜尋失敗".into()));
    }
    let Some(result) = response.search else {
        return fail("搜尋服務未回傳結果".into());
    };

    let root_lower = root.trim_end_matches('\\').to_lowercase();
    let mut total = result.total;
    let mut entries: Vec<DirEntryInfo> = Vec::with_capacity(result.returned);
    for hit in &result.results {
        if hit.path.to_lowercase() == root_lower {
            // 舊版掃描不包含搜尋根目錄本身
            total = total.saturating_sub(1);
            continue;
        }
        entries.push(hit_to_entry(hit));
    }

    let mut batch: Vec<DirEntryInfo> = Vec::new();
    let mut cancelled = false;
    let mut emitted = 0usize;
    for entry in entries {
        if is_cancelled(cancel) {
            cancelled = true;
            break;
        }
        batch.push(entry);
        emitted += 1;
        if batch.len() >= 200 {
            let _ = app.emit(
                "search-batch",
                SearchBatch {
                    search_id: search_id.to_string(),
                    entries: std::mem::take(&mut batch),
                },
            );
        }
    }
    if !batch.is_empty() {
        let _ = app.emit(
            "search-batch",
            SearchBatch {
                search_id: search_id.to_string(),
                entries: batch,
            },
        );
    }
    Outcome {
        total,
        emitted,
        cancelled,
        error: None,
    }
}

#[tauri::command]
pub fn cancel_search(state: State<'_, SearchState>, search_id: String) {
    if let Some(flag) = state.cancels.lock().unwrap().get(&search_id) {
        flag.store(true, Ordering::Relaxed);
    }
}
