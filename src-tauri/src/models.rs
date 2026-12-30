use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DirEntryInfo {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub is_hidden: bool,
    pub size: u64,
    /// Unix epoch 毫秒
    pub modified: Option<u64>,
    pub extension: Option<String>,
}

/// 前端可指定列表需要哪些欄位，未勾選的欄位後端就不讀取（減少 stat 呼叫）
#[derive(Debug, Default, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ListFields {
    pub size: bool,
    pub modified: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DirListing {
    pub path: String,
    pub parent: Option<String>,
    pub entries: Vec<DirEntryInfo>,
    pub truncated: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemDirs {
    pub home: String,
    pub desktop: Option<String>,
    pub documents: Option<String>,
    pub downloads: Option<String>,
    pub pictures: Option<String>,
    pub music: Option<String>,
    pub videos: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveInfo {
    pub name: String,
    pub path: String,
    pub file_system: String,
    pub total_space: u64,
    pub available_space: u64,
    pub is_removable: bool,
    pub is_system: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskSpace {
    pub total: u64,
    pub available: u64,
    pub mount_point: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileInfo {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub is_hidden: bool,
    pub size: u64,
    pub created: Option<u64>,
    pub modified: Option<u64>,
    pub accessed: Option<u64>,
    pub readonly: bool,
    pub extension: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link_target: Option<String>,
}

#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DirStats {
    pub files: u64,
    pub folders: u64,
    pub size: u64,
    #[serde(default)]
    pub incomplete: bool,
}

/// 多選屬性的已知資訊（不含遞迴統計，先回傳讓 UI 立即顯示）
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PropertiesInfo {
    pub items: Vec<FileInfo>,
    pub selected_files: u64,
    pub selected_folders: u64,
    pub location: Option<String>,
    pub errors: Vec<Failure>,
}

/// 多選屬性的遞迴彙總。contained 不含選取的資料夾本身，
/// 但含選取的檔案與所有子孫；父子同時選取時子孫不重複計。
#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PropertiesStats {
    pub contained_files: u64,
    pub contained_folders: u64,
    pub total_size: u64,
    pub incomplete: bool,
    pub cancelled: bool,
    pub errors: Vec<Failure>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PropertiesProgress {
    pub op_id: String,
    pub processed_roots: u64,
    pub total_roots: u64,
    pub contained_files: u64,
    pub contained_folders: u64,
    pub total_size: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflictInfo {
    pub name: String,
    pub dest_path: String,
    pub is_dir: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    pub path: String,
    pub code: String,
    pub message: String,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpResult {
    pub succeeded: Vec<String>,
    pub destinations: Vec<String>,
    pub skipped: Vec<String>,
    pub failed: Vec<Failure>,
    pub cancelled: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpProgress {
    pub op_id: String,
    pub kind: String,
    pub current: u64,
    pub total: u64,
    pub current_file: String,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub done: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SearchOptions {
    pub include_hidden: bool,
    pub case_sensitive: bool,
    pub max_results: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchBatch {
    pub search_id: String,
    pub entries: Vec<DirEntryInfo>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchDone {
    pub search_id: String,
    pub total: usize,
    pub cancelled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewData {
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data_url: Option<String>,
    pub size: u64,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Launcher {
    pub id: String,
    pub name: String,
    /// editor / terminal / custom
    pub kind: String,
    pub program: String,
    pub args: Vec<String>,
    pub builtin: bool,
    pub available: bool,
    pub icon: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LauncherInput {
    pub id: Option<String>,
    pub name: String,
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub icon: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkLocation {
    pub id: String,
    pub name: String,
    /// smb / webdav / sftp
    pub kind: String,
    pub address: String,
    #[serde(default)]
    pub username: Option<String>,
    /// SFTP 驗證方式：password / key（舊資料為 None 時沿用密碼優先）
    #[serde(default)]
    pub auth_method: Option<String>,
    /// SFTP 自訂 SSH 私鑰路徑（留空時自動搜尋 ~/.ssh）
    #[serde(default)]
    pub key_path: Option<String>,
    /// 是否將 SFTP 密碼儲存於作業系統憑證管理員
    #[serde(default)]
    pub remember_password: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkLocationInput {
    pub id: Option<String>,
    pub name: String,
    pub kind: String,
    pub address: String,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub auth_method: Option<String>,
    #[serde(default)]
    pub key_path: Option<String>,
    #[serde(default)]
    pub remember_password: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DirChanged {
    pub path: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffLine {
    /// equal / add / del
    pub kind: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub a_line: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub b_line: Option<usize>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompareResult {
    pub same: bool,
    pub binary: bool,
    pub size_a: u64,
    pub size_b: u64,
    pub truncated: bool,
    pub lines: Vec<DiffLine>,
}

/// 系統剪貼簿中的檔案清單（用於與 Finder／檔案總管等互通）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardFiles {
    pub paths: Vec<String>,
    pub cut: bool,
}

/// 虛擬檔案剪貼簿（FileGroupDescriptorW/FileContents）中的單一項目
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardVirtualEntry {
    pub name: String,
    pub relative_path: String,
    pub is_dir: bool,
    pub size: Option<u64>,
}

/// 系統剪貼簿檔案內容檢查結果：paths = 本機路徑（CF_HDROP 等），
/// virtual = 虛擬檔案串流（RustDesk/AnyDesk/RDP），none = 無檔案資料。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardInspection {
    pub kind: String,
    pub paths: Vec<String>,
    pub cut: bool,
    pub entries: Vec<ClipboardVirtualEntry>,
    pub conflicts: Vec<ConflictInfo>,
    pub sequence: Option<u32>,
    pub total_bytes: u64,
    pub has_file_data: bool,
}

/// 寫入系統剪貼簿的結果；virtual_available 為 false 時遠端桌面工具可能無法貼上
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardWriteResult {
    pub entry_count: usize,
    pub virtual_available: bool,
    pub warning: Option<String>,
}


/// 「誰正在使用」掃描命中的單一檔案／目錄
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileUserHit {
    /// 命中的確切路徑；Restart Manager 只回報程序、無法對應確切檔案時為 None
    pub path: Option<String>,
    /// read / write / readWrite / append；平台無法提供時為 None
    pub access_mode: Option<String>,
    /// openFile / directory / cwd / executable / mappedFile / reported
    pub kind: String,
    /// 已刪除但仍被程序開啟（Unix）
    pub deleted: bool,
}

/// 正在使用目標檔案／目錄的程序
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileUserProcess {
    pub pid: u32,
    pub name: String,
    pub user: Option<String>,
    pub executable_path: Option<String>,
    /// 程序啟動身分 token（防 PID reuse），格式依平台而異
    pub start_token: Option<String>,
    pub hits: Vec<FileUserHit>,
    pub can_terminate: bool,
    /// self / systemProcess / criticalProcess
    pub terminate_blocked_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileUsersResult {
    /// windows / linux / macos
    pub platform: String,
    pub processes: Vec<FileUserProcess>,
    pub input_path_count: usize,
    pub checked_path_count: usize,
    pub truncated: bool,
    pub inaccessible_process_count: usize,
    /// 警告代碼，前端依代碼顯示在地化說明
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminateFileUserResult {
    pub pid: u32,
    /// terminated / signalSent / alreadyExited / stillRunning
    pub status: String,
}
