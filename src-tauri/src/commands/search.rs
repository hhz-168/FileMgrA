use crate::error::AppResult;
use crate::models::{SearchBatch, SearchDone, SearchOptions};
use crate::util::make_entry;
use std::collections::HashMap;
use std::path::PathBuf;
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
    if name.starts_with('.') {
        return true;
    }
    #[cfg(windows)]
    {
        use walkdir::os::windows::MetadataExt;
        if let Ok(meta) = entry.metadata() {
            if meta.file_attributes() & 0x2 != 0 {
                return true;
            }
        }
    }
    false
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
    let cancel = Arc::new(AtomicBool::new(false));
    state
        .cancels
        .lock()
        .unwrap()
        .insert(search_id.clone(), cancel.clone());
    let cancels = state.cancels.clone();

    std::thread::spawn(move || {
        let max_results = if options.max_results == 0 {
            5000
        } else {
            options.max_results
        };
        let include_hidden = options.include_hidden;
        let case_sensitive = options.case_sensitive;

        let mut batch: Vec<crate::models::DirEntryInfo> = Vec::new();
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
            .filter_entry(move |entry| include_hidden || !entry_is_hidden(entry));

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
    });

    Ok(())
}

#[tauri::command]
pub fn cancel_search(state: State<'_, SearchState>, search_id: String) {
    if let Some(flag) = state.cancels.lock().unwrap().get(&search_id) {
        flag.store(true, Ordering::Relaxed);
    }
}
