//! Wire protocol between the search daemon and its clients.
//!
//! Messages are UTF-8 JSON, one object per line (newline-delimited), exchanged
//! over a Windows named pipe.

use serde::{Deserialize, Serialize};

/// Named pipe used by the daemon. `Global\` is intentionally avoided so each
/// logged-in session talks to its own daemon instance; the UAC-elevated daemon
/// still runs inside the caller's logon session.
pub const DEFAULT_PIPE_NAME: &str = r"\\.\pipe\filemgr-searchd-v1";

pub const PROTOCOL_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Request {
    /// Liveness / readiness probe.
    Ping,
    /// Index status of every NTFS volume.
    Status,
    /// Run an indexed filename query.
    Search(SearchQuery),
    /// Ask the daemon to exit.
    Shutdown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MatchMode {
    /// Substring (or `*`/`?` wildcard) against the file name. Default.
    #[default]
    Name,
    /// Substring (or wildcard) against the full path.
    Path,
    /// Regular expression against the file name.
    Regex,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Any,
    File,
    Dir,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchQuery {
    pub query: String,
    pub mode: MatchMode,
    pub case_sensitive: bool,
    /// Restrict results to paths under this directory (e.g. `C:\Users\me`).
    pub path: Option<String>,
    /// Restrict results to one drive (`C`, `C:` or `C:\`).
    pub drive: Option<String>,
    pub kind: Kind,
    /// Include hidden/system entries.
    pub include_hidden: bool,
    /// 0 means the default (1000); capped at 50000.
    pub max_results: usize,
}

impl Default for SearchQuery {
    fn default() -> Self {
        Self {
            query: String::new(),
            mode: MatchMode::Name,
            case_sensitive: false,
            path: None,
            drive: None,
            kind: Kind::Any,
            include_hidden: false,
            max_results: 1000,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PongInfo {
    pub version: String,
    pub protocol: u32,
    pub pid: u32,
    pub ready: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VolumeStatus {
    pub drive: String,
    pub root: String,
    pub ready: bool,
    pub entries: usize,
    pub indexing: bool,
    pub error: Option<String>,
    pub journal_id: u64,
    pub last_usn: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StatusInfo {
    pub version: String,
    pub pid: u32,
    pub ready: bool,
    pub uptime_secs: u64,
    pub volumes: Vec<VolumeStatus>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchHit {
    pub path: String,
    pub name: String,
    pub is_dir: bool,
    pub attributes: u32,
    pub drive: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResponse {
    pub total: usize,
    pub returned: usize,
    pub truncated: bool,
    pub elapsed_ms: u64,
    pub results: Vec<SearchHit>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Response {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pong: Option<PongInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<StatusInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search: Option<SearchResponse>,
}

impl Response {
    pub fn ok() -> Self {
        Self {
            ok: true,
            error: None,
            pong: None,
            status: None,
            search: None,
        }
    }

    pub fn error(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            error: Some(message.into()),
            pong: None,
            status: None,
            search: None,
        }
    }

    pub fn with_pong(pong: PongInfo) -> Self {
        Self {
            pong: Some(pong),
            ..Self::ok()
        }
    }

    pub fn with_status(status: StatusInfo) -> Self {
        Self {
            status: Some(status),
            ..Self::ok()
        }
    }

    pub fn with_search(search: SearchResponse) -> Self {
        Self {
            search: Some(search),
            ..Self::ok()
        }
    }
}
