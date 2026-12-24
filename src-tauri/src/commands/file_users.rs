//! 「誰正在使用」掃描（PowerToys File Locksmith 類功能）。
//!
//! - Windows：Restart Manager 一次註冊展開後的檔案找候選程序，再以子集遞迴
//!   對應確切命中檔案；目錄 handle／cwd 以 FileProcessIdsUsingFileInformation 查。
//! - Linux：掃描 /proc 的 fd、cwd、exe 與 maps，不依賴 lsof 是否安裝。
//! - macOS：解析系統 /usr/sbin/lsof 的 -F0 欄位輸出。
//!
//! 結束程序前一律重掃並核對程序身分（啟動時間／執行檔），防 PID reuse。

use crate::error::{AppError, AppResult};
use crate::models::{FileUserHit, FileUserProcess, FileUsersResult, TerminateFileUserResult};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

const MAX_INPUT_PATHS: usize = 512;
const MAX_PROCESSES: usize = 200;
const MAX_HITS_PER_PROCESS: usize = 100;
#[cfg(windows)]
const MAX_WINDOWS_FILES: usize = 2_000;
#[cfg(windows)]
const MAX_WINDOWS_DIRS_QUERIED: usize = 64;
#[cfg(windows)]
const MAX_WINDOWS_VISITED_ENTRIES: usize = 20_000;
#[cfg(windows)]
const MAX_RM_MAPPING_QUERIES: usize = 192;
#[cfg(windows)]
const MAX_DIRECT_FILE_QUERIES: usize = 16;

fn platform_name() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        "other"
    }
}

/// 是否為虛擬／遠端路徑（sftp://、smb://、computer:// 等）。
/// Windows 磁碟路徑 `C://` 的 scheme 只有一個字母，不算遠端。
fn is_remote_scheme(path: &str) -> bool {
    let trimmed = path.trim_start();
    let Some(pos) = trimmed.find("://") else {
        return false;
    };
    let scheme = &trimmed[..pos];
    scheme.len() >= 2
        && scheme
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

#[derive(Debug, Clone)]
struct TargetRoot {
    path: PathBuf,
    is_dir: bool,
    exists: bool,
}

fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    if let Some(rest) = raw.strip_prefix(r"\\?\") {
        return PathBuf::from(rest);
    }
    path.to_path_buf()
}

/// 純字串正規化（不做 I/O）：處理 `.`／`..`，保留根目錄與 UNC 前綴。
fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                // 已在根目錄時 pop 會回傳 false，維持根目錄
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    if out.as_os_str().is_empty() {
        out.push(".");
    }
    out
}

fn normalize_input_path(raw: &str) -> AppResult<TargetRoot> {
    if raw.is_empty() || raw.contains('\0') {
        return Err(AppError::new("INVALID_PATH", "path is empty"));
    }
    if is_remote_scheme(raw) {
        return Err(AppError::new(
            "FILE_USERS_REMOTE_UNSUPPORTED",
            "remote paths cannot be scanned for local processes",
        ));
    }
    let given = PathBuf::from(raw);
    let absolute = if given.is_absolute() {
        given
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(&given))
            .unwrap_or(given)
    };
    let (path, exists, is_dir) = match std::fs::canonicalize(&absolute) {
        Ok(canonical) => {
            let canonical = strip_verbatim_prefix(&canonical);
            let is_dir = std::fs::metadata(&canonical)
                .map(|m| m.is_dir())
                .unwrap_or(false);
            (canonical, true, is_dir)
        }
        Err(_) => {
            // 路徑不存在（或失效連結）：保留絕對路徑字串，Unix 仍可比對
            // 「已刪除但仍開啟」的檔案；Windows 則會在查詢時計入無法存取。
            let link_exists = std::fs::symlink_metadata(&absolute).is_ok();
            (lexical_normalize(&absolute), link_exists, false)
        }
    };
    Ok(TargetRoot {
        path,
        is_dir,
        exists,
    })
}

/// 路徑比對鍵：Windows／macOS 不分大小寫，Linux 分大小寫。
fn path_key_str(path: &str, platform: &str) -> String {
    let mut key = path.to_string();
    if platform == "windows" {
        if let Some(rest) = key.strip_prefix(r"\\?\UNC\") {
            key = format!(r"\\{rest}");
        } else if let Some(rest) = key.strip_prefix(r"\\?\") {
            key = rest.to_string();
        }
        key = key.replace('\\', "/");
    }
    while key.len() > 1 && key.ends_with('/') {
        key.pop();
    }
    if platform == "windows" || platform == "macos" {
        key = key.to_lowercase();
    }
    key
}

fn path_key(path: &Path) -> String {
    path_key_str(&path.to_string_lossy(), platform_name())
}

/// candidate 是否等於 root，或（root 為目錄時）位於 root 之下。
/// 以路徑邊界比對，避免 `/tmp/foo` 誤配 `/tmp/foobar`。
fn path_matches_str(candidate: &str, root: &str, root_is_dir: bool, platform: &str) -> bool {
    let candidate_key = path_key_str(candidate, platform);
    let root_key = path_key_str(root, platform);
    if candidate_key == root_key {
        return true;
    }
    if !root_is_dir {
        return false;
    }
    if root_key == "/" {
        return candidate_key.starts_with('/');
    }
    // Windows 磁碟根目錄 key 形如 `c:`，子路徑為 `c:/...`
    let prefix = format!("{root_key}/");
    candidate_key.starts_with(&prefix)
}

#[cfg_attr(not(windows), allow(dead_code))]
fn path_matches(candidate: &Path, root: &TargetRoot) -> bool {
    path_matches_str(
        &candidate.to_string_lossy(),
        &root.path.to_string_lossy(),
        root.is_dir,
        platform_name(),
    )
}

/// Unix /proc fd symlink 對已刪除檔案會加上 ` (deleted)` 後綴。
#[cfg_attr(windows, allow(dead_code))]
fn strip_deleted_suffix(path: &str) -> (&str, bool) {
    match path.strip_suffix(" (deleted)") {
        Some(stripped) => (stripped, true),
        None => (path, false),
    }
}

/// /proc/<pid>/fdinfo 的 flags（八進位）→ 存取模式。
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn access_mode_from_fd_flags(flags: u32) -> Option<&'static str> {
    // O_ACCMODE = 0o3；O_APPEND = 0o2000
    match flags & 0o3 {
        0 => Some("read"),
        1 => {
            if flags & 0o2000 != 0 {
                Some("append")
            } else {
                Some("write")
            }
        }
        2 => Some("readWrite"),
        _ => None,
    }
}

/// lsof -F 的 a 欄位 → 存取模式。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn access_mode_from_lsof(value: &str) -> Option<&'static str> {
    match value.trim() {
        "r" => Some("read"),
        "w" => Some("write"),
        "u" => Some("readWrite"),
        _ => None,
    }
}

/// /proc/<pid>/stat 的 starttime（第 22 欄），comm 可能含空白與括號。
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn parse_proc_stat_start_time(stat: &str) -> Option<String> {
    let after_comm = stat.rsplit_once(')')?.1;
    // after_comm 以第 3 欄 state 開頭，starttime 為第 22 欄 → 索引 19
    after_comm
        .split_whitespace()
        .nth(19)
        .map(|value| value.to_string())
}

fn normalize_process_name(name: &str) -> String {
    name.trim().to_lowercase()
}

/// 明顯危險、拒絕結束的程序。回傳阻擋原因代碼。
fn terminate_blocked_reason(
    pid: u32,
    name: &str,
    platform: &str,
    current_pid: u32,
    critical: bool,
) -> Option<&'static str> {
    if pid == current_pid {
        return Some("self");
    }
    if pid <= 1 || (platform == "windows" && pid == 4) {
        return Some("systemProcess");
    }
    if critical {
        return Some("criticalProcess");
    }
    let normalized = normalize_process_name(name);
    let blocked: &[&str] = match platform {
        "windows" => &[
            "system",
            "registry",
            "memory compression",
            "secure system",
            "smss.exe",
            "csrss.exe",
            "wininit.exe",
            "winlogon.exe",
            "services.exe",
            "lsass.exe",
            "svchost.exe",
        ],
        "macos" => &["launchd", "kernel_task", "windowserver", "loginwindow"],
        _ => &["init", "systemd"],
    };
    if blocked.contains(&normalized.as_str()) {
        return Some("systemProcess");
    }
    None
}

#[derive(Debug, Default)]
struct MutableProcess {
    pid: u32,
    name: Option<String>,
    user: Option<String>,
    executable_path: Option<String>,
    start_token: Option<String>,
    critical: bool,
    hits: Vec<FileUserHit>,
    hit_keys: HashSet<String>,
}

impl MutableProcess {
    fn new(pid: u32) -> Self {
        Self {
            pid,
            ..Default::default()
        }
    }

