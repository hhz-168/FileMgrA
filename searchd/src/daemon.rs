//! Named-pipe daemon: owns the index, keeps it in sync with the NTFS USN
//! Journal and answers JSON-line requests.

#![cfg(windows)]

use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::os::windows::io::FromRawHandle;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::{
    CloseHandle, HANDLE, INVALID_HANDLE_VALUE, WIN32_ERROR,
};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAGS_AND_ATTRIBUTES, PIPE_ACCESS_DUPLEX,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, PIPE_REJECT_REMOTE_CLIENTS, PIPE_UNLIMITED_INSTANCES,
};
use windows::core::PCWSTR;

use crate::client;
use crate::index::{SearchAccumulator, VolumeIndex};
use crate::protocol::{
    PongInfo, PROTOCOL_VERSION, Request, Response, SearchQuery, StatusInfo, VolumeStatus,
};
use crate::usn::{VolumeHandle, is_journal_reset};
use crate::win;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const ERROR_PIPE_CONNECTED: u32 = 535;
const USN_POLL_INTERVAL: Duration = Duration::from_millis(750);
const RETRY_BACKOFF: Duration = Duration::from_secs(2);
const SEARCH_READY_TIMEOUT: Duration = Duration::from_secs(120);

/// Append a line to `%TEMP%\filemgr-searchd.log`. The daemon is a GUI-subsystem
/// binary with no console, so this is the only diagnostic trail.
pub fn log(message: &str) {
    static LOG_LOCK: Mutex<()> = Mutex::new(());
    let _guard = LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = std::env::temp_dir().join("filemgr-searchd.log");
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "[{secs}] {message}");
    }
}

struct DaemonState {
    volumes: Vec<Arc<RwLock<VolumeIndex>>>,
    total_volumes: usize,
    done_count: AtomicUsize,
    wait_mutex: Mutex<()>,
    wait_cv: Condvar,
    stop: AtomicBool,
    started: Instant,
}

impl DaemonState {
    fn new() -> Self {
        let drives = win::ntfs_volumes();
        log(&format!(
            "starting daemon version={VERSION} elevated={} pid={} volumes={:?}",
            win::is_elevated(),
            std::process::id(),
            drives
        ));
        let volumes: Vec<Arc<RwLock<VolumeIndex>>> = drives
            .into_iter()
            .map(|d| Arc::new(RwLock::new(VolumeIndex::new(d))))
            .collect();
        let total_volumes = volumes.len();
        Self {
            volumes,
            total_volumes,
            done_count: AtomicUsize::new(0),
            wait_mutex: Mutex::new(()),
            wait_cv: Condvar::new(),
            stop: AtomicBool::new(false),
            started: Instant::now(),
        }
    }

    fn mark_initial_done(&self) {
        let _guard = self.wait_mutex.lock().unwrap_or_else(|e| e.into_inner());
        self.done_count.fetch_add(1, Ordering::SeqCst);
        self.wait_cv.notify_all();
    }

    fn all_initial_done(&self) -> bool {
        self.done_count.load(Ordering::SeqCst) >= self.total_volumes
    }

    fn wait_ready(&self, timeout: Duration) -> bool {
        if self.all_initial_done() {
            return true;
        }
        let deadline = Instant::now() + timeout;
        let mut guard = self.wait_mutex.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if self.all_initial_done() {
                return true;
            }
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let (next, _) = self
                .wait_cv
                .wait_timeout(guard, deadline - now)
                .unwrap_or_else(|e| e.into_inner());
            guard = next;
        }
    }

    fn status(&self) -> StatusInfo {
        let volumes: Vec<VolumeStatus> = self
            .volumes
            .iter()
            .map(|vol| {
                let g = vol.read().unwrap_or_else(|e| e.into_inner());
                VolumeStatus {
                    drive: g.drive.to_string(),
                    root: format!("{}:\\", g.drive),
                    ready: g.initial_done,
                    entries: g.entry_count().saturating_sub(1),
                    indexing: !g.initial_done,
                    error: g.error.clone(),
                    journal_id: g.journal_id,
                    last_usn: g.next_usn,
                }
            })
            .collect();
        let ready = volumes.iter().all(|v| v.ready);
        StatusInfo {
            version: VERSION.to_string(),
            pid: std::process::id(),
            ready,
            uptime_secs: self.started.elapsed().as_secs(),
            volumes,
        }
    }
}

fn create_pipe(pipe_name: &str, first_instance: bool) -> Result<HANDLE, WIN32_ERROR> {
    let sddl = win::pipe_sddl();
    let sd = match win::SecurityDescriptor::from_sddl(&sddl) {
        Ok(sd) => sd,
        Err(err) => {
            log(&err);
            return Err(WIN32_ERROR(5));
        }
    };
    let sa = sd.attributes();
    let wide = win::to_wide(pipe_name);
    let mut open_mode = PIPE_ACCESS_DUPLEX;
    if first_instance {
        open_mode = FILE_FLAGS_AND_ATTRIBUTES(open_mode.0 | FILE_FLAG_FIRST_PIPE_INSTANCE.0);
    }
    // Byte stream, blocking mode, reject remote clients.
    let pipe_mode = PIPE_REJECT_REMOTE_CLIENTS;
    let handle = unsafe {
        CreateNamedPipeW(
            PCWSTR(wide.as_ptr()),
            open_mode,
            pipe_mode,
            PIPE_UNLIMITED_INSTANCES,
            64 * 1024,
            64 * 1024,
            0,
            Some(&sa),
        )
    };
    if handle.0 == INVALID_HANDLE_VALUE.0 || handle.0.is_null() {
        Err(win::last_error())
    } else {
        Ok(handle)
    }
}

