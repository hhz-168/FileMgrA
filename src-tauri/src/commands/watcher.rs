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

#[derive(Default)]
pub struct WatchState {
    watchers: Mutex<HashMap<String, WatchHandle>>,
}

#[tauri::command]
pub fn watch_dir(app: AppHandle, state: State<'_, WatchState>, path: String) -> AppResult<()> {
    let mut map = state.watchers.lock().unwrap();
    if map.contains_key(&path) {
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
        WatchHandle {
            _watcher: watcher,
            stop,
        },
    );
    Ok(())
}

#[tauri::command]
pub fn unwatch_dir(state: State<'_, WatchState>, path: String) {
    if let Some(handle) = state.watchers.lock().unwrap().remove(&path) {
        handle.stop.store(true, Ordering::Relaxed);
    }
}