    /// 加入命中；回傳是否因命中上限而截斷。
    fn add_hit(&mut self, hit: FileUserHit) -> bool {
        let key = format!(
            "{}|{}|{}|{}",
            hit.path.as_deref().unwrap_or(""),
            hit.kind,
            hit.access_mode.as_deref().unwrap_or(""),
            hit.deleted
        );
        if self.hit_keys.contains(&key) {
            return false;
        }
        if self.hits.len() >= MAX_HITS_PER_PROCESS {
            return true;
        }
        self.hit_keys.insert(key);
        self.hits.push(hit);
        false
    }
}

#[derive(Debug, Default)]
struct ScanContext {
    input_path_count: usize,
    checked_path_count: usize,
    truncated: bool,
    inaccessible_process_count: usize,
    warnings: BTreeSet<String>,
}

impl ScanContext {
    fn warn(&mut self, code: &str) {
        self.warnings.insert(code.to_string());
    }
}

fn finalize_result(
    mut processes: BTreeMap<u32, MutableProcess>,
    mut ctx: ScanContext,
) -> FileUsersResult {
    let platform = platform_name();
    let current_pid = std::process::id();
    let mut list: Vec<FileUserProcess> = processes
        .values_mut()
        .map(|process| {
            if process.hits.iter().any(|hit| hit.path.is_some()) {
                process.hits.retain(|hit| hit.path.is_some());
            }
            process.hits.sort_by(|a, b| {
                a.path
                    .cmp(&b.path)
                    .then_with(|| a.kind.cmp(&b.kind))
                    .then_with(|| a.access_mode.cmp(&b.access_mode))
            });
            let name = process
                .name
                .clone()
                .filter(|value| !value.trim().is_empty())
                .unwrap_or_else(|| format!("PID {}", process.pid));
            let blocked = terminate_blocked_reason(
                process.pid,
                &name,
                platform,
                current_pid,
                process.critical,
            );
            FileUserProcess {
                pid: process.pid,
                name,
                user: process.user.clone(),
                executable_path: process.executable_path.clone(),
                start_token: process.start_token.clone(),
                hits: std::mem::take(&mut process.hits),
                can_terminate: blocked.is_none(),
                terminate_blocked_reason: blocked.map(|value| value.to_string()),
            }
        })
        .collect();
    list.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.pid.cmp(&b.pid))
    });
    if list.len() > MAX_PROCESSES {
        list.truncate(MAX_PROCESSES);
        ctx.truncated = true;
        ctx.warn("resultTruncated");
    }
    FileUsersResult {
        platform: platform.to_string(),
        processes: list,
        input_path_count: ctx.input_path_count,
        checked_path_count: ctx.checked_path_count,
        truncated: ctx.truncated,
        inaccessible_process_count: ctx.inaccessible_process_count,
        warnings: ctx.warnings.into_iter().collect(),
    }
}

fn prepare_roots(paths: &[String], ctx: &mut ScanContext) -> AppResult<Vec<TargetRoot>> {
    if paths.is_empty() {
        return Err(AppError::new("INVALID_INPUT", "no paths given"));
    }
    ctx.input_path_count = paths.len();
    let mut roots = Vec::new();
    let mut seen = HashSet::new();
    for raw in paths.iter().take(MAX_INPUT_PATHS) {
        let root = normalize_input_path(raw)?;
        if seen.insert(path_key(&root.path)) {
            roots.push(root);
        }
    }
    if paths.len() > MAX_INPUT_PATHS {
        ctx.truncated = true;
        ctx.warn("inputTruncated");
    }
    if roots.iter().any(|root| !root.exists) {
        ctx.warn("targetInaccessible");
    }
    Ok(roots)
}

// ---------- macOS lsof 解析（跨平台可單元測試） ----------

#[derive(Debug, Default, Clone, PartialEq, Eq)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
struct LsofFile {
    fd: String,
    access_mode: Option<String>,
    file_type: String,
    name: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
struct LsofProcess {
    pid: u32,
    command: String,
    login_name: Option<String>,
    uid: Option<String>,
    files: Vec<LsofFile>,
}

/// 解析 `lsof -F0pcLufan` 輸出：欄位以 NUL 結尾，程序／檔案集合之間
/// 另有一個 NL。檔名可含空白與換行（NUL 不可能出現在路徑中）。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn parse_lsof_output(bytes: &[u8]) -> Vec<LsofProcess> {
    let mut processes: Vec<LsofProcess> = Vec::new();
    let mut current_file: Option<LsofFile> = None;

    fn flush_file(processes: &mut Vec<LsofProcess>, current_file: &mut Option<LsofFile>) {
        if let Some(file) = current_file.take() {
            if let Some(process) = processes.last_mut() {
                process.files.push(file);
            }
        }
    }

    for token in bytes.split(|byte| *byte == 0) {
        if token.is_empty() {
            continue;
        }
        // 集合結束的 NL 會黏在下一個欄位開頭
        let token = if token.first() == Some(&b'\n') {
            &token[1..]
        } else {
            token
        };
        if token.is_empty() {
            continue;
        }
        let field = token[0] as char;
        let value = String::from_utf8_lossy(&token[1..]).into_owned();
        match field {
            'p' => {
                flush_file(&mut processes, &mut current_file);
                if let Ok(pid) = value.trim().parse::<u32>() {
                    processes.push(LsofProcess {
                        pid,
                        ..Default::default()
                    });
                }
            }
            'c' => {
                if let Some(process) = processes.last_mut() {
                    process.command = value;
                }
            }
            'L' => {
                if let Some(process) = processes.last_mut() {
                    process.login_name = Some(value);
                }
            }
            'u' => {
                if let Some(process) = processes.last_mut() {
                    process.uid = Some(value);
                }
            }
            'f' => {
                flush_file(&mut processes, &mut current_file);
                current_file = Some(LsofFile {
                    fd: value,
                    ..Default::default()
                });
            }
            'a' => {
                if let Some(file) = current_file.as_mut() {
                    file.access_mode = access_mode_from_lsof(&value).map(|mode| mode.to_string());
                }
            }
            't' => {
                if let Some(file) = current_file.as_mut() {
                    file.file_type = value;
                }
            }
            'n' => {
                if let Some(file) = current_file.as_mut() {
                    file.name = value;
                }
            }
            _ => {}
        }
    }
    flush_file(&mut processes, &mut current_file);
    processes
}

// ---------- Windows ----------

#[cfg(windows)]
#[derive(Debug, Clone)]
struct RmCandidate {
    pid: u32,
    start_token: String,
    app_name: String,
    service_name: String,
    app_type: i32,
}

#[cfg(windows)]
struct WindowsProcessInfo {
    executable_path: Option<String>,
    user: Option<String>,
    start_token: Option<String>,
}

#[cfg(windows)]
fn wide_path(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

#[cfg(windows)]
fn parse_wide_slice(values: &[u16]) -> String {
    let end = values
        .iter()
        .position(|value| *value == 0)
        .unwrap_or(values.len());
    String::from_utf16_lossy(&values[..end])
}

#[cfg(windows)]
struct HandleGuard(windows::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Drop for HandleGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(self.0);
            }
        }
    }
}

#[cfg(windows)]
struct RmSession(u32);

#[cfg(windows)]
impl Drop for RmSession {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::System::RestartManager::RmEndSession(self.0);
        }
    }
}