pub fn run_daemon(pipe_name: &str) -> Result<(), String> {
    // FILE_FLAG_FIRST_PIPE_INSTANCE makes this creation fail when another
    // daemon already owns the pipe name, giving us single-instance semantics
    // without a separate mutex.
    let first_handle = match create_pipe(pipe_name, true) {
        Ok(h) => h,
        Err(code) => {
            if client::ping_with_connect_timeout(pipe_name, Duration::from_millis(300)).is_ok() {
                log("another daemon instance is already serving; exiting");
                return Ok(());
            }
            let msg = format!("建立具名管道失敗（錯誤碼 {}）", code.0);
            log(&msg);
            return Err(msg);
        }
    };

    let state = Arc::new(DaemonState::new());
    for vol in &state.volumes {
        let drive = vol.read().unwrap_or_else(|e| e.into_inner()).drive;
        let vol = vol.clone();
        let st = state.clone();
        std::thread::Builder::new()
            .name(format!("vol-{drive}"))
            .spawn(move || volume_worker(drive, vol, st))
            .map_err(|e| format!("無法啟動索引執行緒: {e}"))?;
    }

    let mut pending = first_handle;
    loop {
        let handle = pending;
        match unsafe { ConnectNamedPipe(handle, None) } {
            Ok(()) => {}
            Err(e) => {
                let code = win::err_code(&e);
                if code != ERROR_PIPE_CONNECTED {
                    let _ = unsafe { CloseHandle(handle) };
                    if state.stop.load(Ordering::SeqCst) {
                        break;
                    }
                    log(&format!("ConnectNamedPipe 失敗（錯誤碼 {code}）"));
                    sleep_interruptible(&state, Duration::from_millis(200));
                    if state.stop.load(Ordering::SeqCst) {
                        break;
                    }
                    pending = match create_pipe(pipe_name, false) {
                        Ok(h) => h,
                        Err(c) => return Err(format!("重建具名管道失敗（錯誤碼 {}）", c.0)),
                    };
                    continue;
                }
            }
        }

        let st = state.clone();
        // HANDLE wraps a raw pointer and is not Send; pass its bits across.
        let raw_handle = handle.0 as usize;
        let _ = std::thread::Builder::new()
            .name("pipe-conn".into())
            .spawn(move || handle_connection(HANDLE(raw_handle as *mut std::ffi::c_void), st));

        if state.stop.load(Ordering::SeqCst) {
            break;
        }
        pending = match create_pipe(pipe_name, false) {
            Ok(h) => h,
            Err(c) => return Err(format!("建立具名管道實例失敗（錯誤碼 {}）", c.0)),
        };
    }
    log("daemon accept loop ended");
    Ok(())
}

fn handle_connection(handle: HANDLE, state: Arc<DaemonState>) {
    let file = unsafe { File::from_raw_handle(handle.0) };
    let Ok(read_file) = file.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(read_file);
    let mut writer = file;
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<Request>(trimmed) {
            Ok(request) => process_request(request, &state),
            Err(err) => Response::error(format!("無效的請求 JSON: {err}")),
        };
        let mut payload = serde_json::to_string(&response)
            .unwrap_or_else(|_| r#"{"ok":false,"error":"序列化回應失敗"}"#.to_string());
        payload.push('\n');
        if writer.write_all(payload.as_bytes()).is_err() {
            break;
        }
        let _ = writer.flush();
        if state.stop.load(Ordering::SeqCst) {
            break;
        }
    }
}

fn process_request(request: Request, state: &Arc<DaemonState>) -> Response {
    match request {
        Request::Ping => Response::with_pong(PongInfo {
            version: VERSION.to_string(),
            protocol: PROTOCOL_VERSION,
            pid: std::process::id(),
            ready: state.all_initial_done(),
        }),
        Request::Status => Response::with_status(state.status()),
        Request::Search(query) => {
            if !state.wait_ready(SEARCH_READY_TIMEOUT) {
                return Response::error("索引仍在建立中（逾時），請稍後再試");
            }
            search_query(state, &query)
        }
        Request::Shutdown => {
            state.stop.store(true, Ordering::SeqCst);
            // Wake the thread blocked in ConnectNamedPipe so it can observe
            // the stop flag and exit.
            let pipe_name = crate::protocol::DEFAULT_PIPE_NAME.to_string();
            std::thread::spawn(move || {
                let _ = client::send_request(&pipe_name, &Request::Ping);
            });
            Response::ok()
        }
    }
}

