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
    let cancel = Arc::new(AtomicBool::new(false));
    state
        .cancels
        .lock()
        .unwrap()
        .insert(search_id.clone(), cancel.clone());
    let cancels = state.cancels.clone();

    // Windows：若搜尋根目錄位於已索引的 NTFS 磁碟區，走常駐搜尋服務
    // （首次搜尋會觸發 UAC 啟動；之後直接重用），否則退回傳統目錄掃描。
    #[cfg(target_os = "windows")]
    {
        if let Some(drive) = windows_ntfs_drive(&root) {
            match locate_daemon_exe() {
                Some(exe) => {
                    let app_handle = app.clone();
                    std::thread::spawn(move || {
                        native_search(
                            app_handle,
                            cancel,
                            cancels,
                            search_id,
                            root,
                            query,
                            options,
                            drive,
                            exe,
                        );
                    });
                    return Ok(());
                }
                None => {
                    let _ = app.emit(
                        "search-done",
                        SearchDone {
                            search_id: search_id.clone(),
                            total: 0,
                            cancelled: false,
                            error: Some(
                                "找不到搜尋服務程式 filemgr-searchd.exe（請設定環境變數 FILEMGR_SEARCHD_EXE，或將其放在 FileMgrA 執行檔旁）"
                                    .to_string(),
                            ),
                        },
                    );
                    cancels.lock().unwrap().remove(&search_id);
                    return Ok(());
                }
            }
        }
    }

    std::thread::spawn(move || {
        legacy_walkdir_search(app, cancel, cancels, search_id, root, query, options);
    });

    Ok(())
}

fn legacy_walkdir_search(
    app: AppHandle,
    cancel: Arc<AtomicBool>,
    cancels: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
    search_id: String,
    root: String,
    query: String,
    options: SearchOptions,
) {
    let max_results = if options.max_results == 0 {
        5000
    } else {
        options.max_results
    };
    let include_hidden = options.include_hidden;
    let case_sensitive = options.case_sensitive;

    let mut batch: Vec<DirEntryInfo> = Vec::new();
    let mut total = 0usize;
    let mut cancelled = false;
    let mut error: Option<String> = None;

    if query.trim().is_empty() {
        let _ = app.emit(
            "search-done",
            SearchDone {
                search_id: search_id.clone(),
                total: 0,
                cancelled: false,
                error: None,
            },
        );
        cancels.lock().unwrap().remove(&search_id);
        return;
    }

    let walker = WalkDir::new(PathBuf::from(&root))
        .follow_links(false)
        .into_iter()
        .filter_entry(move |entry| {
            // 根目錄本身一律放行；否則在隱藏資料夾（如 ~/.config）內搜尋會得到 0 筆
            entry.depth() == 0 || include_hidden || !entry_is_hidden(entry)
        });

    for entry in walker {
        if is_cancelled(&cancel) {
            cancelled = true;
            break;
        }
        let entry = match entry {
            Ok(entry) => entry,
            Err(err) => {
                // 單一項目權限／讀取錯誤略過，繼續搜尋
                if err.depth() == 0 {
                    error = Some(err.to_string());
                    break;
                }
                continue;
            }
        };
        if entry.depth() == 0 {
            continue;
        }
        let name = entry.file_name().to_string_lossy();
        if !matches(&query, &name, case_sensitive) {
            continue;
        }
        let Some(info) = make_entry(entry.path()) else {
            continue;
        };
        if !include_hidden && info.is_hidden {
            continue;
        }
        batch.push(info);
        total += 1;
        if batch.len() >= 50 {
            let _ = app.emit(
                "search-batch",
                SearchBatch {
                    search_id: search_id.clone(),
                    entries: std::mem::take(&mut batch),
                },
            );
        }
        if total >= max_results {
            break;
        }
    }

    if !batch.is_empty() {
        let _ = app.emit(
            "search-batch",
            SearchBatch {
                search_id: search_id.clone(),
                entries: batch,
            },
        );
    }
    let _ = app.emit(
        "search-done",
        SearchDone {
            search_id: search_id.clone(),
            total,
            cancelled,
            error,
        },
    );
    cancels.lock().unwrap().remove(&search_id);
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
    app: AppHandle,
    cancel: Arc<AtomicBool>,
    cancels: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
    search_id: String,
    root: String,
    query: String,
    options: SearchOptions,
    drive: char,
    exe: PathBuf,
) {
    use filemgr_searchd::client;
    use filemgr_searchd::protocol::{DEFAULT_PIPE_NAME, Kind, MatchMode, Request, SearchQuery};
    use std::time::Duration;

    let max_results = if options.max_results == 0 {
        5000
    } else {
        options.max_results
    };

    let finish_error = |message: String| {
        let _ = app.emit(
            "search-done",
            SearchDone {
                search_id: search_id.clone(),
                total: 0,
                cancelled: false,
                error: Some(message),
            },
        );
        cancels.lock().unwrap().remove(&search_id);
    };

    if query.trim().is_empty() {
        let _ = app.emit(
            "search-done",
            SearchDone {
                search_id: search_id.clone(),
                total: 0,
                cancelled: false,
                error: None,
            },
        );
        cancels.lock().unwrap().remove(&search_id);
        return;
    }

    // 首次搜尋：服務未執行時以 UAC 提權啟動；已執行則直接重用。
    if let Err(err) = client::ensure_daemon(&exe, DEFAULT_PIPE_NAME, Duration::from_secs(180)) {
        finish_error(err);
        return;
    }
    if is_cancelled(&cancel) {
        let _ = app.emit(
            "search-done",
            SearchDone {
                search_id: search_id.clone(),
                total: 0,
                cancelled: true,
                error: None,
            },
        );
        cancels.lock().unwrap().remove(&search_id);
        return;
    }

    let request = Request::Search(SearchQuery {
        query,
        mode: MatchMode::Name,
        case_sensitive: options.case_sensitive,
        path: Some(root.clone()),
        drive: Some(drive.to_string()),
        kind: Kind::Any,
        include_hidden: options.include_hidden,
        max_results,
    });

    let response = match client::send_request(DEFAULT_PIPE_NAME, &request) {
        Ok(response) => response,
        Err(err) => {
            finish_error(err);
            return;
        }
    };
    if !response.ok {
        finish_error(response.error.unwrap_or_else(|| "搜尋失敗".into()));
        return;
    }
    let Some(result) = response.search else {
        finish_error("搜尋服務未回傳結果".into());
        return;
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
    for entry in entries {
        if is_cancelled(&cancel) {
            cancelled = true;
            break;
        }
        batch.push(entry);
        if batch.len() >= 200 {
            let _ = app.emit(
                "search-batch",
                SearchBatch {
                    search_id: search_id.clone(),
                    entries: std::mem::take(&mut batch),
                },
            );
        }
    }
    if !batch.is_empty() {
        let _ = app.emit(
            "search-batch",
            SearchBatch {
                search_id: search_id.clone(),
                entries: batch,
            },
        );
    }
    let _ = app.emit(
        "search-done",
        SearchDone {
            search_id: search_id.clone(),
            total,
            cancelled,
            error: None,
        },
    );
    cancels.lock().unwrap().remove(&search_id);
}

#[tauri::command]
pub fn cancel_search(state: State<'_, SearchState>, search_id: String) {
    if let Some(flag) = state.cancels.lock().unwrap().get(&search_id) {
        flag.store(true, Ordering::Relaxed);
    }
}