/// 以 Restart Manager 查詢哪些程序正在使用這批檔案。
/// RM 只回報程序、不對應確切檔案，確切命中由 map_rm_hits 遞迴子集對應。
#[cfg(windows)]
fn rm_query(files: &[PathBuf]) -> AppResult<Vec<RmCandidate>> {
    use windows::Win32::Foundation::ERROR_MORE_DATA;
    use windows::Win32::System::RestartManager::{
        RM_PROCESS_INFO, RmGetList, RmRegisterResources, RmStartSession,
    };
    use windows::core::{PCWSTR, PWSTR};

    if files.is_empty() {
        return Ok(Vec::new());
    }
    let mut session_handle = 0u32;
    // CCH_RM_SESSION_KEY = 32，另加結尾 NUL
    let mut session_key = [0u16; 33];
    let result =
        unsafe { RmStartSession(&mut session_handle, None, PWSTR(session_key.as_mut_ptr())) };
    result
        .ok()
        .map_err(|err| AppError::new("FILE_USERS_SCAN_FAILED", err.to_string()))?;
    let session = RmSession(session_handle);

    let wide_files: Vec<Vec<u16>> = files.iter().map(|path| wide_path(path)).collect();
    let file_names: Vec<PCWSTR> = wide_files
        .iter()
        .map(|wide| PCWSTR(wide.as_ptr()))
        .collect();
    let result = unsafe { RmRegisterResources(session.0, Some(&file_names), None, None) };
    result
        .ok()
        .map_err(|err| AppError::new("FILE_USERS_SCAN_FAILED", err.to_string()))?;

    let mut infos: Vec<RM_PROCESS_INFO> = Vec::new();
    for _ in 0..4 {
        let mut needed = 0u32;
        let mut count = infos.len() as u32;
        let mut reboot_reason = 0u32;
        let result = unsafe {
            RmGetList(
                session.0,
                &mut needed,
                &mut count,
                if infos.is_empty() {
                    None
                } else {
                    Some(infos.as_mut_ptr())
                },
                &mut reboot_reason,
            )
        };
        if result == ERROR_MORE_DATA {
            infos = vec![RM_PROCESS_INFO::default(); needed as usize];
            continue;
        }
        result
            .ok()
            .map_err(|err| AppError::new("FILE_USERS_SCAN_FAILED", err.to_string()))?;
        infos.truncate(count as usize);
        return Ok(infos
            .iter()
            .map(|info| {
                let start = info.Process.ProcessStartTime;
                let start_value =
                    ((start.dwHighDateTime as u64) << 32) | start.dwLowDateTime as u64;
                RmCandidate {
                    pid: info.Process.dwProcessId,
                    start_token: start_value.to_string(),
                    app_name: parse_wide_slice(&info.strAppName),
                    service_name: parse_wide_slice(&info.strServiceShortName),
                    app_type: info.ApplicationType.0,
                }
            })
            .collect());
    }
    Err(AppError::new(
        "FILE_USERS_SCAN_FAILED",
        "Restart Manager process list kept growing",
    ))
}

/// 查詢單一路徑（檔案或目錄）被哪些 PID 開啟。
/// FileProcessIdsUsingFileInformation 不會把查詢者自己的 handle 算進去，
/// 且目錄 handle／cwd 也查得到（Restart Manager 查不到目錄）。
#[cfg(windows)]
fn pids_using_path(path: &Path) -> AppResult<Vec<u32>> {
    use windows::Wdk::Storage::FileSystem::{
        FileProcessIdsUsingFileInformation, NtQueryInformationFile,
    };
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE,
        FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::Win32::System::IO::IO_STATUS_BLOCK;
    use windows::core::PCWSTR;

    const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004_u32 as i32;
    const STATUS_BUFFER_TOO_SMALL: i32 = 0xC000_0023_u32 as i32;
    const STATUS_BUFFER_OVERFLOW: i32 = 0x8000_0005_u32 as i32;

    let wide = wide_path(path);
    let handle = unsafe {
        CreateFileW(
            PCWSTR(wide.as_ptr()),
            FILE_READ_ATTRIBUTES.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            None,
        )
    }
    .map_err(|err| AppError::new("FILE_USERS_SCAN_FAILED", err.to_string()))?;
    let handle = HandleGuard(handle);

    let mut capacity = 64usize;
    loop {
        // 結構：ULONG NumberOfProcessIdsInList; ULONG_PTR ProcessIdList[]
        // 以 usize 為單位配置，確保 ProcessIdList 對齊。
        let mut buffer = vec![0usize; capacity + 1];
        let mut io_status = IO_STATUS_BLOCK::default();
        let status = unsafe {
            NtQueryInformationFile(
                handle.0,
                &mut io_status,
                buffer.as_mut_ptr() as *mut std::ffi::c_void,
                (buffer.len() * std::mem::size_of::<usize>()) as u32,
                FileProcessIdsUsingFileInformation,
            )
        };
        if matches!(
            status.0,
            STATUS_INFO_LENGTH_MISMATCH | STATUS_BUFFER_TOO_SMALL | STATUS_BUFFER_OVERFLOW
        ) {
            capacity = capacity.saturating_mul(2);
            if capacity > 65_536 {
                return Err(AppError::new(
                    "FILE_USERS_SCAN_FAILED",
                    "too many processes using one path",
                ));
            }
            continue;
        }
        if status.0 < 0 {
            return Err(AppError::new(
                "FILE_USERS_SCAN_FAILED",
                format!("NtQueryInformationFile status 0x{:08X}", status.0 as u32),
            ));
        }
        let count = unsafe { std::ptr::read_unaligned(buffer.as_ptr() as *const u32) } as usize;
        let count = count.min(capacity);
        return Ok(buffer[1..=count].iter().map(|pid| *pid as u32).collect());
    }
}

#[cfg(windows)]
fn process_info_windows(pid: u32) -> Option<WindowsProcessInfo> {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::Security::{
        GetTokenInformation, LookupAccountSidW, SID_NAME_USE, TOKEN_QUERY, TOKEN_USER, TokenUser,
    };
    use windows::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };
    use windows::core::PWSTR;

    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let handle = HandleGuard(handle);

    let executable_path = {
        let mut buffer = vec![0u16; 32_768];
        let mut size = buffer.len() as u32;
        let ok = unsafe {
            QueryFullProcessImageNameW(
                handle.0,
                PROCESS_NAME_WIN32,
                PWSTR(buffer.as_mut_ptr()),
                &mut size,
            )
        }
        .is_ok();
        if ok && size > 0 {
            Some(parse_wide_slice(&buffer[..size as usize]))
        } else {
            None
        }
    };

    let start_token = {
        let mut creation = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        let ok =
            unsafe { GetProcessTimes(handle.0, &mut creation, &mut exit, &mut kernel, &mut user) }
                .is_ok();
        if ok {
            let value = ((creation.dwHighDateTime as u64) << 32) | creation.dwLowDateTime as u64;
            Some(value.to_string())
        } else {
            None
        }
    };

    let user = (|| -> Option<String> {
        let mut token = windows::Win32::Foundation::HANDLE::default();
        unsafe { OpenProcessToken(handle.0, TOKEN_QUERY, &mut token) }.ok()?;
        let token = HandleGuard(token);
        let mut needed = 0u32;
        let _ = unsafe { GetTokenInformation(token.0, TokenUser, None, 0, &mut needed) };
        if needed == 0 {
            return None;
        }
        let mut buffer = vec![0usize; (needed as usize).div_ceil(std::mem::size_of::<usize>())];
        unsafe {
            GetTokenInformation(
                token.0,
                TokenUser,
                Some(buffer.as_mut_ptr() as *mut std::ffi::c_void),
                needed,
                &mut needed,
            )
        }
        .ok()?;
        let token_user = unsafe { &*(buffer.as_ptr() as *const TOKEN_USER) };
        let mut name = vec![0u16; 256];
        let mut name_len = name.len() as u32;
        let mut domain = vec![0u16; 256];
        let mut domain_len = domain.len() as u32;
        let mut sid_use = SID_NAME_USE::default();
        unsafe {
            LookupAccountSidW(
                None,
                token_user.User.Sid,
                Some(PWSTR(name.as_mut_ptr())),
                &mut name_len,
                Some(PWSTR(domain.as_mut_ptr())),
                &mut domain_len,
                &mut sid_use,
            )
        }
        .ok()?;
        let name = parse_wide_slice(&name);
        let domain = parse_wide_slice(&domain);
        if name.is_empty() {
            None
        } else if domain.is_empty() {
            Some(name)
        } else {
            Some(format!(r"{domain}\{name}"))
        }
    })();

    Some(WindowsProcessInfo {
        executable_path,
        user,
        start_token,
    })
}

#[cfg(windows)]
struct WindowsTargets {
    files: Vec<PathBuf>,
    dirs: Vec<PathBuf>,
    direct_files: Vec<PathBuf>,
}

#[cfg(windows)]
fn expand_windows_targets(roots: &[TargetRoot], ctx: &mut ScanContext) -> WindowsTargets {
    let mut files: Vec<PathBuf> = Vec::new();
    let mut file_keys = HashSet::new();
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut dir_keys = HashSet::new();
    let mut direct_files: Vec<PathBuf> = Vec::new();
    let mut visited = 0usize;

    fn add_file(
        path: PathBuf,
        files: &mut Vec<PathBuf>,
        file_keys: &mut HashSet<String>,
        ctx: &mut ScanContext,
    ) {
        if file_keys.insert(path_key(&path)) {
            if files.len() < MAX_WINDOWS_FILES {
                files.push(path);
            } else {
                ctx.truncated = true;
                ctx.warn("folderTruncated");
            }
        }
    }

    for root in roots {
        if !root.is_dir {
            direct_files.push(root.path.clone());
            add_file(root.path.clone(), &mut files, &mut file_keys, ctx);
            continue;
        }
        if dir_keys.insert(path_key(&root.path)) && dirs.len() < MAX_WINDOWS_DIRS_QUERIED {
            dirs.push(root.path.clone());
        }
        let walker = walkdir::WalkDir::new(&root.path)
            .follow_links(false)
            .sort_by_file_name();
        for entry in walker {
            visited += 1;
            if visited > MAX_WINDOWS_VISITED_ENTRIES {
                ctx.truncated = true;
                ctx.warn("folderTruncated");
                break;
            }
            let entry = match entry {
                Ok(entry) => entry,
                Err(_) => {
                    ctx.warn("targetInaccessible");
                    continue;
                }
            };
            if entry.depth() == 0 {
                continue;
            }
            let file_type = entry.file_type();
            if file_type.is_dir() {
                if dir_keys.insert(path_key(entry.path())) {
                    if dirs.len() < MAX_WINDOWS_DIRS_QUERIED {
                        dirs.push(entry.path().to_path_buf());
                    } else {
                        ctx.truncated = true;
                        ctx.warn("directoryScanTruncated");
                    }
                }
            } else {
                add_file(entry.path().to_path_buf(), &mut files, &mut file_keys, ctx);
            }
        }
    }
    ctx.checked_path_count = files.len() + dirs.len();
    WindowsTargets {
        files,
        dirs,
        direct_files,
    }
}