fn search_query(state: &DaemonState, query: &SearchQuery) -> Response {
    let mut acc = match SearchAccumulator::new(query) {
        Ok(acc) => acc,
        Err(err) => return Response::error(err),
    };
    for vol in &state.volumes {
        let guard = vol.read().unwrap_or_else(|e| e.into_inner());
        acc.scan(&guard);
    }
    Response::with_search(acc.finish())
}

fn sleep_interruptible(state: &DaemonState, duration: Duration) {
    let deadline = Instant::now() + duration;
    while !state.stop.load(Ordering::SeqCst) {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        std::thread::sleep((deadline - now).min(Duration::from_millis(100)));
    }
}

fn volume_worker(drive: char, vol: Arc<RwLock<VolumeIndex>>, state: Arc<DaemonState>) {
    let mut marked_done = false;
    loop {
        if state.stop.load(Ordering::SeqCst) {
            break;
        }
        match sync_volume(drive, &vol, &state, &mut marked_done) {
            Ok(()) => {
                // Returned because we are stopping or the journal was recreated
                // and needs a fresh full scan. If the initial scan never
                // published, make sure searches are not blocked forever.
                if !marked_done {
                    let mut g = vol.write().unwrap_or_else(|e| e.into_inner());
                    g.initial_done = true;
                    drop(g);
                    state.mark_initial_done();
                    marked_done = true;
                }
                if state.stop.load(Ordering::SeqCst) {
                    break;
                }
                log(&format!("volume {drive}: USN journal reset, rebuilding index"));
                continue;
            }
            Err(err) => {
                log(&format!("volume {drive}: {err}"));
                {
                    let mut g = vol.write().unwrap_or_else(|e| e.into_inner());
                    g.error = Some(err);
                    if !marked_done {
                        g.initial_done = true;
                        drop(g);
                        state.mark_initial_done();
                        marked_done = true;
                    }
                }
                sleep_interruptible(&state, RETRY_BACKOFF);
            }
        }
    }
}

fn sync_volume(
    drive: char,
    vol: &Arc<RwLock<VolumeIndex>>,
    state: &Arc<DaemonState>,
    marked_done: &mut bool,
) -> Result<(), String> {
    let handle = VolumeHandle::open(drive).map_err(|code| {
        format!("無法開啟磁碟區 \\\\.\\{drive}:（錯誤碼 {}，需要管理員權限）", code.0)
    })?;

    let journal = match handle.query_journal() {
        Ok(j) => j,
        Err(code) if is_journal_reset(code) || code.0 == 1179 => {
            handle
                .create_journal()
                .map_err(|c| format!("無法建立 USN Journal（錯誤碼 {}）", c.0))?;
            handle
                .query_journal()
                .map_err(|c| format!("查詢 USN Journal 失敗（錯誤碼 {}）", c.0))?
        }
        Err(code) => {
            return Err(format!("查詢 USN Journal 失敗（錯誤碼 {}）", code.0));
        }
    };

    let start_usn = journal.next_usn;

    // Full MFT enumeration into a fresh index, then publish it atomically so
    // concurrent searches never observe a half-built index.
    let mut built = VolumeIndex::new(drive);
    handle
        .enum_mft(start_usn, |rec| {
            built.upsert(rec.frn, rec.parent, &rec.name, rec.attrs);
        })
        .map_err(|code| format!("列舉 MFT 失敗（錯誤碼 {}）", code.0))?;
    built.journal_id = journal.journal_id;
    built.next_usn = start_usn;
    built.error = None;
    built.initial_done = true;
    {
        let mut g = vol.write().unwrap_or_else(|e| e.into_inner());
        *g = built;
    }
    log(&format!(
        "volume {drive}: initial index ready (journal={} usn={} entries={})",
        journal.journal_id,
        start_usn,
        vol.read().unwrap_or_else(|e| e.into_inner()).entry_count()
    ));
    if !*marked_done {
        *marked_done = true;
        state.mark_initial_done();
    }

    let mut next_usn = start_usn;
    let journal_id = journal.journal_id;

    while !state.stop.load(Ordering::SeqCst) {
        sleep_interruptible(state, USN_POLL_INTERVAL);
        if state.stop.load(Ordering::SeqCst) {
            break;
        }
        let batch = match handle.read_usn(next_usn, journal_id) {
            Ok(batch) => batch,
            Err(code) if is_journal_reset(code) => {
                return Ok(());
            }
            Err(code) => {
                return Err(format!("讀取 USN Journal 失敗（錯誤碼 {}）", code.0));
            }
        };
        let (new_usn, records) = batch;
        if records.is_empty() && new_usn == next_usn {
            continue;
        }
        {
            let mut g = vol.write().unwrap_or_else(|e| e.into_inner());
            for rec in &records {
                g.apply_usn(rec.frn, rec.parent, rec.reason, &rec.name, rec.attrs);
            }
            g.next_usn = new_usn;
            g.error = None;
            g.maybe_compact();
        }
        next_usn = new_usn;
    }
    Ok(())
}
