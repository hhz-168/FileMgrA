use crate::error::{AppError, AppResult};
use crate::models::DirChanged;
use notify::{RecommendedWatcher, RecursiveMode, Watcher, recommended_watcher};
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, State};

struct WatchHandle {
    _watcher: RecommendedWatcher,
    stop: Arc<AtomicBool>,
}

struct WatchEntry {
    handle: WatchHandle,
    refs: usize,
}

#[derive(Default)]
pub struct WatchState {
    watchers: Mutex<HashMap<String, WatchEntry>>,
}

#[tauri::command]
pub fn watch_dir(app: AppHandle, state: State<'_, WatchState>, path: String) -> AppResult<()> {
    // 網路位置（SMB/UNC）不掛監控：網路中斷時 ReadDirectoryChangesW 可能長時間阻塞，
    // 且遠端變更通知不可靠；改由使用者重新整理或重新連線時更新。
    if crate::util::is_network_path(&path) {
        return Ok(());
    }
    let mut map = state.watchers.lock().unwrap();
    if let Some(entry) = map.get_mut(&path) {
        entry.refs += 1;
        return Ok(());
    }
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let mut watcher = recommended_watcher(move |res: Result<notify::Event, notify::Error>| {
        if res.is_ok() {
            let _ = tx.send(());
        }
    })
    .map_err(|err| AppError::new("WATCH_FAILED", err.to_string()))?;
    watcher
        .watch(Path::new(&path), RecursiveMode::NonRecursive)
        .map_err(|err| AppError::new("WATCH_FAILED", err.to_string()))?;

    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = stop.clone();
    let event_path = path.clone();
    std::thread::spawn(move || {
        while !thread_stop.load(Ordering::Relaxed) {
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(()) => {
                    // 去抖：短時間內的多個事件合併成一次刷新通知
                    std::thread::sleep(Duration::from_millis(120));
                    while rx.try_recv().is_ok() {}
                    if thread_stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let _ = app.emit(
                        "dir-changed",
                        DirChanged {
                            path: event_path.clone(),
                        },
                    );
                }
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
    });

    map.insert(
        path,
        WatchEntry {
            handle: WatchHandle {
                _watcher: watcher,
                stop,
            },
            refs: 1,
        },
    );
    Ok(())
}

#[tauri::command]
pub fn unwatch_dir(state: State<'_, WatchState>, path: String) {
    if crate::util::is_network_path(&path) {
        return;
    }
    let mut map = state.watchers.lock().unwrap();
    let should_remove = match map.get_mut(&path) {
        Some(entry) => {
            entry.refs = entry.refs.saturating_sub(1);
            entry.refs == 0
        }
        None => false,
    };
    if should_remove && let Some(entry) = map.remove(&path) {
        entry.handle.stop.store(true, Ordering::Relaxed);
    }
}