/// 把 Restart Manager 候選程序對應到確切命中檔案：遞迴切半查詢子集。
/// 查詢次數有預算上限，超過時以「無法對應確切檔案」的命中呈現並標記截斷。
#[cfg(windows)]
fn map_rm_hits(
    files: &[PathBuf],
    candidates: &[RmCandidate],
    processes: &mut BTreeMap<u32, MutableProcess>,
    budget: &mut usize,
    ctx: &mut ScanContext,
) {
    if files.is_empty() || candidates.is_empty() {
        return;
    }
    if files.len() == 1 {
        for candidate in candidates {
            let process = processes
                .entry(candidate.pid)
                .or_insert_with(|| MutableProcess::new(candidate.pid));
            if process.add_hit(FileUserHit {
                path: Some(files[0].to_string_lossy().into_owned()),
                access_mode: None,
                kind: "openFile".to_string(),
                deleted: false,
            }) {
                ctx.truncated = true;
                ctx.warn("resultTruncated");
            }
        }
        return;
    }
    if *budget < 2 {
        ctx.truncated = true;
        ctx.warn("mappingTruncated");
        for candidate in candidates {
            let process = processes
                .entry(candidate.pid)
                .or_insert_with(|| MutableProcess::new(candidate.pid));
            process.add_hit(FileUserHit {
                path: None,
                access_mode: None,
                kind: "reported".to_string(),
                deleted: false,
            });
        }
        return;
    }
    let mid = files.len() / 2;
    let (left_files, right_files) = files.split_at(mid);
    let parent_keys: HashSet<(u32, String)> = candidates
        .iter()
        .map(|candidate| (candidate.pid, candidate.start_token.clone()))
        .collect();
    for subset in [left_files, right_files] {
        *budget -= 1;
        match rm_query(subset) {
            Ok(found) => {
                let subset_candidates: Vec<RmCandidate> = found
                    .into_iter()
                    .filter(|candidate| {
                        parent_keys.contains(&(candidate.pid, candidate.start_token.clone()))
                    })
                    .collect();
                map_rm_hits(subset, &subset_candidates, processes, budget, ctx);
            }
            Err(_) => {
                ctx.warn("restartManagerFailed");
                for candidate in candidates {
                    let process = processes
                        .entry(candidate.pid)
                        .or_insert_with(|| MutableProcess::new(candidate.pid));
                    process.add_hit(FileUserHit {
                        path: None,
                        access_mode: None,
                        kind: "reported".to_string(),
                        deleted: false,
                    });
                }
                return;
            }
        }
    }
}

#[cfg(windows)]
fn scan_windows(roots: &[TargetRoot], ctx: &mut ScanContext) -> BTreeMap<u32, MutableProcess> {
    let targets = expand_windows_targets(roots, ctx);
    let mut processes: BTreeMap<u32, MutableProcess> = BTreeMap::new();
    let mut rm_info: HashMap<u32, RmCandidate> = HashMap::new();

    if !targets.files.is_empty() {
        match rm_query(&targets.files) {
            Ok(candidates) => {
                for candidate in &candidates {
                    rm_info
                        .entry(candidate.pid)
                        .or_insert_with(|| candidate.clone());
                }
                let mut budget = MAX_RM_MAPPING_QUERIES;
                map_rm_hits(
                    &targets.files,
                    &candidates,
                    &mut processes,
                    &mut budget,
                    ctx,
                );
            }
            Err(_) => {
                ctx.warn("restartManagerFailed");
                // RM 失敗時退回逐檔查詢，但只在檔案數少時，避免逐檔成本爆掉
                if targets.files.len() <= MAX_WINDOWS_DIRS_QUERIED {
                    for file in &targets.files {
                        if let Ok(pids) = pids_using_path(file) {
                            for pid in pids {
                                let process = processes
                                    .entry(pid)
                                    .or_insert_with(|| MutableProcess::new(pid));
                                process.add_hit(FileUserHit {
                                    path: Some(file.to_string_lossy().into_owned()),
                                    access_mode: None,
                                    kind: "openFile".to_string(),
                                    deleted: false,
                                });
                            }
                        }
                    }
                } else {
                    ctx.truncated = true;
                }
            }
        }
    }

    // 使用者直接選取的檔案另外逐檔查，補 Restart Manager 可能漏掉的持有者
    if targets.direct_files.len() <= MAX_DIRECT_FILE_QUERIES {
        for file in &targets.direct_files {
            match pids_using_path(file) {
                Ok(pids) => {
                    for pid in pids {
                        let process = processes
                            .entry(pid)
                            .or_insert_with(|| MutableProcess::new(pid));
                        process.add_hit(FileUserHit {
                            path: Some(file.to_string_lossy().into_owned()),
                            access_mode: None,
                            kind: "openFile".to_string(),
                            deleted: false,
                        });
                    }
                }
                Err(_) => ctx.warn("targetInaccessible"),
            }
        }
    }

    // 目錄 handle／cwd：Restart Manager 查不到，逐目錄查（有上限）
    for dir in &targets.dirs {
        match pids_using_path(dir) {
            Ok(pids) => {
                for pid in pids {
                    let process = processes
                        .entry(pid)
                        .or_insert_with(|| MutableProcess::new(pid));
                    process.add_hit(FileUserHit {
                        path: Some(dir.to_string_lossy().into_owned()),
                        access_mode: None,
                        kind: "directory".to_string(),
                        deleted: false,
                    });
                }
            }
            Err(_) => ctx.warn("targetInaccessible"),
        }
    }

    // FileMgrA 自己：cwd／執行檔命中另外標示（結束按鈕會被停用）
    let current_pid = std::process::id();
    if let Ok(cwd) = std::env::current_dir() {
        if roots
            .iter()
            .any(|root| root.is_dir && path_matches(&cwd, root))
        {
            let process = processes
                .entry(current_pid)
                .or_insert_with(|| MutableProcess::new(current_pid));
            process.add_hit(FileUserHit {
                path: Some(cwd.to_string_lossy().into_owned()),
                access_mode: None,
                kind: "cwd".to_string(),
                deleted: false,
            });
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if roots.iter().any(|root| path_matches(&exe, root)) {
            let process = processes
                .entry(current_pid)
                .or_insert_with(|| MutableProcess::new(current_pid));
            process.add_hit(FileUserHit {
                path: Some(exe.to_string_lossy().into_owned()),
                access_mode: None,
                kind: "executable".to_string(),
                deleted: false,
            });
        }
    }

    // 補齊程序資訊：名稱、使用者、執行檔路徑、啟動時間
    for process in processes.values_mut() {
        let rm = rm_info.get(&process.pid);
        if let Some(rm) = rm {
            // RM_APP_TYPE::RmCritical = 1000
            process.critical = rm.app_type == 1000;
            process.start_token = Some(rm.start_token.clone());
        }
        if let Some(info) = process_info_windows(process.pid) {
            if info.start_token.is_some() {
                process.start_token = info.start_token;
            }
            process.user = info.user;
            if let Some(exe) = info.executable_path {
                process.name = Path::new(&exe)
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned());
                process.executable_path = Some(exe);
            }
        }
        if process.name.is_none() {
            if let Some(rm) = rm {
                if !rm.app_name.trim().is_empty() {
                    process.name = Some(rm.app_name.clone());
                } else if !rm.service_name.trim().is_empty() {
                    process.name = Some(rm.service_name.clone());
                }
            }
        }
        if process.user.is_none() || process.executable_path.is_none() {
            ctx.warn("mayOmitOtherUsers");
        }
    }
    ctx.warn("accessModeUnavailable");
    processes
}

#[cfg(windows)]
fn terminate_windows(pid: u32, scanned: &FileUserProcess) -> AppResult<TerminateFileUserResult> {
    use windows::Win32::Foundation::{FILETIME, WAIT_OBJECT_0, WAIT_TIMEOUT};
    use windows::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
        PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject,
    };

    let handle = unsafe {
        OpenProcess(
            PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            false,
            pid,
        )
    }
    .map_err(|err| {
        // ERROR_INVALID_PARAMETER (87)：PID 已不存在
        if err.code().0 as u32 & 0xFFFF == 87 {
            AppError::new("PROCESS_NO_LONGER_USING", "process already exited")
        } else {
            AppError::new("TERMINATE_FAILED", err.to_string())
        }
    })?;
    let handle = HandleGuard(handle);

    // 結束前最後核對身分，防 PID reuse
    if let Some(expected_start) = &scanned.start_token {
        let mut creation = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        let ok =
            unsafe { GetProcessTimes(handle.0, &mut creation, &mut exit, &mut kernel, &mut user) }
                .is_ok();
        let actual = ((creation.dwHighDateTime as u64) << 32) | creation.dwLowDateTime as u64;
        if !ok || actual.to_string() != *expected_start {
            return Err(AppError::new(
                "PROCESS_IDENTITY_CHANGED",
                "process identity changed before termination",
            ));
        }
    }
    if let Some(expected_exe) = &scanned.executable_path {
        match process_info_windows(pid).and_then(|info| info.executable_path) {
            Some(actual_exe)
                if path_key_str(&actual_exe, "windows")
                    == path_key_str(expected_exe, "windows") => {}
            _ => {
                return Err(AppError::new(
                    "PROCESS_IDENTITY_CHANGED",
                    "process executable changed before termination",
                ));
            }
        }
    }

    unsafe { TerminateProcess(handle.0, 1) }
        .map_err(|err| AppError::new("TERMINATE_FAILED", err.to_string()))?;
    let wait = unsafe { WaitForSingleObject(handle.0, 3_000) };
    let status = if wait == WAIT_OBJECT_0 {
        "terminated"
    } else if wait == WAIT_TIMEOUT {
        "stillRunning"
    } else {
        "stillRunning"
    };
    Ok(TerminateFileUserResult {
        pid,
        status: status.to_string(),
    })
}

// ---------- Unix 共用 ----------

#[cfg(unix)]
unsafe extern "C" {
    fn kill(pid: i32, sig: i32) -> i32;
    fn geteuid() -> u32;
}

#[cfg(unix)]
fn effective_uid() -> u32 {
    unsafe { geteuid() }
}

// ---------- Linux ----------

#[cfg(target_os = "linux")]
fn linux_passwd_map() -> HashMap<u32, String> {
    let mut map = HashMap::new();
    if let Ok(content) = std::fs::read_to_string("/etc/passwd") {
        for line in content.lines() {
            let fields: Vec<&str> = line.split(':').collect();
            if fields.len() >= 3 {
                if let Ok(uid) = fields[2].parse::<u32>() {
                    map.insert(uid, fields[0].to_string());
                }
            }
        }
    }
    map
}

#[cfg(target_os = "linux")]
fn linux_process_user(pid: u32, passwd: &HashMap<u32, String>) -> Option<String> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("Uid:") {
            // Uid: real effective saved fs，取 effective
            let mut parts = rest.split_whitespace();
            let _real = parts.next();
            let effective = parts.next()?.parse::<u32>().ok()?;
            return Some(
                passwd
                    .get(&effective)
                    .cloned()
                    .unwrap_or_else(|| effective.to_string()),
            );
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn linux_process_name(pid: u32) -> Option<String> {
    if let Ok(comm) = std::fs::read_to_string(format!("/proc/{pid}/comm")) {
        let name = comm.trim().to_string();
        if !name.is_empty() {
            return Some(name);
        }
    }
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    status.lines().find_map(|line| {
        line.strip_prefix("Name:")
            .map(|name| name.trim().to_string())
    })
}

#[cfg(target_os = "linux")]
fn linux_start_token(pid: u32) -> Option<String> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    parse_proc_stat_start_time(&stat)
}

#[cfg(target_os = "linux")]
fn scan_linux(roots: &[TargetRoot], ctx: &mut ScanContext) -> BTreeMap<u32, MutableProcess> {
    ctx.checked_path_count = roots.len();
    if effective_uid() != 0 {
        ctx.warn("mayOmitOtherUsers");
    }
    let passwd = linux_passwd_map();
    let mut processes: BTreeMap<u32, MutableProcess> = BTreeMap::new();
    let Ok(proc_entries) = std::fs::read_dir("/proc") else {
        ctx.warn("permissionLimited");
        return processes;
    };
    let mut pids: Vec<u32> = proc_entries
        .flatten()
        .filter_map(|entry| entry.file_name().to_string_lossy().parse::<u32>().ok())
        .collect();
    pids.sort_unstable();

    for pid in pids {
        let proc_dir = PathBuf::from(format!("/proc/{pid}"));
        let mut process = MutableProcess::new(pid);

        let exe_target = std::fs::read_link(proc_dir.join("exe"))
            .ok()
            .map(|path| path.to_string_lossy().into_owned());
        if let Some(exe) = &exe_target {
            let (exe_path, deleted) = strip_deleted_suffix(exe);
            process.executable_path = Some(exe_path.to_string());
            if roots.iter().any(|root| {
                path_matches_str(exe_path, &root.path.to_string_lossy(), root.is_dir, "linux")
            }) {
                process.add_hit(FileUserHit {
                    path: Some(exe_path.to_string()),
                    access_mode: Some("read".to_string()),
                    kind: "executable".to_string(),
                    deleted,
                });
            }
        }
        if let Ok(cwd) = std::fs::read_link(proc_dir.join("cwd")) {
            let cwd_raw = cwd.to_string_lossy().into_owned();
            let (cwd_path, deleted) = strip_deleted_suffix(&cwd_raw);
            if roots.iter().any(|root| {
                root.is_dir
                    && path_matches_str(cwd_path, &root.path.to_string_lossy(), true, "linux")
            }) {
                process.add_hit(FileUserHit {
                    path: Some(cwd_path.to_string()),
                    access_mode: None,
                    kind: "cwd".to_string(),
                    deleted,
                });
            }
        }

        match std::fs::read_dir(proc_dir.join("fd")) {
            Ok(fd_entries) => {
                for fd_entry in fd_entries.flatten() {
                    let Ok(target) = std::fs::read_link(fd_entry.path()) else {
                        continue;
                    };
                    let target_raw = target.to_string_lossy().into_owned();
                    let (target_path, deleted) = strip_deleted_suffix(&target_raw);
                    if !target_path.starts_with('/') {
                        continue; // socket / pipe / anon_inode 等
                    }
                    if !roots.iter().any(|root| {
                        path_matches_str(
                            target_path,
                            &root.path.to_string_lossy(),
                            root.is_dir,
                            "linux",
                        )
                    }) {
                        continue;
                    }
                    let access_mode =
                        std::fs::read_to_string(proc_dir.join("fdinfo").join(fd_entry.file_name()))
                            .ok()
                            .and_then(|info| {
                                info.lines().find_map(|line| {
                                    line.strip_prefix("flags:")
                                        .and_then(|value| u32::from_str_radix(value.trim(), 8).ok())
                                })
                            })
                            .and_then(access_mode_from_fd_flags)
                            .map(|mode| mode.to_string());
                    let is_dir = !deleted
                        && std::fs::metadata(target_path)
                            .map(|meta| meta.is_dir())
                            .unwrap_or(false);
                    if process.add_hit(FileUserHit {
                        path: Some(target_path.to_string()),
                        access_mode,
                        kind: if is_dir {
                            "directory".to_string()
                        } else {
                            "openFile".to_string()
                        },
                        deleted,
                    }) {
                        ctx.truncated = true;
                        ctx.warn("resultTruncated");
                    }
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
                ctx.inaccessible_process_count += 1;
                ctx.warn("permissionLimited");
            }
            Err(_) => {}
        }

        // memory-mapped 檔案（fd 已關閉但仍映射時靠 maps 才看得到）
        if let Ok(maps) = std::fs::read_to_string(proc_dir.join("maps")) {
            for line in maps.lines() {
                let fields: Vec<&str> = line.split_whitespace().collect();
                if fields.len() < 6 {
                    continue;
                }
                let pathname = fields[5..].join(" ");
                let (mapped_path, deleted) = strip_deleted_suffix(&pathname);
                if !mapped_path.starts_with('/') {
                    continue;
                }
                if !roots.iter().any(|root| {
                    path_matches_str(
                        mapped_path,
                        &root.path.to_string_lossy(),
                        root.is_dir,
                        "linux",
                    )
                }) {
                    continue;
                }
                if process
                    .hits
                    .iter()
                    .any(|hit| hit.path.as_deref() == Some(mapped_path))
                {
                    continue;
                }
                let perms = fields[1];
                let access_mode = match (perms.contains('r'), perms.contains('w')) {
                    (true, true) => Some("readWrite".to_string()),
                    (true, false) => Some("read".to_string()),
                    (false, true) => Some("write".to_string()),
                    (false, false) => None,
                };
                let is_executable = process.executable_path.as_deref() == Some(mapped_path);
                if process.add_hit(FileUserHit {
                    path: Some(mapped_path.to_string()),
                    access_mode,
                    kind: if is_executable {
                        "executable".to_string()
                    } else {
                        "mappedFile".to_string()
                    },
                    deleted,
                }) {
                    ctx.truncated = true;
                    ctx.warn("resultTruncated");
                }
            }
        }

        if !process.hits.is_empty() {
            process.name = process
                .executable_path
                .as_deref()
                .and_then(|exe| Path::new(exe).file_name())
                .map(|name| name.to_string_lossy().into_owned())
                .or_else(|| linux_process_name(pid));
            process.user = linux_process_user(pid, &passwd);
            process.start_token = linux_start_token(pid);
            processes.insert(pid, process);
        }
    }
    processes
}

// ---------- macOS ----------

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn proc_pidpath(pid: i32, buffer: *mut std::ffi::c_void, buffer_size: u32) -> i32;
}

#[cfg(target_os = "macos")]
fn macos_executable_path(pid: u32) -> Option<String> {
    let mut buffer = vec![0u8; 4096];
    let len = unsafe {
        proc_pidpath(
            pid as i32,
            buffer.as_mut_ptr() as *mut std::ffi::c_void,
            buffer.len() as u32,
        )
    };
    if len <= 0 {
        return None;
    }
    buffer.truncate(len as usize);
    Some(String::from_utf8_lossy(&buffer).into_owned())
}

#[cfg(target_os = "macos")]
struct CapturedCommand {
    success: bool,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    truncated: bool,
}

/// 執行外部命令並擷取輸出：有逾時與輸出上限，避免 lsof 卡住或輸出爆量。
#[cfg(target_os = "macos")]
fn run_command_capture(
    program: &str,
    args: &[String],
    timeout: std::time::Duration,
    max_bytes: usize,
) -> AppResult<CapturedCommand> {
    use std::io::Read;
    use std::process::{Command, Stdio};

    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| AppError::new("FILE_USERS_SCAN_FAILED", err.to_string()))?;

    fn spawn_reader<R: Read + Send + 'static>(
        mut reader: R,
        max_bytes: usize,
    ) -> std::thread::JoinHandle<(Vec<u8>, bool)> {
        std::thread::spawn(move || {
            let mut out = Vec::new();
            let mut truncated = false;
            let mut chunk = [0u8; 8192];
            loop {
                match reader.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(read) => {
                        if out.len() < max_bytes {
                            let take = read.min(max_bytes - out.len());
                            out.extend_from_slice(&chunk[..take]);
                            if take < read {
                                truncated = true;
                            }
                        } else {
                            truncated = true;
                        }
                    }
                    Err(_) => break,
                }
            }
            (out, truncated)
        })
    }

    let stdout_thread = child
        .stdout
        .take()
        .map(|reader| spawn_reader(reader, max_bytes));
    let stderr_thread = child
        .stderr
        .take()
        .map(|reader| spawn_reader(reader, 64 * 1024));
    let started = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if started.elapsed() > timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(AppError::new(
                        "FILE_USERS_SCAN_FAILED",
                        format!("{program} timed out"),
                    ));
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(err) => {
                return Err(AppError::new("FILE_USERS_SCAN_FAILED", err.to_string()));
            }
        }
    };
    let (stdout, stdout_truncated) = stdout_thread
        .and_then(|thread| thread.join().ok())
        .unwrap_or_default();
    let (stderr, _) = stderr_thread
        .and_then(|thread| thread.join().ok())
        .unwrap_or_default();
    Ok(CapturedCommand {
        success: status.success(),
        stdout,
        stderr,
        truncated: stdout_truncated,
    })
}

#[cfg(target_os = "macos")]
fn macos_start_tokens(pids: &[u32]) -> HashMap<u32, String> {
    let mut map = HashMap::new();
    if pids.is_empty() {
        return map;
    }
    let pid_list = pids
        .iter()
        .map(|pid| pid.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let args = vec![
        "-p".to_string(),
        pid_list,
        "-o".to_string(),
        "pid=,lstart=".to_string(),
    ];
    if let Ok(output) = run_command_capture(
        "/bin/ps",
        &args,
        std::time::Duration::from_secs(5),
        1024 * 1024,
    ) {
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            let mut parts = line.trim().splitn(2, char::is_whitespace);
            if let (Some(pid), Some(start)) = (parts.next(), parts.next()) {
                if let Ok(pid) = pid.parse::<u32>() {
                    map.insert(pid, start.trim().to_string());
                }
            }
        }
    }
    map
}

#[cfg(target_os = "macos")]
fn scan_macos(
    roots: &[TargetRoot],
    ctx: &mut ScanContext,
) -> AppResult<BTreeMap<u32, MutableProcess>> {
    ctx.checked_path_count = roots.len();
    if effective_uid() != 0 {
        ctx.warn("mayOmitOtherUsers");
    }
    // 全程序列出再自行比對：避免 +D 對大目錄遞迴走訪檔案系統，
    // 也能找到已刪除但仍開啟的檔案。輸出有上限與逾時保護。
    let args = vec!["-nP".to_string(), "-F0pcLufan".to_string()];
    let output = run_command_capture(
        "/usr/sbin/lsof",
        &args,
        std::time::Duration::from_secs(20),
        64 * 1024 * 1024,
    )?;
    if output.truncated {
        ctx.truncated = true;
        ctx.warn("resultTruncated");
    }
    if !output.stderr.is_empty() {
        ctx.warn("permissionLimited");
    }
    let parsed = parse_lsof_output(&output.stdout);
    if parsed.is_empty() && !output.success {
        return Err(AppError::new(
            "FILE_USERS_SCAN_FAILED",
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }

    let mut processes: BTreeMap<u32, MutableProcess> = BTreeMap::new();
    for lsof_process in parsed {
        let mut process = MutableProcess::new(lsof_process.pid);
        process.name = Some(lsof_process.command.clone());
        process.user = lsof_process.login_name.clone().or(lsof_process.uid.clone());
        process.executable_path = macos_executable_path(lsof_process.pid);
        if let Some(exe) = &process.executable_path {
            if let Some(name) = Path::new(exe).file_name() {
                process.name = Some(name.to_string_lossy().into_owned());
            }
        }
        for file in &lsof_process.files {
            let (file_path, deleted_suffix) = strip_deleted_suffix(&file.name);
            if !file_path.starts_with('/') {
                continue;
            }
            if !roots.iter().any(|root| {
                path_matches_str(
                    file_path,
                    &root.path.to_string_lossy(),
                    root.is_dir,
                    "macos",
                )
            }) {
                continue;
            }
            let deleted = deleted_suffix || file.fd == "DEL";
            let kind = if file.fd == "cwd" {
                "cwd"
            } else if process.executable_path.as_deref() == Some(file_path) {
                "executable"
            } else if file.fd == "txt" || file.fd == "mem" {
                "mappedFile"
            } else if file.file_type == "DIR" {
                "directory"
            } else {
                "openFile"
            };
            if process.add_hit(FileUserHit {
                path: Some(file_path.to_string()),
                access_mode: file.access_mode.clone(),
                kind: kind.to_string(),
                deleted,
            }) {
                ctx.truncated = true;
                ctx.warn("resultTruncated");
            }
        }
        if !process.hits.is_empty() {
            processes.insert(lsof_process.pid, process);
        }
    }

    let pids: Vec<u32> = processes.keys().copied().collect();
    let start_tokens = macos_start_tokens(&pids);
    for process in processes.values_mut() {
        process.start_token = start_tokens.get(&process.pid).cloned();
    }
    Ok(processes)
}

// ---------- Unix 結束程序 ----------

#[cfg(unix)]
fn terminate_unix(pid: u32, scanned: &FileUserProcess) -> AppResult<TerminateFileUserResult> {
    // 結束前最後核對身分，防 PID reuse
    #[cfg(target_os = "linux")]
    {
        if let Some(expected_start) = &scanned.start_token {
            if linux_start_token(pid).as_deref() != Some(expected_start.as_str()) {
                return Err(AppError::new(
                    "PROCESS_IDENTITY_CHANGED",
                    "process identity changed before termination",
                ));
            }
        }
        if let Some(expected_exe) = &scanned.executable_path {
            let actual = std::fs::read_link(format!("/proc/{pid}/exe"))
                .ok()
                .map(|path| path.to_string_lossy().into_owned());
            let actual = actual
                .as_deref()
                .map(|path| strip_deleted_suffix(path).0.to_string());
            if actual.as_deref() != Some(expected_exe.as_str()) {
                return Err(AppError::new(
                    "PROCESS_IDENTITY_CHANGED",
                    "process executable changed before termination",
                ));
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(expected_exe) = &scanned.executable_path {
            if macos_executable_path(pid).as_deref() != Some(expected_exe.as_str()) {
                return Err(AppError::new(
                    "PROCESS_IDENTITY_CHANGED",
                    "process executable changed before termination",
                ));
            }
        }
        if let Some(expected_start) = &scanned.start_token {
            let tokens = macos_start_tokens(&[pid]);
            if tokens.get(&pid).map(|value| value.as_str()) != Some(expected_start.as_str()) {
                return Err(AppError::new(
                    "PROCESS_IDENTITY_CHANGED",
                    "process identity changed before termination",
                ));
            }
        }
    }

    const SIGTERM: i32 = 15;
    let result = unsafe { kill(pid as i32, SIGTERM) };
    if result == 0 {
        return Ok(TerminateFileUserResult {
            pid,
            status: "signalSent".to_string(),
        });
    }
    let err = std::io::Error::last_os_error();
    match err.raw_os_error() {
        // ESRCH：程序已不存在
        Some(3) => Ok(TerminateFileUserResult {
            pid,
            status: "alreadyExited".to_string(),
        }),
        _ => Err(AppError::new("TERMINATE_FAILED", err.to_string())),
    }
}

// ---------- 掃描／結束入口 ----------

fn scan_blocking(paths: &[String]) -> AppResult<FileUsersResult> {
    let mut ctx = ScanContext::default();
    let roots = prepare_roots(paths, &mut ctx)?;
    #[cfg(windows)]
    let processes = scan_windows(&roots, &mut ctx);
    #[cfg(target_os = "linux")]
    let processes = scan_linux(&roots, &mut ctx);
    #[cfg(target_os = "macos")]
    let processes = scan_macos(&roots, &mut ctx)?;
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    let processes: BTreeMap<u32, MutableProcess> = {
        let _ = &roots;
        return Err(AppError::new(
            "UNSUPPORTED",
            "file user scan is not supported on this platform",
        ));
    };
    Ok(finalize_result(processes, ctx))
}

fn terminate_blocking(
    pid: u32,
    paths: &[String],
    expected_name: Option<String>,
    expected_executable_path: Option<String>,
    expected_start_token: Option<String>,
) -> AppResult<TerminateFileUserResult> {
    let platform = platform_name();
    if terminate_blocked_reason(pid, "", platform, std::process::id(), false).is_some() {
        return Err(AppError::new(
            "TERMINATE_BLOCKED",
            "refusing to terminate a protected process",
        ));
    }
    // 重掃確認該 PID 仍在使用目標，且身分未變（防 PID reuse）
    let result = scan_blocking(paths)?;
    let scanned = result
        .processes
        .iter()
        .find(|process| process.pid == pid)
        .ok_or_else(|| {
            AppError::new(
                "PROCESS_NO_LONGER_USING",
                "process is no longer using the selected paths",
            )
        })?;
    if !scanned.can_terminate {
        return Err(AppError::new(
            "TERMINATE_BLOCKED",
            "refusing to terminate a protected process",
        ));
    }
    if let Some(expected_start) = &expected_start_token {
        if scanned.start_token.as_deref() != Some(expected_start.as_str()) {
            return Err(AppError::new(
                "PROCESS_IDENTITY_CHANGED",
                "process identity changed before termination",
            ));
        }
    }
    if let Some(expected_exe) = &expected_executable_path {
        let matches = scanned.executable_path.as_deref().is_some_and(|actual| {
            path_key_str(actual, platform) == path_key_str(expected_exe, platform)
        });
        if !matches {
            return Err(AppError::new(
                "PROCESS_IDENTITY_CHANGED",
                "process executable changed before termination",
            ));
        }
    }
    if expected_start_token.is_none() && expected_executable_path.is_none() {
        if let Some(expected_name) = &expected_name {
            if normalize_process_name(&scanned.name) != normalize_process_name(expected_name) {
                return Err(AppError::new(
                    "PROCESS_IDENTITY_CHANGED",
                    "process name changed before termination",
                ));
            }
        }
    }

    #[cfg(windows)]
    {
        terminate_windows(pid, scanned)
    }
    #[cfg(unix)]
    {
        terminate_unix(pid, scanned)
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = scanned;
        Err(AppError::new(
            "UNSUPPORTED",
            "terminating processes is not supported on this platform",
        ))
    }
}

#[tauri::command]
pub async fn find_file_users(paths: Vec<String>) -> AppResult<FileUsersResult> {
    tauri::async_runtime::spawn_blocking(move || scan_blocking(&paths))
        .await
        .map_err(|err| AppError::new("TASK_ERROR", err.to_string()))?
}

#[tauri::command]
pub async fn terminate_file_user(
    pid: u32,
    paths: Vec<String>,
    expected_name: Option<String>,
    expected_executable_path: Option<String>,
    expected_start_token: Option<String>,
) -> AppResult<TerminateFileUserResult> {
    tauri::async_runtime::spawn_blocking(move || {
        terminate_blocking(
            pid,
            &paths,
            expected_name,
            expected_executable_path,
            expected_start_token,
        )
    })
    .await
    .map_err(|err| AppError::new("TASK_ERROR", err.to_string()))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_scheme_detection() {
        assert!(is_remote_scheme("sftp://user@host/path"));
        assert!(is_remote_scheme("smb://host/share"));
        assert!(is_remote_scheme("computer://"));
        assert!(!is_remote_scheme(r"C:\Users\ken\file.txt"));
        assert!(!is_remote_scheme("C://Users/ken/file.txt"));
        assert!(!is_remote_scheme("/home/ken/file.txt"));
        assert!(!is_remote_scheme(r"\\host\share\file.txt"));
    }

    #[test]
    fn path_matching_respects_boundaries() {
        // Unix：目錄 descendant 必須在路徑邊界上
        assert!(path_matches_str(
            "/tmp/foo/bar.txt",
            "/tmp/foo",
            true,
            "linux"
        ));
        assert!(path_matches_str("/tmp/foo", "/tmp/foo", true, "linux"));
        assert!(!path_matches_str("/tmp/foobar", "/tmp/foo", true, "linux"));
        assert!(!path_matches_str(
            "/tmp/foo/bar.txt",
            "/tmp/foo",
            false,
            "linux"
        ));
        // Linux 分大小寫，macOS 不分
        assert!(!path_matches_str("/tmp/Foo/bar", "/tmp/foo", true, "linux"));
        assert!(path_matches_str("/tmp/Foo/bar", "/tmp/foo", true, "macos"));
        // Windows：不分大小寫、分隔符正規化、磁碟根目錄
        assert!(path_matches_str(
            r"C:\Users\Ken\file.txt",
            r"c:\users\ken",
            true,
            "windows"
        ));
        assert!(path_matches_str(r"C:\file.txt", r"C:\", true, "windows"));
        assert!(!path_matches_str(
            r"C:\Users\Kenny\file.txt",
            r"C:\Users\Ken",
            true,
            "windows"
        ));
        assert!(path_matches_str(
            r"\\host\share\dir\file.txt",
            r"\\HOST\SHARE",
            true,
            "windows"
        ));
    }

    #[test]
    fn deleted_suffix_and_access_modes() {
        assert_eq!(
            strip_deleted_suffix("/tmp/a.txt (deleted)"),
            ("/tmp/a.txt", true)
        );
        assert_eq!(strip_deleted_suffix("/tmp/a.txt"), ("/tmp/a.txt", false));
        assert_eq!(access_mode_from_fd_flags(0o100000), Some("read"));
        assert_eq!(access_mode_from_fd_flags(0o100001), Some("write"));
        assert_eq!(access_mode_from_fd_flags(0o102001), Some("append"));
        assert_eq!(access_mode_from_fd_flags(0o100002), Some("readWrite"));
        assert_eq!(access_mode_from_lsof("r"), Some("read"));
        assert_eq!(access_mode_from_lsof("w"), Some("write"));
        assert_eq!(access_mode_from_lsof("u"), Some("readWrite"));
        assert_eq!(access_mode_from_lsof(" "), None);
    }

    #[test]
    fn proc_stat_start_time_parsing() {
        // comm 含空白與括號時仍能取到第 22 欄 starttime
        let stat = "1234 (my (weird) proc) S 1 1234 1234 0 -1 4194304 100 0 0 0 \
                    10 5 0 0 20 0 1 0 987654 1000000 100";
        assert_eq!(parse_proc_stat_start_time(stat).as_deref(), Some("987654"));
    }

    #[test]
    fn dangerous_pids_are_blocked() {
        assert_eq!(
            terminate_blocked_reason(0, "x", "linux", 999, false),
            Some("systemProcess")
        );
        assert_eq!(
            terminate_blocked_reason(1, "init", "linux", 999, false),
            Some("systemProcess")
        );
        assert_eq!(
            terminate_blocked_reason(4, "System", "windows", 999, false),
            Some("systemProcess")
        );
        assert_eq!(
            terminate_blocked_reason(999, "filemgra", "windows", 999, false),
            Some("self")
        );
        assert_eq!(
            terminate_blocked_reason(123, "lsass.exe", "windows", 999, false),
            Some("systemProcess")
        );
        assert_eq!(
            terminate_blocked_reason(123, "launchd", "macos", 999, false),
            Some("systemProcess")
        );
        assert_eq!(
            terminate_blocked_reason(123, "notepad.exe", "windows", 999, true),
            Some("criticalProcess")
        );
        assert_eq!(
            terminate_blocked_reason(123, "notepad.exe", "windows", 999, false),
            None
        );
        assert_eq!(
            terminate_blocked_reason(123, "sleep", "linux", 999, false),
            None
        );
    }

    #[test]
    fn lsof_parser_handles_nul_fields_and_spaces() {
        // -F0 格式：欄位以 NUL 結尾，集合之間有 NL；路徑含空白與換行
        let mut output = Vec::new();
        let fields = [
            "p4242",
            "cCode Helper",
            "Lken",
            "u501",
            "\nfcwd",
            "ar",
            "tDIR",
            "n/Users/ken/My Docs",
            "\nf12",
            "au",
            "tREG",
            "n/Users/ken/My Docs/a b.txt",
            "\nftxt",
            "ar",
            "tREG",
            "n/Applications/Code.app/Contents/MacOS/Code",
            "\np777",
            "csleep",
            "Lroot",
            "u0",
            "\nf3",
            "aw",
            "tREG",
            "n/tmp/line1\nline2.log",
            "\n",
        ];
        for field in fields {
            output.extend_from_slice(field.as_bytes());
            output.push(0);
        }
        let processes = parse_lsof_output(&output);
        assert_eq!(processes.len(), 2);
        assert_eq!(processes[0].pid, 4242);
        assert_eq!(processes[0].command, "Code Helper");
        assert_eq!(processes[0].login_name.as_deref(), Some("ken"));
        assert_eq!(processes[0].files.len(), 3);
        assert_eq!(processes[0].files[0].fd, "cwd");
        assert_eq!(processes[0].files[0].name, "/Users/ken/My Docs");
        assert_eq!(
            processes[0].files[1].access_mode.as_deref(),
            Some("readWrite")
        );
        assert_eq!(processes[1].pid, 777);
        assert_eq!(processes[1].files[0].name, "/tmp/line1\nline2.log");
        assert_eq!(processes[1].files[0].access_mode.as_deref(), Some("write"));
    }

    #[cfg(windows)]
    struct ChildGuard(std::process::Child);

    #[cfg(windows)]
    impl Drop for ChildGuard {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    #[cfg(windows)]
    fn wait_for_file(path: &Path) {
        for _ in 0..200 {
            if path.exists() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!("timed out waiting for {}", path.display());
    }

    /// Windows 整合測試：子程序以 FileShare.None 開檔 + 另一個子程序 cwd 在資料夾，
    /// 掃描資料夾應找到兩者；釋放後應查不到。只結束自己建立的測試程序。
    #[cfg(windows)]
    #[test]
    fn windows_scan_finds_locking_and_cwd_processes() {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let root = std::env::temp_dir().join(format!(
            "filemgra-file-users-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_millis()
        ));
        let folder = root.join("folder");
        std::fs::create_dir_all(&folder).unwrap();
        let locked = folder.join("locked.txt");
        std::fs::write(&locked, b"locked").unwrap();

        let holder_script = root.join("holder.ps1");
        std::fs::write(
            &holder_script,
            "param([string]$Path,[string]$Ready)\n\
             $stream=[IO.File]::Open($Path,[IO.FileMode]::Open,[IO.FileAccess]::ReadWrite,[IO.FileShare]::None)\n\
             [IO.File]::WriteAllText($Ready,\"$PID\")\n\
             Start-Sleep -Seconds 60\n",
        )
        .unwrap();
        let holder_ready = root.join("holder.ready");
        let holder = ChildGuard(
            std::process::Command::new("powershell.exe")
                .args([
                    "-NoProfile",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-File",
                    &holder_script.to_string_lossy(),
                    "-Path",
                    &locked.to_string_lossy(),
                    "-Ready",
                    &holder_ready.to_string_lossy(),
                ])
                .creation_flags(CREATE_NO_WINDOW)
                .spawn()
                .unwrap(),
        );
        let holder_pid = holder.0.id();
        wait_for_file(&holder_ready);

        let cwd_script = root.join("cwd.ps1");
        std::fs::write(
            &cwd_script,
            "param([string]$Ready)\n\
             [IO.File]::WriteAllText($Ready,\"$PID\")\n\
             Start-Sleep -Seconds 60\n",
        )
        .unwrap();
        let cwd_ready = root.join("cwd.ready");
        let cwd_child = ChildGuard(
            std::process::Command::new("powershell.exe")
                .args([
                    "-NoProfile",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-File",
                    &cwd_script.to_string_lossy(),
                    "-Ready",
                    &cwd_ready.to_string_lossy(),
                ])
                .current_dir(&folder)
                .creation_flags(CREATE_NO_WINDOW)
                .spawn()
                .unwrap(),
        );
        let cwd_pid = cwd_child.0.id();
        wait_for_file(&cwd_ready);

        let result = scan_blocking(&[folder.to_string_lossy().into_owned()]).unwrap();
        let holder_process = result
            .processes
            .iter()
            .find(|process| process.pid == holder_pid)
            .expect("holder process should be found");
        assert!(
            holder_process.hits.iter().any(|hit| {
                hit.path
                    .as_deref()
                    .is_some_and(|path| path_key_str(path, "windows") == path_key(&locked))
            }),
            "holder hits should include locked.txt: {:?}",
            holder_process.hits
        );
        assert!(holder_process.user.is_some(), "user should be resolved");
        assert!(
            holder_process.executable_path.is_some(),
            "executable path should be resolved"
        );
        assert!(holder_process.can_terminate);
        let cwd_process = result
            .processes
            .iter()
            .find(|process| process.pid == cwd_pid)
            .expect("cwd process should be found via directory query");
        assert!(
            cwd_process.hits.iter().any(|hit| hit.kind == "directory"),
            "cwd hits should include directory hit: {:?}",
            cwd_process.hits
        );

        drop(holder);
        drop(cwd_child);
        std::thread::sleep(std::time::Duration::from_millis(300));
        let after = scan_blocking(&[locked.to_string_lossy().into_owned()]).unwrap();
        assert!(
            after
                .processes
                .iter()
                .all(|process| process.pid != holder_pid),
            "released file should no longer report holder"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Linux 整合測試：子程序開啟檔案且 cwd 在資料夾，掃描應找到，
    /// terminate 應以 SIGTERM 結束該子程序。
    #[cfg(target_os = "linux")]
    #[test]
    fn linux_scan_and_terminate_child_process() {
        let root = std::env::temp_dir().join(format!(
            "filemgra-file-users-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_millis()
        ));
        let folder = root.join("folder");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("held.txt");
        std::fs::write(&file, b"held").unwrap();
        let ready = root.join("ready");
        let mut child = std::process::Command::new("sh")
            .arg("-c")
            .arg(format!(
                "exec 3<\"{}\"; echo ready > \"{}\"; exec sleep 60",
                file.display(),
                ready.display()
            ))
            .current_dir(&folder)
            .spawn()
            .unwrap();
        let child_pid = child.id();
        for _ in 0..200 {
            if ready.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(ready.exists(), "child should signal readiness");

        let result = scan_blocking(&[folder.to_string_lossy().into_owned()]).unwrap();
        let process = result
            .processes
            .iter()
            .find(|process| process.pid == child_pid)
            .expect("child process should be found");
        assert!(
            process
                .hits
                .iter()
                .any(|hit| hit.kind == "openFile" && hit.access_mode.as_deref() == Some("read")),
            "child hits should include openFile read: {:?}",
            process.hits
        );
        assert!(
            process.hits.iter().any(|hit| hit.kind == "cwd"),
            "child hits should include cwd: {:?}",
            process.hits
        );
        assert!(process.can_terminate);

        let terminated = terminate_blocking(
            child_pid,
            &[folder.to_string_lossy().into_owned()],
            Some(process.name.clone()),
            process.executable_path.clone(),
            process.start_token.clone(),
        )
        .unwrap();
        assert_eq!(terminated.status, "signalSent");
        let status = child.wait().unwrap();
        assert!(!status.success(), "child should exit via SIGTERM");
        let _ = std::fs::remove_dir_all(&root);
    }
}
