use crate::error::{AppError, AppResult};
use crate::models::{
    ConflictInfo, DirEntryInfo, DirListing, DirStats, FileInfo, ListFields, NetworkLocation,
    OpResult,
};
use russh::keys::{PrivateKeyWithHashAlg, load_secret_key};
use russh_sftp::client::SftpSession;
use russh_sftp::client::error::Error as SftpClientError;
use russh_sftp::protocol::{FileAttributes, OpenFlags, StatusCode};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const SFTP_PREFIX: &str = "sftp://";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Clone)]
struct SftpTarget {
    host: String,
    port: u16,
    username: String,
    password: Option<String>,
    /// password / key / None（舊版相容：密碼優先，失敗再試金鑰）
    auth_method: Option<String>,
    /// 自訂 SSH 私鑰路徑（留空自動搜尋 ~/.ssh）
    key_path: Option<String>,
}

const KEYRING_SERVICE: &str = "com.filemgra.sftp";

fn normalize_credential_key(authority: &str) -> AppResult<String> {
    let trimmed = authority.trim().trim_matches('/').to_lowercase();
    if trimmed.is_empty() {
        return Err(AppError::new("INVALID_INPUT", "SFTP authority is empty"));
    }
    // 移除預設埠 22，與前端快取鍵及後端 authority() 保持一致
    let normalized = if let Some(rest) = trimmed.strip_suffix(":22") {
        rest.to_string()
    } else {
        trimmed
    };
    Ok(normalized)
}

fn keyring_entry(authority: &str) -> AppResult<keyring::Entry> {
    let key = normalize_credential_key(authority)?;
    keyring::Entry::new(KEYRING_SERVICE, &key).map_err(|err| {
        AppError::new(
            "KEYRING_FAILED",
            format!("無法存取系統憑證管理員：{err}"),
        )
    })
}

/// 憑證管理員操作可能阻塞（尤其在 Linux 的 Secret Service/DBus 下），
/// 統一放到 blocking 執行緒池避免卡住 Tauri 主執行緒。
async fn run_keyring_task<T, F>(task: F) -> AppResult<T>
where
    T: Send + 'static,
    F: FnOnce() -> AppResult<T> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(task)
        .await
        .map_err(|err| AppError::new("TASK_ERROR", err.to_string()))?
}

#[tauri::command]
pub async fn sftp_save_password(authority: String, password: String) -> AppResult<()> {
    run_keyring_task(move || {
        let entry = keyring_entry(&authority)?;
        entry.set_password(&password).map_err(|err| {
            AppError::new(
                "KEYRING_FAILED",
                format!("無法將密碼存入系統憑證管理員：{err}"),
            )
        })
    })
    .await
}

#[tauri::command]
pub async fn sftp_load_password(authority: String) -> AppResult<Option<String>> {
    run_keyring_task(move || {
        let entry = keyring_entry(&authority)?;
        match entry.get_password() {
            Ok(password) => Ok(Some(password)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(AppError::new(
                "KEYRING_FAILED",
                format!("無法從系統憑證管理員讀取密碼：{err}"),
            )),
        }
    })
    .await
}

#[tauri::command]
pub async fn sftp_delete_password(authority: String) -> AppResult<()> {
    run_keyring_task(move || {
        let entry = keyring_entry(&authority)?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(AppError::new(
                "KEYRING_FAILED",
                format!("無法從系統憑證管理員刪除密碼：{err}"),
            )),
        }
    })
    .await
}

struct SftpConn {
    /// SFTP 子系統工作階段；若伺服器未啟用 SFTP 子系統（例如 Synology DSM 未勾選
    /// SFTP 服務），會退回純 SSH 的 Shell/SCP 模式（此欄位為 None）。
    sftp: Option<SftpSession>,
    handle: russh::client::Handle<SftpHandler>,
}

impl SftpConn {
    fn is_scp(&self) -> bool {
        self.sftp.is_none()
    }

    fn sftp_ref(&self) -> &SftpSession {
        self.sftp.as_ref().expect("sftp session")
    }

    async fn shell_exec(&self, command: &str) -> AppResult<ShellOutput> {
        let mut channel = self
            .handle
            .channel_open_session()
            .await
            .map_err(map_russh_error)?;
        channel
            .exec(true, command.as_bytes().to_vec())
            .await
            .map_err(map_russh_error)?;
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let mut exit_status = None;
        let mut rejected = false;
        loop {
            match channel.wait().await {
                Some(russh::ChannelMsg::Data { data }) => stdout.extend_from_slice(&data),
                Some(russh::ChannelMsg::ExtendedData { data, ext }) => {
                    if ext == 1 {
                        stderr.extend_from_slice(&data);
                    }
                }
                Some(russh::ChannelMsg::ExitStatus { exit_status: code }) => {
                    exit_status = Some(code);
                }
                Some(russh::ChannelMsg::Failure) => rejected = true,
                Some(russh::ChannelMsg::Close) | None => break,
                _ => {}
            }
        }
        if rejected && exit_status.is_none() && stderr.is_empty() {
            return Err(AppError::new(
                "NOT_SUPPORTED",
                "SSH 伺服器拒絕執行遠端指令，且未啟用 SFTP 子系統",
            ));
        }
        Ok(ShellOutput {
            stdout,
            stderr,
            status: exit_status,
        })
    }

    async fn shell_kind(&self, remote: &str) -> AppResult<ShellKind> {
        let cmd = format!(
            "p={}; if [ -L \"$p\" ]; then printf l; elif [ -d \"$p\" ]; then printf d; elif [ -e \"$p\" ]; then printf f; else printf n; fi",
            sh_quote(remote)
        );
        let out = self.shell_exec(&cmd).await?;
        let stdout = out.into_ok()?;
        Ok(match stdout.first().copied() {
            Some(b'd') => ShellKind::Dir,
            Some(b'l') => ShellKind::Symlink,
            Some(b'f') => ShellKind::File,
            _ => ShellKind::Missing,
        })
    }

    async fn shell_exists(&self, remote: &str) -> AppResult<bool> {
        Ok(self.shell_kind(remote).await? != ShellKind::Missing)
    }

    async fn shell_stat(&self, remote: &str) -> AppResult<Option<ShellStat>> {
        let script = SHELL_STAT_SCRIPT.replace("__PATH__", &sh_quote(remote));
        let out = self.shell_exec(&script).await?;
        match out.status {
            Some(44) => return Ok(None),
            Some(13) => {
                return Err(AppError::new(
                    "PERMISSION_DENIED",
                    format!("沒有權限存取遠端路徑：{remote}"),
                ));
            }
            Some(0) => {}
            None if !out.stdout.is_empty() => {}
            _ => return Err(shell_error(&out.stderr, out.status)),
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let mut lines = text.splitn(3, '\n');
        let is_symlink = lines.next().unwrap_or("").trim() == "1";
        let link_target = lines.next().unwrap_or("").trim_end_matches('\r').to_string();
        let info = lines.next().unwrap_or("").trim();
        let mut parts = info.split('|');
        let kind = parts.next().unwrap_or("");
        let size = parts.next().and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(0);
        let mtime = parts.next().and_then(|v| v.trim().parse::<i64>().ok());
        let atime = parts.next().and_then(|v| v.trim().parse::<i64>().ok());
        let mode_octal = parts.next().map(|v| v.trim().to_string());
        let mode_val = mode_octal
            .as_deref()
            .and_then(|m| u32::from_str_radix(m, 8).ok());
        Ok(Some(ShellStat {
            is_dir: kind == "directory",
            is_symlink,
            size,
            modified_ms: mtime.map(|s| s.max(0) as u64 * 1000),
            accessed_ms: atime.map(|s| s.max(0) as u64 * 1000),
            readonly: mode_val.map(|m| m & 0o222 == 0).unwrap_or(false),
            mode: mode_val.map(|m| format!("{:o}", m & 0o7777)),
            link_target: if is_symlink && !link_target.is_empty() {
                Some(link_target)
            } else {
                None
            },
        }))
    }

    async fn shell_download_to<F>(&self, remote: &str, cancel: &AtomicBool, mut sink: F) -> AppResult<u64>
    where
        F: FnMut(&[u8]) -> AppResult<()>,
    {
        let command = format!("cat -- {}", sh_quote(remote));
        let mut channel = self
            .handle
            .channel_open_session()
            .await
            .map_err(map_russh_error)?;
        channel
            .exec(true, command.into_bytes())
            .await
            .map_err(map_russh_error)?;
        let mut stderr = Vec::new();
        let mut exit_status = None;
        let mut rejected = false;
        let mut total = 0u64;
        let mut cancelled = false;
        let mut sink_err: Option<AppError> = None;
        loop {
            match channel.wait().await {
                Some(russh::ChannelMsg::Data { data }) => {
                    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                        cancelled = true;
                        let _ = channel.close().await;
                        break;
                    }
                    if let Err(err) = sink(&data) {
                        sink_err = Some(err);
                        let _ = channel.close().await;
                        break;
                    }
                    total += data.len() as u64;
                }
                Some(russh::ChannelMsg::ExtendedData { data, ext }) => {
                    if ext == 1 {
                        stderr.extend_from_slice(&data);
                    }
                }
                Some(russh::ChannelMsg::ExitStatus { exit_status: code }) => {
                    exit_status = Some(code);
                }
                Some(russh::ChannelMsg::Failure) => rejected = true,
                Some(russh::ChannelMsg::Close) | None => break,
                _ => {}
            }
        }
        if cancelled {
            return Err(AppError::new("CANCELLED", "cancelled"));
        }
        if let Some(err) = sink_err {
            return Err(err);
        }
        if rejected && exit_status.is_none() && stderr.is_empty() {
            return Err(AppError::new(
                "NOT_SUPPORTED",
                "SSH 伺服器拒絕執行遠端指令，且未啟用 SFTP 子系統",
            ));
        }
        match exit_status {
            Some(0) => {}
            None if stderr.is_empty() => {}
            _ => return Err(shell_error(&stderr, exit_status)),
        }
        Ok(total)
    }

    async fn shell_upload_from(
        &self,
        remote: &str,
        cancel: &AtomicBool,
        local_path: &std::path::Path,
    ) -> AppResult<u64> {
        use std::io::Read;
        let mut local = std::fs::File::open(local_path)
            .map_err(|err| AppError::from_io(&err, Some(local_path)))?;
        let command = format!("cat > {}", sh_quote(remote));
        let mut channel = self
            .handle
            .channel_open_session()
            .await
            .map_err(map_russh_error)?;
        channel
            .exec(true, command.into_bytes())
            .await
            .map_err(map_russh_error)?;
        let mut stderr = Vec::new();
        // 等待 exec 請求的回應（Success），避免在伺服器拒絕時繼續送資料。
        loop {
            match channel.wait().await {
                Some(russh::ChannelMsg::Success) => break,
                Some(russh::ChannelMsg::Failure) => {
                    return Err(AppError::new(
                        "NOT_SUPPORTED",
                        "SSH 伺服器拒絕執行遠端指令，且未啟用 SFTP 子系統",
                    ));
                }
                Some(russh::ChannelMsg::ExtendedData { data, ext }) => {
                    if ext == 1 {
                        stderr.extend_from_slice(&data);
                    }
                }
                Some(russh::ChannelMsg::Close) | None => {
                    return Err(shell_error(&stderr, None));
                }
                _ => {}
            }
        }
        let mut writer = channel.make_writer();
        let mut buf = vec![0u8; 64 * 1024];
        let mut total = 0u64;
        let mut upload_err: Option<AppError> = None;
        loop {
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                upload_err = Some(AppError::new("CANCELLED", "cancelled"));
                break;
            }
            let n = match local.read(&mut buf) {
                Ok(n) => n,
                Err(err) => {
                    upload_err = Some(AppError::from_io(&err, Some(local_path)));
                    break;
                }
            };
            if n == 0 {
                break;
            }
            if let Err(err) = writer.write_all(&buf[..n]).await {
                upload_err = Some(map_io_error(err));
                break;
            }
            total += n as u64;
        }
        if upload_err.is_none() {
            if let Err(err) = writer.shutdown().await {
                upload_err = Some(map_io_error(err));
            }
        }
        drop(writer);
        if let Some(err) = upload_err {
            let _ = channel.close().await;
            return Err(err);
        }
        let mut exit_status = None;
        loop {
            match channel.wait().await {
                Some(russh::ChannelMsg::ExitStatus { exit_status: code }) => {
                    exit_status = Some(code);
                }
                Some(russh::ChannelMsg::ExtendedData { data, ext }) => {
                    if ext == 1 {
                        stderr.extend_from_slice(&data);
                    }
                }
                Some(russh::ChannelMsg::Close) | None => break,
                _ => {}
            }
        }
        match exit_status {
            Some(0) => {}
            None if stderr.is_empty() => {}
            _ => return Err(shell_error(&stderr, exit_status)),
        }
        Ok(total)
    }

    async fn shell_remove(&self, remote: &str) -> AppResult<()> {
        if remote == "/" {
            return Err(AppError::new("INVALID_INPUT", "cannot remove remote root"));
        }
        if !self.shell_exists(remote).await? {
            return Err(AppError::new("NOT_FOUND", format!("遠端路徑不存在：{remote}")));
        }
        let out = self
            .shell_exec(&format!("rm -rf -- {}", sh_quote(remote)))
            .await?;
        out.into_ok().map(|_| ())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ShellKind {
    Dir,
    Symlink,
    File,
    Missing,
}

struct ShellOutput {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    status: Option<u32>,
}

impl ShellOutput {
    fn into_ok(self) -> AppResult<Vec<u8>> {
        match self.status {
            Some(0) => Ok(self.stdout),
            None if self.stderr.is_empty() => Ok(self.stdout),
            _ => Err(shell_error(&self.stderr, self.status)),
        }
    }
}

struct ShellStat {
    is_dir: bool,
    is_symlink: bool,
    size: u64,
    modified_ms: Option<u64>,
    accessed_ms: Option<u64>,
    readonly: bool,
    mode: Option<String>,
    link_target: Option<String>,
}

fn sh_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn shell_error(stderr: &[u8], status: Option<u32>) -> AppError {
    let msg = String::from_utf8_lossy(stderr).trim().to_string();
    let lower = msg.to_lowercase();
    let code = if lower.contains("no such file")
        || lower.contains("not found")
        || lower.contains("cannot stat")
        || lower.contains("cannot access")
    {
        "NOT_FOUND"
    } else if lower.contains("permission denied") || lower.contains("operation not permitted") {
        "PERMISSION_DENIED"
    } else if lower.contains("file exists") {
        "ALREADY_EXISTS"
    } else if lower.contains("not a directory") || lower.contains("is a directory") {
        "INVALID_INPUT"
    } else {
        "IO_ERROR"
    };
    let message = if msg.is_empty() {
        format!("遠端指令失敗（代碼 {}）", status.unwrap_or(1))
    } else {
        msg
    };
    AppError::new(code, message)
}

fn shell_script_error(out: &ShellOutput) -> AppError {
    match out.status {
        Some(44) => AppError::new("NOT_FOUND", "遠端路徑不存在"),
        Some(20) => AppError::new("INVALID_INPUT", "遠端路徑不是目錄"),
        Some(13) => AppError::new("PERMISSION_DENIED", "沒有權限存取遠端路徑"),
        _ => shell_error(&out.stderr, out.status),
    }
}

const SHELL_STAT_SCRIPT: &str = r#"p=__PATH__
if [ ! -e "$p" ] && [ ! -L "$p" ]; then exit 44; fi
islink=0
if [ -L "$p" ]; then islink=1; fi
target=$(readlink -- "$p" 2>/dev/null || :)
if info=$(stat -L -c '%F|%s|%Y|%X|%a' -- "$p" 2>/dev/null); then
  :
elif info=$(stat -c '%F|%s|%Y|%X|%a' -- "$p" 2>/dev/null); then
  :
else
  exit 13
fi
printf '%s\n%s\n%s\n' "$islink" "$target" "$info"
"#;

const SHELL_LIST_DIR_SCRIPT: &str = r#"dir=__PATH__
if [ ! -d "$dir" ]; then
  if [ -L "$dir" ] || [ -e "$dir" ]; then exit 20; else exit 44; fi
fi
if [ ! -r "$dir" ] || [ ! -x "$dir" ]; then exit 13; fi
LC_ALL=C find "$dir" -mindepth 1 -maxdepth 1 -printf '%p\0%f\0%y\0%s\0%T@\0' | while IFS= read -r -d '' p && IFS= read -r -d '' name && IFS= read -r -d '' y && IFS= read -r -d '' sz && IFS= read -r -d '' mt; do
  isdir=0
  islink=0
  if [ "$y" = "d" ]; then
    isdir=1
  elif [ "$y" = "l" ]; then
    islink=1
    if [ -d "$p" ]; then
      isdir=1
      s=$(stat -L -c '%s|%Y' -- "$p" 2>/dev/null) && { sz=${s%%|*}; mt=${s#*|}; }
    fi
  fi
  mt=${mt%%.*}
  printf '%s\0%s\0%s\0%s\0%s\0' "$name" "$isdir" "$islink" "$sz" "$mt"
done
"#;

const SHELL_LIST_ENTRIES_SCRIPT: &str = r#"dir=__PATH__
if [ ! -d "$dir" ]; then
  if [ -L "$dir" ] || [ -e "$dir" ]; then exit 20; else exit 44; fi
fi
if [ ! -r "$dir" ] || [ ! -x "$dir" ]; then exit 13; fi
LC_ALL=C find "$dir" -mindepth 1 -maxdepth 1 -printf '%f\0%y\0'
"#;

const SHELL_DIR_STATS_SCRIPT: &str = r#"p=__PATH__
if [ ! -d "$p" ]; then exit 20; fi
LC_ALL=C find "$p" -mindepth 1 -printf '%y\0%s\0' 2>/dev/null || true
"#;

struct SftpHandler;

impl russh::client::Handler for SftpHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        _server_public_key: &russh::keys::PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        // 與一般桌面 SFTP 工具相同：首次連線信任伺服器金鑰（不阻斷區網 NAS 使用）
        Ok(true)
    }
}

type SharedConn = Arc<tokio::sync::Mutex<SftpConn>>;

fn targets() -> &'static Mutex<HashMap<String, SftpTarget>> {
    static TARGETS: OnceLock<Mutex<HashMap<String, SftpTarget>>> = OnceLock::new();
    TARGETS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn conns() -> &'static tokio::sync::Mutex<HashMap<String, SharedConn>> {
    static CONNS: OnceLock<tokio::sync::Mutex<HashMap<String, SharedConn>>> = OnceLock::new();
    CONNS.get_or_init(|| tokio::sync::Mutex::new(HashMap::new()))
}

pub fn is_sftp_path(path: &str) -> bool {
    path.trim_start()
        .to_ascii_lowercase()
        .starts_with(SFTP_PREFIX)
}

struct AddressParts {
    host: String,
    port: u16,
    username: String,
    remote: String,
}

impl AddressParts {
    fn authority(&self) -> String {
        let mut out = String::new();
        if !self.username.is_empty() {
            out.push_str(&self.username);
            out.push('@');
        }
        if self.host.contains(':') {
            out.push('[');
            out.push_str(&self.host);
            out.push(']');
        } else {
            out.push_str(&self.host);
        }
        if self.port != 22 {
            out.push(':');
            out.push_str(&self.port.to_string());
        }
        out
    }
}

fn normalize_remote(input: &str) -> String {
    let replaced = input.replace('\\', "/");
    let mut stack: Vec<&str> = Vec::new();
    for seg in replaced.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                stack.pop();
            }
            other => stack.push(other),
        }
    }
    if stack.is_empty() {
        "/".to_string()
    } else {
        format!("/{}", stack.join("/"))
    }
}

fn join_remote(dir: &str, name: &str) -> String {
    let dir = dir.trim_end_matches('/');
    if dir.is_empty() {
        format!("/{name}")
    } else {
        format!("{dir}/{name}")
    }
}

fn parent_remote(path: &str) -> Option<String> {
    if path == "/" {
        return None;
    }
    let trimmed = path.trim_end_matches('/');
    match trimmed.rfind('/') {
        Some(0) | None => Some("/".to_string()),
        Some(index) => Some(trimmed[..index].to_string()),
    }
}

fn file_name_remote(path: &str) -> Option<String> {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() || trimmed == "/" {
        return None;
    }
    trimmed.rsplit('/').next().map(str::to_string)
}

fn pseudo_path(authority: &str, remote: &str) -> String {
    if remote == "/" {
        format!("sftp://{authority}/")
    } else {
        format!("sftp://{authority}{remote}")
    }
}

fn parse_address(address: &str, form_username: Option<&str>) -> AppResult<AddressParts> {
    let trimmed = address.trim();
    if trimmed.is_empty() {
        return Err(AppError::new("INVALID_INPUT", "address is empty"));
    }
    let lower = trimmed.to_ascii_lowercase();
    let rest = if lower.starts_with("sftp://") {
        &trimmed[7..]
    } else if lower.starts_with("scp://") || lower.starts_with("ssh://") {
        &trimmed[6..]
    } else {
        trimmed
    };
    let rest = rest.replace('\\', "/");
    let rest = rest.trim_start_matches('/');

    let (authority_raw, mut path) = match rest.find('/') {
        Some(index) => (&rest[..index], rest[index + 1..].to_string()),
        None => (rest, String::new()),
    };

    // 支援 scp 風格 `user@host:/path`
    let mut authority = authority_raw.to_string();
    if let Some(stripped) = authority.strip_suffix(':') {
        authority = stripped.to_string();
        path = if path.starts_with('/') {
            path
        } else {
            format!("/{path}")
        };
    }
    if authority.is_empty() {
        return Err(AppError::new("INVALID_INPUT", "invalid sftp address"));
    }

    let (user_from_addr, host_port) = match authority.rsplit_once('@') {
        Some((user, host)) => (
            if user.trim().is_empty() {
                None
            } else {
                Some(user.trim().to_string())
            },
            host.to_string(),
        ),
        None => (None, authority),
    };

    let (host, port) = if host_port.starts_with('[') {
        let end = host_port
            .find(']')
            .ok_or_else(|| AppError::new("INVALID_INPUT", "invalid ipv6 sftp address"))?;
        let host = host_port[1..end].to_string();
        let suffix = &host_port[end + 1..];
        let port = if suffix.is_empty() {
            22u16
        } else if let Some(p) = suffix.strip_prefix(':') {
            p.parse::<u16>()
                .map_err(|_| AppError::new("INVALID_INPUT", "invalid sftp port"))?
        } else {
            return Err(AppError::new("INVALID_INPUT", "invalid sftp address"));
        };
        (host, port)
    } else if host_port.matches(':').count() == 1 {
        let (host, p) = host_port.split_once(':').unwrap_or((&host_port, ""));
        let port = if p.is_empty() {
            22u16
        } else {
            p.parse::<u16>()
                .map_err(|_| AppError::new("INVALID_INPUT", "invalid sftp port"))?
        };
        (host.to_string(), port)
    } else {
        (host_port, 22u16)
    };
    if host.trim().is_empty() {
        return Err(AppError::new("INVALID_INPUT", "invalid sftp host"));
    }
    if port == 0 {
        return Err(AppError::new("INVALID_INPUT", "invalid sftp port"));
    }

    let username = user_from_addr
        .or_else(|| {
            form_username
                .map(str::trim)
                .filter(|u| !u.is_empty())
                .map(str::to_string)
        })
        .or_else(|| {
            std::env::var("USERNAME")
                .or_else(|_| std::env::var("USER"))
                .ok()
                .filter(|u| !u.trim().is_empty())
        })
        .unwrap_or_default();

    let remote = normalize_remote(&path);
    Ok(AddressParts {
        host: host.trim().to_string(),
        port,
        username,
        remote,
    })
}

fn parse_location(location: &NetworkLocation) -> AppResult<AddressParts> {
    parse_address(&location.address, location.username.as_deref())
}

fn key_for_location(location: &NetworkLocation) -> Option<String> {
    if location.kind.trim().eq_ignore_ascii_case("sftp") {
        parse_location(location)
            .ok()
            .map(|parts| parts.authority().to_lowercase())
    } else {
        None
    }
}

struct ParsedPath {
    key: String,
    authority: String,
    remote: String,
}

fn parse_path(path: &str) -> AppResult<ParsedPath> {
    let trimmed = path.trim();
    let lower = trimmed.to_ascii_lowercase();
    if !lower.starts_with(SFTP_PREFIX) {
        return Err(AppError::new("INVALID_INPUT", "not a sftp path"));
    }
    let rest = &trimmed[SFTP_PREFIX.len()..];
    let (authority, remote_raw) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index + 1..]),
        None => (rest, ""),
    };
    if authority.is_empty() {
        return Err(AppError::new("INVALID_INPUT", "invalid sftp path"));
    }
    Ok(ParsedPath {
        key: authority.to_ascii_lowercase(),
        authority: authority.to_string(),
        remote: normalize_remote(remote_raw),
    })
}

fn path_file_name(path: &str) -> Option<String> {
    if is_sftp_path(path) {
        parse_path(path).ok().and_then(|p| file_name_remote(&p.remote))
    } else {
        std::path::Path::new(path)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
    }
}

fn map_sftp_error(err: SftpClientError) -> AppError {
    let code = match &err {
        SftpClientError::Status(status) => match status.status_code {
            StatusCode::NoSuchFile => "NOT_FOUND",
            StatusCode::PermissionDenied => "PERMISSION_DENIED",
            StatusCode::OpUnsupported => "NOT_SUPPORTED",
            StatusCode::ConnectionLost | StatusCode::NoConnection => "NETWORK_OFFLINE",
            _ => "IO_ERROR",
        },
        SftpClientError::Timeout | SftpClientError::IO(_) => "NETWORK_OFFLINE",
        SftpClientError::Limited(_) => "LIMIT_EXCEEDED",
        _ => "IO_ERROR",
    };
    AppError::new(code, err.to_string())
}

fn map_io_error(err: std::io::Error) -> AppError {
    map_sftp_error(SftpClientError::from(err))
}

fn map_russh_error(err: russh::Error) -> AppError {
    AppError::new("MOUNT_FAILED", format!("SSH 錯誤：{err}"))
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

fn expand_key_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim().trim_matches('"');
    if let Some(rest) = trimmed.strip_prefix("~/").or_else(|| trimmed.strip_prefix("~\\")) {
        if let Some(home) = home_dir() {
            return home.join(rest);
        }
    }
    if trimmed == "~"
        && let Some(home) = home_dir()
    {
        return home;
    }
    PathBuf::from(trimmed)
}

fn candidate_keys(target: &SftpTarget) -> Vec<PathBuf> {
    if let Some(custom) = target.key_path.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
        let path = expand_key_path(custom);
        if path.is_file() {
            return vec![path];
        }
        return Vec::new();
    }
    let mut keys: Vec<PathBuf> = Vec::new();
    if let Some(home) = home_dir() {
        let ssh = home.join(".ssh");
        // 優先使用使用者明確指定於 ~/.ssh/config 的金鑰與常見預設金鑰
        for name in [
            "id_ed25519",
            "id_ecdsa",
            "id_rsa",
            "id_ed25519_dsm",
            "id_rsa_dsm",
        ] {
            let candidate = ssh.join(name);
            if candidate.is_file() {
                keys.push(candidate);
            }
        }
    }
    keys
}

async fn connect(target: &SftpTarget) -> AppResult<SftpConn> {
    let config = Arc::new(russh::client::Config {
        nodelay: true,
        ..Default::default()
    });
    let connect_fut = russh::client::connect(
        config,
        (target.host.as_str(), target.port),
        SftpHandler,
    );
    let mut handle = tokio::time::timeout(CONNECT_TIMEOUT, connect_fut)
        .await
        .map_err(|_| {
            AppError::new(
                "NETWORK_OFFLINE",
                format!("連線到 {}:{} 逾時", target.host, target.port),
            )
        })?
        .map_err(map_russh_error)?;

    if target.username.trim().is_empty() {
        return Err(AppError::new("INVALID_INPUT", "SFTP 需要使用者名稱"));
    }
    let username = target.username.clone();
    let method = target
        .auth_method
        .as_deref()
        .map(|m| m.trim().to_ascii_lowercase());
    let key_only = method.as_deref() == Some("key");
    let password_only = method.as_deref() == Some("password");
    let mut authed = false;
    let mut password_failed = false;

    if !key_only {
        if let Some(password) = target.password.as_deref().filter(|p| !p.is_empty()) {
            match handle.authenticate_password(&username, password).await {
                Ok(result) if result.success() => authed = true,
                Ok(_) => password_failed = true,
                Err(_) => password_failed = true,
            }
        } else if password_only {
            return Err(AppError::new("AUTH_REQUIRED", "請輸入 SFTP 密碼"));
        }
        if password_only && !authed {
            return Err(AppError::new("AUTH_FAILED", "SFTP 使用者名稱或密碼錯誤"));
        }
    }

    if !authed && !password_only {
        let rsa_hash = handle
            .best_supported_rsa_hash()
            .await
            .ok()
            .flatten()
            .flatten();
        let keys = candidate_keys(target);
        let mut key_load_failed = false;
        if key_only && keys.is_empty() {
            let message = if target
                .key_path
                .as_deref()
                .map(str::trim)
                .is_some_and(|p| !p.is_empty())
            {
                "找不到指定的 SSH 私鑰檔案，請確認路徑是否正確"
            } else {
                "找不到可用的 SSH 私鑰（~/.ssh 中沒有常見金鑰），請改用密碼或指定金鑰路徑"
            };
            return Err(AppError::new("AUTH_REQUIRED", message));
        }
        for key_path in keys {
            let Ok(key) = load_secret_key(&key_path, None) else {
                key_load_failed = true;
                continue;
            };
            let key = PrivateKeyWithHashAlg::new(Arc::new(key), rsa_hash);
            match handle.authenticate_publickey(username.clone(), key).await {
                Ok(result) if result.success() => {
                    authed = true;
                    break;
                }
                _ => {}
            }
        }
        if key_only && !authed {
            let message = if key_load_failed {
                "無法讀取 SSH 私鑰（可能受密碼保護或格式不支援），請改用密碼或更換金鑰"
            } else {
                "SSH 金鑰驗證失敗，請確認伺服器是否已加入對應的公鑰"
            };
            return Err(AppError::new("AUTH_FAILED", message));
        }
    }

    if !authed {
        let (code, message) = if password_failed {
            ("AUTH_FAILED", "SFTP 使用者名稱或密碼錯誤")
        } else {
            (
                "AUTH_REQUIRED",
                "SFTP 需要密碼或可用的 SSH 金鑰才能登入",
            )
        };
        return Err(AppError::new(code, message));
    }

    let mut channel = handle
        .channel_open_session()
        .await
        .map_err(map_russh_error)?;
    channel
        .request_subsystem(true, "sftp")
        .await
        .map_err(map_russh_error)?;
    // russh 的 request_subsystem 只送出請求，不會等待伺服器回應；
    // 必須先確認子系統成功開啟，否則後續 SftpSession 初始化只會卡到逾時。
    // 伺服器可能先送出 WindowAdjusted 等通道訊息再送 Success，因此要迴圈等到 Success／Failure／關閉。
    let subsystem_ok = tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            match channel.wait().await {
                Some(russh::ChannelMsg::Success) => return true,
                Some(russh::ChannelMsg::Failure)
                | Some(russh::ChannelMsg::Close)
                | Some(russh::ChannelMsg::Eof)
                | None => return false,
                Some(_) => continue,
            }
        }
    })
    .await
    .unwrap_or(false);
    if !subsystem_ok {
        // 伺服器未啟用 SFTP 子系統（例如 Synology DSM 未勾選 SFTP 服務）時，
        // 自動退回 SSH Shell / SCP 模式（透過 exec 通道執行指令與傳輸檔案），
        // 與 WinSCP 使用 SCP 協定的相容性相同。
        let _ = channel.close().await;
        return Ok(SftpConn {
            sftp: None,
            handle,
        });
    }
    let sftp_config = russh_sftp::client::Config {
        request_timeout_secs: 10,
        ..Default::default()
    };
    let sftp = tokio::time::timeout(
        Duration::from_secs(12),
        SftpSession::new_with_config(channel.into_stream(), sftp_config),
    )
    .await
    .map_err(|_| AppError::new("NETWORK_OFFLINE", "SFTP 初始化逾時"))?
    .map_err(map_sftp_error)?;

    Ok(SftpConn {
        sftp: Some(sftp),
        handle,
    })
}

async fn conn_for(key: &str) -> AppResult<SharedConn> {
    if let Some(conn) = conns().lock().await.get(key).cloned() {
        return Ok(conn);
    }
    let target = match targets().lock().unwrap().get(key).cloned() {
        Some(target) => target,
        None => {
            // 直接輸入 sftp://user@host[:port]/path 時，尚未儲存成網路位置，
            // 依 authority 自動建立預設目標（使用預設金鑰或後續提示密碼）。
            let parts = parse_address(&format!("sftp://{key}/"), None)?;
            let target = SftpTarget {
                host: parts.host,
                port: parts.port,
                username: parts.username,
                password: None,
                auth_method: None,
                key_path: None,
            };
            targets()
                .lock()
                .unwrap()
                .insert(key.to_string(), target.clone());
            target
        }
    };
    let conn = connect(&target).await?;
    let shared = Arc::new(tokio::sync::Mutex::new(conn));
    conns()
        .lock()
        .await
        .insert(key.to_string(), shared.clone());
    Ok(shared)
}

async fn invalidate_if_network(key: &str, err: &AppError) {
    if err.code == "NETWORK_OFFLINE" {
        conns().lock().await.remove(key);
    }
}

/// 將已儲存的網路位置登記到 SFTP 目標表（不建立連線）
pub fn register_location(location: &NetworkLocation) {
    let Some(key) = key_for_location(location) else {
        return;
    };
    let Ok(parts) = parse_location(location) else {
        return;
    };
    let mut guard = targets().lock().unwrap();
    let existing_password = guard.get(&key).and_then(|t| t.password.clone());
    let auth_method = normalize_auth_method(location.auth_method.as_deref());
    let key_path = location
        .key_path
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(str::to_string);
    guard.insert(
        key,
        SftpTarget {
            host: parts.host,
            port: parts.port,
            username: parts.username,
            password: if auth_method.as_deref() == Some("key") {
                None
            } else {
                existing_password
            },
            auth_method,
            key_path,
        },
    );
}

fn normalize_auth_method(value: Option<&str>) -> Option<String> {
    value
        .map(|m| m.trim().to_lowercase())
        .filter(|m| m == "password" || m == "key")
}

pub fn unregister_location(location: &NetworkLocation) {
    let Some(key) = key_for_location(location) else {
        return;
    };
    targets().lock().unwrap().remove(&key);
    tauri::async_runtime::spawn(async move {
        conns().lock().await.remove(&key);
    });
}

pub async fn mount(location: &NetworkLocation, password: Option<String>) -> AppResult<String> {
    let parts = parse_location(location)?;
    let authority = parts.authority();
    let key = authority.to_lowercase();
    let existing_password = targets()
        .lock()
        .unwrap()
        .get(&key)
        .and_then(|t| t.password.clone());
    let auth_method = normalize_auth_method(location.auth_method.as_deref());
    let key_path = location
        .key_path
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(str::to_string);
    let password = if auth_method.as_deref() == Some("key") {
        None
    } else {
        password.filter(|p| !p.is_empty()).or(existing_password)
    };
    let target = SftpTarget {
        host: parts.host.clone(),
        port: parts.port,
        username: parts.username.clone(),
        password,
        auth_method,
        key_path,
    };
    targets().lock().unwrap().insert(key.clone(), target.clone());

    // 先取代舊連線，重新連線時確保使用最新設定與密碼
    conns().lock().await.remove(&key);
    let conn = match connect(&target).await {
        Ok(conn) => conn,
        Err(err) => {
            conns().lock().await.remove(&key);
            return Err(err);
        }
    };

    // 驗證遠端路徑存在
    if let Some(sftp) = conn.sftp.as_ref() {
        if let Err(err) = sftp.metadata(&parts.remote).await {
            return Err(map_sftp_error(err));
        }
    } else {
        match conn.shell_stat(&parts.remote).await? {
            Some(_) => {}
            None => {
                return Err(AppError::new(
                    "NOT_FOUND",
                    format!("遠端路徑不存在：{}", parts.remote),
                ));
            }
        }
    }

    conns()
        .lock()
        .await
        .insert(key, Arc::new(tokio::sync::Mutex::new(conn)));
    Ok(pseudo_path(&authority, &parts.remote))
}

pub async fn unmount(location: &NetworkLocation) -> AppResult<()> {
    let parts = parse_location(location)?;
    let key = parts.authority().to_lowercase();
    if let Some(conn) = conns().lock().await.remove(&key) {
        let guard = conn.lock().await;
        let _ = guard
            .handle
            .disconnect(russh::Disconnect::ByApplication, "", "")
            .await;
    }
    Ok(())
}

fn entry_hidden(name: &str) -> bool {
    name.starts_with('.')
}

fn extension_of_name(name: &str, is_dir: bool) -> Option<String> {
    if is_dir {
        return None;
    }
    std::path::Path::new(name)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
}

fn modified_ms(attrs: &FileAttributes) -> Option<u64> {
    attrs.mtime.map(|secs| secs as u64 * 1000)
}

pub async fn list_dir(path: &str, fields: Option<ListFields>) -> AppResult<DirListing> {
    let parsed = parse_path(path)?;
    let conn = conn_for(&parsed.key).await?;
    let guard = conn.lock().await;
    let wanted = fields.unwrap_or(ListFields {
        size: true,
        modified: true,
    });

    let result: AppResult<DirListing> = async {
        let mut entries: Vec<DirEntryInfo> = Vec::new();
        let mut truncated = false;
        if guard.is_scp() {
            let script = SHELL_LIST_DIR_SCRIPT.replace("__PATH__", &sh_quote(&parsed.remote));
            let out = guard.shell_exec(&script).await?;
            if out.status != Some(0) {
                return Err(shell_script_error(&out));
            }
            let raw = out.stdout;
            let parts: Vec<&[u8]> = raw.split(|&b| b == 0).collect();
            for chunk in parts.chunks_exact(5) {
                if chunk.iter().all(|f| f.is_empty()) {
                    continue;
                }
                let name = String::from_utf8_lossy(chunk[0]).into_owned();
                if name == "." || name == ".." {
                    continue;
                }
                if entries.len() >= 50_000 {
                    truncated = true;
                    break;
                }
                let is_dir = chunk[1] == b"1";
                let is_symlink = chunk[2] == b"1";
                let size = std::str::from_utf8(chunk[3])
                    .ok()
                    .and_then(|s| s.trim().parse::<u64>().ok())
                    .unwrap_or(0);
                let mtime = std::str::from_utf8(chunk[4])
                    .ok()
                    .and_then(|s| s.trim().parse::<i64>().ok());
                let child_remote = join_remote(&parsed.remote, &name);
                entries.push(DirEntryInfo {
                    path: pseudo_path(&parsed.authority, &child_remote),
                    name: name.clone(),
                    is_dir,
                    is_symlink,
                    is_hidden: entry_hidden(&name),
                    size: if wanted.size && !is_dir { size } else { 0 },
                    modified: if wanted.modified {
                        mtime.map(|s| s.max(0) as u64 * 1000)
                    } else {
                        None
                    },
                    extension: extension_of_name(&name, is_dir),
                });
            }
        } else {
            let read_dir = guard
                .sftp_ref()
                .read_dir(&parsed.remote)
                .await
                .map_err(map_sftp_error)?;
            for entry in read_dir {
                if entries.len() >= 50_000 {
                    truncated = true;
                    break;
                }
                let name = entry.file_name();
                if name == "." || name == ".." {
                    continue;
                }
                let mut attrs = entry.metadata();
                let child_remote = join_remote(&parsed.remote, &name);
                let mut is_dir = attrs.is_dir();
                let mut is_symlink = attrs.is_symlink();
                if is_symlink {
                    if let Ok(target) = guard.sftp_ref().metadata(&child_remote).await {
                        is_dir = target.is_dir();
                        attrs = target;
                        is_symlink = true;
                    }
                }
                entries.push(DirEntryInfo {
                    path: pseudo_path(&parsed.authority, &child_remote),
                    name: name.clone(),
                    is_dir,
                    is_symlink,
                    is_hidden: entry_hidden(&name),
                    size: if wanted.size && !is_dir {
                        attrs.size.unwrap_or(0)
                    } else {
                        0
                    },
                    modified: if wanted.modified {
                        modified_ms(&attrs)
                    } else {
                        None
                    },
                    extension: extension_of_name(&name, is_dir),
                });
            }
        }
        entries.sort_by_cached_key(|entry| (!entry.is_dir, entry.name.to_lowercase()));
        let parent = parent_remote(&parsed.remote)
            .map(|parent| pseudo_path(&parsed.authority, &parent));
        Ok(DirListing {
            path: pseudo_path(&parsed.authority, &parsed.remote),
            parent,
            entries,
            truncated,
        })
    }
    .await;
    drop(guard);

    if let Err(err) = &result {
        invalidate_if_network(&parsed.key, err).await;
    }
    result
}

pub async fn mkdir(parent: &str, name: &str) -> AppResult<String> {
    let parsed = parse_path(parent)?;
    let child_remote = join_remote(&parsed.remote, name);
    let conn = conn_for(&parsed.key).await?;
    let guard = conn.lock().await;
    let result: AppResult<String> = async {
        if guard.is_scp() {
            if guard.shell_exists(&child_remote).await? {
                return Err(AppError::new("ALREADY_EXISTS", "already exists")
                    .with_params(serde_json::json!({ "name": name })));
            }
            let out = guard
                .shell_exec(&format!("mkdir -- {}", sh_quote(&child_remote)))
                .await?;
            out.into_ok()?;
            return Ok(pseudo_path(&parsed.authority, &child_remote));
        }
        if guard.sftp_ref().metadata(&child_remote).await.is_ok() {
            return Err(AppError::new("ALREADY_EXISTS", "already exists")
                .with_params(serde_json::json!({ "name": name })));
        }
        guard
            .sftp_ref()
            .create_dir(&child_remote)
            .await
            .map_err(map_sftp_error)?;
        Ok(pseudo_path(&parsed.authority, &child_remote))
    }
    .await;
    drop(guard);
    if let Err(err) = &result {
        invalidate_if_network(&parsed.key, err).await;
    }
    result
}

pub async fn rename(path: &str, new_name: &str) -> AppResult<String> {
    let parsed = parse_path(path)?;
    let Some(old_name) = file_name_remote(&parsed.remote) else {
        return Err(AppError::new("INVALID_PATH", "cannot rename root"));
    };
    if old_name == new_name {
        return Ok(pseudo_path(&parsed.authority, &parsed.remote));
    }
    let parent = parent_remote(&parsed.remote).unwrap_or_else(|| "/".to_string());
    let dest_remote = join_remote(&parent, new_name);
    let conn = conn_for(&parsed.key).await?;
    let guard = conn.lock().await;
    let result: AppResult<String> = async {
        if guard.is_scp() {
            if guard.shell_kind(&parsed.remote).await? == ShellKind::Missing {
                return Err(AppError::new("NOT_FOUND", format!("遠端路徑不存在：{}", parsed.remote)));
            }
            if guard.shell_exists(&dest_remote).await? {
                return Err(AppError::new("ALREADY_EXISTS", "already exists")
                    .with_params(serde_json::json!({ "name": new_name })));
            }
            let out = guard
                .shell_exec(&format!(
                    "mv -- {} {}",
                    sh_quote(&parsed.remote),
                    sh_quote(&dest_remote)
                ))
                .await?;
            out.into_ok()?;
            return Ok(pseudo_path(&parsed.authority, &dest_remote));
        }
        guard
            .sftp_ref()
            .symlink_metadata(&parsed.remote)
            .await
            .map_err(map_sftp_error)?;
        if guard.sftp_ref().symlink_metadata(&dest_remote).await.is_ok() {
            return Err(AppError::new("ALREADY_EXISTS", "already exists")
                .with_params(serde_json::json!({ "name": new_name })));
        }
        guard
            .sftp_ref()
            .rename(&parsed.remote, &dest_remote)
            .await
            .map_err(map_sftp_error)?;
        Ok(pseudo_path(&parsed.authority, &dest_remote))
    }
    .await;
    drop(guard);
    if let Err(err) = &result {
        invalidate_if_network(&parsed.key, err).await;
    }
    result
}

pub async fn set_permissions(path: &str, mode: u32) -> AppResult<()> {
    let parsed = parse_path(path)?;
    let conn = conn_for(&parsed.key).await?;
    let guard = conn.lock().await;
    let result: AppResult<()> = async {
        if guard.is_scp() {
            let out = guard
                .shell_exec(&format!(
                    "chmod {:03o} -- {}",
                    mode & 0o777,
                    sh_quote(&parsed.remote)
                ))
                .await?;
            out.into_ok()?;
            return Ok(());
        }
        let attrs = FileAttributes {
            permissions: Some(mode & 0o777),
            ..Default::default()
        };
        guard
            .sftp_ref()
            .set_metadata(&parsed.remote, attrs)
            .await
            .map_err(map_sftp_error)?;
        Ok(())
    }
    .await;
    drop(guard);
    if let Err(err) = &result {
        invalidate_if_network(&parsed.key, err).await;
    }
    result
}

pub async fn remove_any(path: &str) -> AppResult<()> {
    let parsed = parse_path(path)?;
    let conn = conn_for(&parsed.key).await?;
    let guard = conn.lock().await;
    let result: AppResult<()> = async {
        if guard.is_scp() {
            return guard.shell_remove(&parsed.remote).await;
        }
        let meta = guard
            .sftp_ref()
            .symlink_metadata(&parsed.remote)
            .await
            .map_err(map_sftp_error)?;
        if meta.is_dir() && !meta.is_symlink() {
            let mut stack = vec![parsed.remote.clone()];
            let mut dirs: Vec<String> = Vec::new();
            let mut files: Vec<String> = Vec::new();
            while let Some(dir) = stack.pop() {
                dirs.push(dir.clone());
                let entries = guard
                    .sftp_ref()
                    .read_dir(&dir)
                    .await
                    .map_err(map_sftp_error)?;
                for entry in entries {
                    let name = entry.file_name();
                    if name == "." || name == ".." {
                        continue;
                    }
                    let child = join_remote(&dir, &name);
                    let attrs = entry.metadata();
                    if attrs.is_dir() && !attrs.is_symlink() {
                        stack.push(child);
                    } else {
                        files.push(child);
                    }
                }
            }
            for file in files {
                guard
                    .sftp_ref()
                    .remove_file(&file)
                    .await
                    .map_err(map_sftp_error)?;
            }
            for dir in dirs.into_iter().rev() {
                guard
                    .sftp_ref()
                    .remove_dir(&dir)
                    .await
                    .map_err(map_sftp_error)?;
            }
        } else {
            guard
                .sftp_ref()
                .remove_file(&parsed.remote)
                .await
                .map_err(map_sftp_error)?;
        }
        Ok(())
    }
    .await;
    drop(guard);
    if let Err(err) = &result {
        invalidate_if_network(&parsed.key, err).await;
    }
    result
}

pub async fn check_conflicts(sources: &[String], dest_dir: &str) -> AppResult<Vec<ConflictInfo>> {
    let dest = parse_path(dest_dir)?;
    let conn = conn_for(&dest.key).await?;
    let guard = conn.lock().await;
    let result: AppResult<Vec<ConflictInfo>> = async {
        let mut conflicts = Vec::new();
        for source in sources {
            let Some(name) = path_file_name(source) else {
                continue;
            };
            let dest_remote = join_remote(&dest.remote, &name);
            if guard.is_scp() {
                let kind = guard.shell_kind(&dest_remote).await?;
                if kind != ShellKind::Missing {
                    conflicts.push(ConflictInfo {
                        name,
                        dest_path: pseudo_path(&dest.authority, &dest_remote),
                        is_dir: kind == ShellKind::Dir,
                    });
                }
            } else if let Ok(meta) = guard.sftp_ref().symlink_metadata(&dest_remote).await {
                conflicts.push(ConflictInfo {
                    name,
                    dest_path: pseudo_path(&dest.authority, &dest_remote),
                    is_dir: meta.is_dir(),
                });
            }
        }
        Ok(conflicts)
    }
    .await;
    drop(guard);
    if let Err(err) = &result {
        invalidate_if_network(&dest.key, err).await;
    }
    result
}

fn mode_string(attrs: &FileAttributes) -> Option<String> {
    attrs
        .permissions
        .map(|mode| format!("{:o}", mode & 0o7777))
}

pub async fn get_file_info(path: &str) -> AppResult<FileInfo> {
    let parsed = parse_path(path)?;
    let conn = conn_for(&parsed.key).await?;
    let guard = conn.lock().await;
    let result: AppResult<FileInfo> = async {
        if guard.is_scp() {
            let Some(st) = guard.shell_stat(&parsed.remote).await? else {
                return Err(AppError::new(
                    "NOT_FOUND",
                    format!("遠端路徑不存在：{}", parsed.remote),
                ));
            };
            let name = file_name_remote(&parsed.remote).unwrap_or_else(|| parsed.remote.clone());
            let is_dir = st.is_dir;
            return Ok(FileInfo {
                is_hidden: entry_hidden(&name),
                name,
                path: pseudo_path(&parsed.authority, &parsed.remote),
                is_dir,
                is_symlink: st.is_symlink,
                size: if is_dir { 0 } else { st.size },
                created: None,
                modified: st.modified_ms,
                accessed: st.accessed_ms,
                readonly: st.readonly,
                extension: extension_of_name(
                    &file_name_remote(&parsed.remote).unwrap_or_default(),
                    is_dir,
                ),
                mode: st.mode,
                link_target: st.link_target,
            });
        }
        let link_meta = guard
            .sftp_ref()
            .symlink_metadata(&parsed.remote)
            .await
            .map_err(map_sftp_error)?;
        let is_symlink = link_meta.is_symlink();
        let link_target = if is_symlink {
            guard.sftp_ref().read_link(&parsed.remote).await.ok()
        } else {
            None
        };
        let meta = if is_symlink {
            guard
                .sftp_ref()
                .metadata(&parsed.remote)
                .await
                .unwrap_or(link_meta)
        } else {
            link_meta
        };
        let name = file_name_remote(&parsed.remote).unwrap_or_else(|| parsed.remote.clone());
        let is_dir = meta.is_dir();
        let readonly = meta
            .permissions
            .map(|mode| mode & 0o222 == 0)
            .unwrap_or(false);
        Ok(FileInfo {
            is_hidden: entry_hidden(&name),
            name,
            path: pseudo_path(&parsed.authority, &parsed.remote),
            is_dir,
            is_symlink,
            size: if is_dir { 0 } else { meta.size.unwrap_or(0) },
            created: None,
            modified: modified_ms(&meta),
            accessed: meta.atime.map(|secs| secs as u64 * 1000),
            readonly,
            extension: extension_of_name(
                &file_name_remote(&parsed.remote).unwrap_or_default(),
                is_dir,
            ),
            mode: mode_string(&meta),
            link_target,
        })
    }
    .await;
    drop(guard);
    if let Err(err) = &result {
        invalidate_if_network(&parsed.key, err).await;
    }
    result
}

pub async fn dir_stats(path: &str) -> AppResult<DirStats> {
    let parsed = parse_path(path)?;
    let conn = conn_for(&parsed.key).await?;
    let guard = conn.lock().await;
    let result: AppResult<DirStats> = async {
        if guard.is_scp() {
            let Some(st) = guard.shell_stat(&parsed.remote).await? else {
                return Err(AppError::new(
                    "NOT_FOUND",
                    format!("遠端路徑不存在：{}", parsed.remote),
                ));
            };
            if !st.is_dir {
                return Ok(DirStats {
                    files: 1,
                    folders: 0,
                    size: st.size,
                });
            }
            let script = SHELL_DIR_STATS_SCRIPT.replace("__PATH__", &sh_quote(&parsed.remote));
            let out = guard.shell_exec(&script).await?;
            if out.status != Some(0) {
                return Err(shell_script_error(&out));
            }
            let raw = out.stdout;
            let parts: Vec<&[u8]> = raw.split(|&b| b == 0).collect();
            let mut stats = DirStats::default();
            for chunk in parts.chunks_exact(2) {
                if chunk[0].is_empty() && chunk[1].is_empty() {
                    continue;
                }
                let kind = chunk[0].first().copied().unwrap_or(b'?');
                let size = std::str::from_utf8(chunk[1])
                    .ok()
                    .and_then(|s| s.trim().parse::<u64>().ok())
                    .unwrap_or(0);
                if kind == b'l' {
                    stats.files += 1;
                } else if kind == b'd' {
                    stats.folders += 1;
                } else {
                    stats.files += 1;
                    stats.size = stats.size.saturating_add(size);
                }
            }
            return Ok(stats);
        }
        let meta = guard
            .sftp_ref()
            .metadata(&parsed.remote)
            .await
            .map_err(map_sftp_error)?;
        if !meta.is_dir() {
            return Ok(DirStats {
                files: 1,
                folders: 0,
                size: meta.size.unwrap_or(0),
            });
        }
        let mut stats = DirStats::default();
        let mut stack = vec![parsed.remote.clone()];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = guard.sftp_ref().read_dir(&dir).await else {
                continue;
            };
            for entry in entries {
                let name = entry.file_name();
                if name == "." || name == ".." {
                    continue;
                }
                let attrs = entry.metadata();
                if attrs.is_symlink() {
                    stats.files += 1;
                    continue;
                }
                if attrs.is_dir() {
                    stats.folders += 1;
                    stack.push(join_remote(&dir, &name));
                } else {
                    stats.files += 1;
                    stats.size = stats.size.saturating_add(attrs.size.unwrap_or(0));
                }
            }
        }
        Ok(stats)
    }
    .await;
    drop(guard);
    if let Err(err) = &result {
        invalidate_if_network(&parsed.key, err).await;
    }
    result
}

/// 讀取遠端檔案（最多 max 位元組）
pub async fn read_file_bytes(path: &str, max: u64) -> AppResult<Vec<u8>> {
    let parsed = parse_path(path)?;
    let conn = conn_for(&parsed.key).await?;
    let guard = conn.lock().await;
    let result: AppResult<Vec<u8>> = async {
        if guard.is_scp() {
            let out = guard
                .shell_exec(&format!("head -c {} -- {}", max, sh_quote(&parsed.remote)))
                .await?;
            let found = guard.shell_kind(&parsed.remote).await?;
            if found == ShellKind::Missing {
                // 讓 head 的錯誤訊息走一般錯誤對應
                return Err(shell_error(&out.stderr, out.status));
            }
            let mut bytes = out.into_ok()?;
            if bytes.len() as u64 > max {
                bytes.truncate(max as usize);
            }
            return Ok(bytes);
        }
        let mut file = guard
            .sftp_ref()
            .open_with_flags(&parsed.remote, OpenFlags::READ)
            .await
            .map_err(map_sftp_error)?;
        let mut out: Vec<u8> = Vec::new();
        let mut chunk = vec![0u8; 64 * 1024];
        loop {
            if out.len() as u64 >= max {
                break;
            }
            let want = (max - out.len() as u64).min(chunk.len() as u64) as usize;
            let n = file
                .read(&mut chunk[..want])
                .await
                .map_err(map_io_error)?;
            if n == 0 {
                break;
            }
            out.extend_from_slice(&chunk[..n]);
        }
        let _ = file.shutdown().await;
        Ok(out)
    }
    .await;
    drop(guard);
    if let Err(err) = &result {
        invalidate_if_network(&parsed.key, err).await;
    }
    result
}

/// 讀取遠端檔案的一段位元組（每次呼叫只短暫持有連線鎖，讓主視窗的其他操作可以穿插）
pub async fn read_file_range(path: &str, offset: u64, len: u64) -> AppResult<Vec<u8>> {
    use tokio::io::AsyncSeekExt;
    let parsed = parse_path(path)?;
    let conn = conn_for(&parsed.key).await?;
    let guard = conn.lock().await;
    let result: AppResult<Vec<u8>> = async {
        if guard.is_scp() {
            // 注意：SCP/Shell 模式沒有可 seek 的隨機讀取，tail 每次都得從檔頭串流到 offset；
            // 大檔 PDF 的分段預覽在遠端仍可能較慢，之後可考慮改為整檔快取或停用範圍讀取
            let out = guard
                .shell_exec(&format!(
                    "tail -c +{} -- {} | head -c {}",
                    offset.saturating_add(1),
                    sh_quote(&parsed.remote),
                    len
                ))
                .await?;
            let mut bytes = out.stdout;
            if bytes.is_empty() && !out.stderr.is_empty() {
                // 管線的結束碼取自 head，tail 的權限/讀取錯誤只會留在 stderr
                return Err(shell_error(&out.stderr, out.status));
            }
            if bytes.len() as u64 > len {
                bytes.truncate(len as usize);
            }
            // 管線的結束碼取自 head，tail 找不到檔案時仍會回傳空內容，需另外確認
            if bytes.is_empty()
                && guard.shell_kind(&parsed.remote).await? == ShellKind::Missing
            {
                return Err(AppError::new(
                    "NOT_FOUND",
                    format!("遠端路徑不存在：{}", parsed.remote),
                ));
            }
            return Ok(bytes);
        }
        let mut file = guard
            .sftp_ref()
            .open_with_flags(&parsed.remote, OpenFlags::READ)
            .await
            .map_err(map_sftp_error)?;
        file.seek(std::io::SeekFrom::Start(offset))
            .await
            .map_err(map_io_error)?;
        let mut out: Vec<u8> = Vec::with_capacity(len as usize);
        let mut chunk = vec![0u8; 64 * 1024];
        while (out.len() as u64) < len {
            let want = (len - out.len() as u64).min(chunk.len() as u64) as usize;
            let n = file
                .read(&mut chunk[..want])
                .await
                .map_err(map_io_error)?;
            if n == 0 {
                break;
            }
            out.extend_from_slice(&chunk[..n]);
        }
        let _ = file.shutdown().await;
        Ok(out)
    }
    .await;
    drop(guard);
    if let Err(err) = &result {
        invalidate_if_network(&parsed.key, err).await;
    }
    result
}

pub async fn remote_size(path: &str) -> AppResult<u64> {
    let parsed = parse_path(path)?;
    let conn = conn_for(&parsed.key).await?;
    let guard = conn.lock().await;
    let result: AppResult<u64> = async {
        if guard.is_scp() {
            let Some(st) = guard.shell_stat(&parsed.remote).await? else {
                return Err(AppError::new(
                    "NOT_FOUND",
                    format!("遠端路徑不存在：{}", parsed.remote),
                ));
            };
            return Ok(st.size);
        }
        let meta = guard
            .sftp_ref()
            .metadata(&parsed.remote)
            .await
            .map_err(map_sftp_error)?;
        Ok(meta.size.unwrap_or(0))
    }
    .await;
    drop(guard);
    if let Err(err) = &result {
        invalidate_if_network(&parsed.key, err).await;
    }
    result
}

/// 將遠端檔案下載到本機暫存檔（供外部程式開啟，例如「以預設程式開啟」）
pub async fn materialize_local(path: &str) -> AppResult<PathBuf> {
    let parsed = parse_path(path)?;
    let Some(name) = file_name_remote(&parsed.remote) else {
        return Err(AppError::new("INVALID_INPUT", "cannot open remote root"));
    };
    let safe_authority: String = parsed
        .authority
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' })
        .collect();
    let dir = std::env::temp_dir()
        .join("filemgra-sftp")
        .join(safe_authority);
    std::fs::create_dir_all(&dir)
        .map_err(|err| AppError::from_io(&err, Some(&dir)))?;
    let local_path = dir.join(name);

    let cancel = AtomicBool::new(false);
    copy_sftp_file_to_local(path, &local_path, &cancel).await?;
    Ok(local_path)
}

// ============================================================================
// 檔案上傳／下載／遠端複製與搬移（供 copy_files / move_files 使用）
// ============================================================================

pub fn parse_remote_for_transfer(path: &str) -> AppResult<(String, String)> {
    let parsed = parse_path(path)?;
    Ok((parsed.key, parsed.remote))
}

pub fn parent_pseudo(path: &str) -> Option<String> {
    let parsed = parse_path(path).ok()?;
    let parent = parent_remote(&parsed.remote)?;
    Some(pseudo_path(&parsed.authority, &parent))
}

pub fn join_pseudo(dir: &str, name: &str) -> Option<String> {
    let parsed = parse_path(dir).ok()?;
    Some(pseudo_path(
        &parsed.authority,
        &join_remote(&parsed.remote, name),
    ))
}

pub fn name_of(path: &str) -> Option<String> {
    path_file_name(path)
}

async fn remote_stat(conn: &SharedConn, remote: &str) -> Option<bool> {
    // Some(true)=dir, Some(false)=file/other, None=not exists
    let guard = conn.lock().await;
    if guard.is_scp() {
        return match guard.shell_kind(remote).await {
            Ok(ShellKind::Dir) => Some(true),
            Ok(ShellKind::Missing) => None,
            Ok(_) => Some(false),
            Err(_) => None,
        };
    }
    match guard.sftp_ref().symlink_metadata(remote).await {
        Ok(meta) => Some(meta.is_dir() && !meta.is_symlink()),
        Err(_) => None,
    }
}

pub async fn remote_exists(path: &str) -> AppResult<bool> {
    let parsed = parse_path(path)?;
    let conn = conn_for(&parsed.key).await?;
    let guard = conn.lock().await;
    if guard.is_scp() {
        let res = guard.shell_exists(&parsed.remote).await;
        drop(guard);
        return res;
    }
    let res = guard.sftp_ref().symlink_metadata(&parsed.remote).await;
    drop(guard);
    match res {
        Ok(_) => Ok(true),
        Err(SftpClientError::Status(status)) if status.status_code == StatusCode::NoSuchFile => {
            Ok(false)
        }
        Err(err) => Err(map_sftp_error(err)),
    }
}

pub async fn create_dir_hash(conn: &SharedConn, remote: &str) -> AppResult<()> {
    let guard = conn.lock().await;
    if guard.is_scp() {
        let out = guard
            .shell_exec(&format!("mkdir -- {}", sh_quote(remote)))
            .await?;
        return out.into_ok().map(|_| ());
    }
    guard
        .sftp_ref()
        .create_dir(remote)
        .await
        .map_err(map_sftp_error)
}

async fn sftp_remove_file(conn: &SharedConn, remote: &str) -> AppResult<()> {
    let guard = conn.lock().await;
    guard
        .sftp_ref()
        .remove_file(remote)
        .await
        .map_err(map_sftp_error)
}

async fn sftp_remove_dir(conn: &SharedConn, remote: &str) -> AppResult<()> {
    let guard = conn.lock().await;
    guard
        .sftp_ref()
        .remove_dir(remote)
        .await
        .map_err(map_sftp_error)
}

pub async fn remove_remote_entry(conn: &SharedConn, remote: &str) -> AppResult<()> {
    let meta = {
        let guard = conn.lock().await;
        if guard.is_scp() {
            return guard.shell_remove(remote).await;
        }
        guard
            .sftp_ref()
            .symlink_metadata(remote)
            .await
            .map_err(map_sftp_error)?
    };
    if meta.is_dir() && !meta.is_symlink() {
        let mut stack = vec![remote.to_string()];
        let mut dirs: Vec<String> = Vec::new();
        let mut files: Vec<String> = Vec::new();
        while let Some(dir) = stack.pop() {
            dirs.push(dir.clone());
            let entries = {
                let guard = conn.lock().await;
                guard
                    .sftp_ref()
                    .read_dir(&dir)
                    .await
                    .map_err(map_sftp_error)?
                    .map(|e| (e.file_name(), e.metadata()))
                    .collect::<Vec<_>>()
            };
            for (name, attrs) in entries {
                if name == "." || name == ".." {
                    continue;
                }
                let child = join_remote(&dir, &name);
                if attrs.is_dir() && !attrs.is_symlink() {
                    stack.push(child);
                } else {
                    files.push(child);
                }
            }
        }
        for file in files {
            sftp_remove_file(conn, &file).await?;
        }
        for dir in dirs.into_iter().rev() {
            sftp_remove_dir(conn, &dir).await?;
        }
    } else {
        sftp_remove_file(conn, remote).await?;
    }
    Ok(())
}

pub async fn rename_remote(from: &str, to: &str) -> AppResult<()> {
    let from_p = parse_path(from)?;
    let to_p = parse_path(to)?;
    if from_p.key != to_p.key {
        return Err(AppError::new("NOT_SUPPORTED", "無法跨 SFTP 位置搬移"));
    }
    let conn = conn_for(&from_p.key).await?;
    let guard = conn.lock().await;
    let res = if guard.is_scp() {
        guard
            .shell_exec(&format!(
                "mv -- {} {}",
                sh_quote(&from_p.remote),
                sh_quote(&to_p.remote)
            ))
            .await
            .and_then(|out| out.into_ok().map(|_| ()))
    } else {
        guard
            .sftp_ref()
            .rename(&from_p.remote, &to_p.remote)
            .await
            .map_err(map_sftp_error)
    };
    drop(guard);
    if let Err(err) = &res {
        invalidate_if_network(&from_p.key, err).await;
    }
    res
}

pub async fn copy_sftp_file_to_local(
    remote_path: &str,
    local_path: &std::path::Path,
    cancel: &std::sync::atomic::AtomicBool,
) -> AppResult<u64> {
    let parsed = parse_path(remote_path)?;
    let conn = conn_for(&parsed.key).await?;
    let guard = conn.lock().await;
    let result: AppResult<u64> = async {
        use std::io::Write;
        if guard.is_scp() {
            let mut local = std::fs::File::create(local_path)
                .map_err(|err| AppError::from_io(&err, Some(local_path)))?;
            let res = guard
                .shell_download_to(&parsed.remote, cancel, |chunk| {
                    local
                        .write_all(chunk)
                        .map_err(|err| AppError::from_io(&err, Some(local_path)))
                })
                .await;
            if res.is_ok() {
                local.flush().ok();
            }
            return res;
        }
        let mut remote = guard
            .sftp_ref()
            .open_with_flags(&parsed.remote, OpenFlags::READ)
            .await
            .map_err(map_sftp_error)?;
        let mut local = std::fs::File::create(local_path)
            .map_err(|err| AppError::from_io(&err, Some(local_path)))?;
        let mut buf = vec![0u8; 64 * 1024];
        let mut total = 0u64;
        loop {
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                return Err(AppError::new("CANCELLED", "cancelled"));
            }
            let n = remote
                .read(&mut buf)
                .await
                .map_err(map_io_error)?;
            if n == 0 {
                break;
            }
            local
                .write_all(&buf[..n])
                .map_err(|err| AppError::from_io(&err, Some(local_path)))?;
            total += n as u64;
        }
        local.flush().ok();
        let _ = remote.shutdown().await;
        Ok(total)
    }
    .await;
    drop(guard);
    if let Err(err) = &result {
        invalidate_if_network(&parsed.key, err).await;
    }
    result
}

pub async fn copy_local_file_to_sftp(
    local_path: &std::path::Path,
    remote_path: &str,
    cancel: &std::sync::atomic::AtomicBool,
) -> AppResult<u64> {
    let parsed = parse_path(remote_path)?;
    let conn = conn_for(&parsed.key).await?;
    let guard = conn.lock().await;
    let result: AppResult<u64> = async {
        if guard.is_scp() {
            return guard
                .shell_upload_from(&parsed.remote, cancel, local_path)
                .await;
        }
        let mut local = std::fs::File::open(local_path)
            .map_err(|err| AppError::from_io(&err, Some(local_path)))?;
        let mut remote = guard
            .sftp_ref()
            .open_with_flags(
                &parsed.remote,
                OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::TRUNCATE,
            )
            .await
            .map_err(map_sftp_error)?;
        let mut buf = vec![0u8; 64 * 1024];
        let mut total = 0u64;
        loop {
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                return Err(AppError::new("CANCELLED", "cancelled"));
            }
            use std::io::Read;
            let n = local
                .read(&mut buf)
                .map_err(|err| AppError::from_io(&err, Some(local_path)))?;
            if n == 0 {
                break;
            }
            remote
                .write_all(&buf[..n])
                .await
                .map_err(map_io_error)?;
            total += n as u64;
        }
        remote.flush().await.map_err(map_io_error)?;
        let _ = remote.shutdown().await;
        Ok(total)
    }
    .await;
    drop(guard);
    if let Err(err) = &result {
        invalidate_if_network(&parsed.key, err).await;
    }
    result
}

pub async fn copy_sftp_file_to_sftp(
    src_path: &str,
    dest_path: &str,
    cancel: &std::sync::atomic::AtomicBool,
) -> AppResult<u64> {
    let src = parse_path(src_path)?;
    let dest = parse_path(dest_path)?;
    let src_conn = conn_for(&src.key).await?;
    let dest_conn = if src.key == dest.key {
        src_conn.clone()
    } else {
        conn_for(&dest.key).await?
    };
    // Shell/SCP 模式：同伺服器直接 cp；跨伺服器則先下載到暫存檔再上傳。
    if src.key == dest.key {
        let guard = src_conn.lock().await;
        if guard.is_scp() {
            check_cancel(cancel)?;
            let size = guard
                .shell_stat(&src.remote)
                .await?
                .map(|s| s.size)
                .unwrap_or(0);
            let out = guard
                .shell_exec(&format!(
                    "cp -- {} {}",
                    sh_quote(&src.remote),
                    sh_quote(&dest.remote)
                ))
                .await?;
            out.into_ok()?;
            check_cancel(cancel)?;
            return Ok(size);
        }
    } else {
        let src_scp = { src_conn.lock().await.is_scp() };
        let dest_scp = { dest_conn.lock().await.is_scp() };
        if src_scp || dest_scp {
            check_cancel(cancel)?;
            let nonce = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let tmp = std::env::temp_dir().join(format!(
                "filemgra-sftp-copy-{}-{}.tmp",
                std::process::id(),
                nonce
            ));
            let result = async {
                copy_sftp_file_to_local(src_path, &tmp, cancel).await?;
                copy_local_file_to_sftp(&tmp, dest_path, cancel).await
            }
            .await;
            let _ = std::fs::remove_file(&tmp);
            if let Err(err) = &result {
                invalidate_if_network(&src.key, err).await;
            }
            return result;
        }
    }
    if src.key == dest.key {
        // 同一條連線：鎖一次即可避免死鎖
        let guard = src_conn.lock().await;
        let result: AppResult<u64> = async {
            let mut reader = guard
                .sftp_ref()
                .open_with_flags(&src.remote, OpenFlags::READ)
                .await
                .map_err(map_sftp_error)?;
            let mut writer = guard
                .sftp_ref()
                .open_with_flags(
                    &dest.remote,
                    OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::TRUNCATE,
                )
                .await
                .map_err(map_sftp_error)?;
            let mut buf = vec![0u8; 64 * 1024];
            let mut total = 0u64;
            loop {
                if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                    return Err(AppError::new("CANCELLED", "cancelled"));
                }
                let n = reader
                    .read(&mut buf)
                    .await
                    .map_err(map_io_error)?;
                if n == 0 {
                    break;
                }
                writer
                    .write_all(&buf[..n])
                    .await
                    .map_err(map_io_error)?;
                total += n as u64;
            }
            writer.flush().await.map_err(map_io_error)?;
            let _ = writer.shutdown().await;
            let _ = reader.shutdown().await;
            Ok(total)
        }
        .await;
        drop(guard);
        if let Err(err) = &result {
            invalidate_if_network(&src.key, err).await;
        }
        result
    } else {
        let src_guard = src_conn.lock().await;
        let dest_guard = dest_conn.lock().await;
        let result: AppResult<u64> = async {
            let mut reader = src_guard
                .sftp_ref()
                .open_with_flags(&src.remote, OpenFlags::READ)
                .await
                .map_err(map_sftp_error)?;
            let mut writer = dest_guard
                .sftp_ref()
                .open_with_flags(
                    &dest.remote,
                    OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::TRUNCATE,
                )
                .await
                .map_err(map_sftp_error)?;
            let mut buf = vec![0u8; 64 * 1024];
            let mut total = 0u64;
            loop {
                if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                    return Err(AppError::new("CANCELLED", "cancelled"));
                }
                let n = reader
                    .read(&mut buf)
                    .await
                    .map_err(map_io_error)?;
                if n == 0 {
                    break;
                }
                writer
                    .write_all(&buf[..n])
                    .await
                    .map_err(map_io_error)?;
                total += n as u64;
            }
            writer.flush().await.map_err(map_io_error)?;
            let _ = writer.shutdown().await;
            let _ = reader.shutdown().await;
            Ok(total)
        }
        .await;
        drop(dest_guard);
        drop(src_guard);
        if let Err(err) = &result {
            invalidate_if_network(&src.key, err).await;
        }
        result
    }
}

/// 列出遠端路徑下的子項目名稱與是否目錄
pub async fn list_entries_raw(path: &str) -> AppResult<Vec<(String, bool, bool)>> {
    let parsed = parse_path(path)?;
    let conn = conn_for(&parsed.key).await?;
    let guard = conn.lock().await;
    let result: AppResult<Vec<(String, bool, bool)>> = async {
        if guard.is_scp() {
            let script =
                SHELL_LIST_ENTRIES_SCRIPT.replace("__PATH__", &sh_quote(&parsed.remote));
            let out = guard.shell_exec(&script).await?;
            if out.status != Some(0) {
                return Err(shell_script_error(&out));
            }
            let raw = out.stdout;
            let parts: Vec<&[u8]> = raw.split(|&b| b == 0).collect();
            let mut out = Vec::new();
            for chunk in parts.chunks_exact(2) {
                if chunk[0].is_empty() && chunk[1].is_empty() {
                    continue;
                }
                let name = String::from_utf8_lossy(chunk[0]).into_owned();
                if name == "." || name == ".." {
                    continue;
                }
                let kind = chunk[1].first().copied().unwrap_or(b'?');
                out.push((name, kind == b'd', kind == b'l'));
            }
            return Ok(out);
        }
        let entries = guard
            .sftp_ref()
            .read_dir(&parsed.remote)
            .await
            .map_err(map_sftp_error)?;
        let mut out = Vec::new();
        for entry in entries {
            let name = entry.file_name();
            if name == "." || name == ".." {
                continue;
            }
            let attrs = entry.metadata();
            out.push((
                name,
                attrs.is_dir() && !attrs.is_symlink(),
                attrs.is_symlink(),
            ));
        }
        Ok(out)
    }
    .await;
    drop(guard);
    if let Err(err) = &result {
        invalidate_if_network(&parsed.key, err).await;
    }
    result
}

/// 取得遠端目錄的下一層子目錄（用於遞迴複製），不跟隨符號連結
pub async fn is_remote_dir(path: &str) -> AppResult<Option<bool>> {
    let parsed = parse_path(path)?;
    let conn = conn_for(&parsed.key).await?;
    let guard = conn.lock().await;
    if guard.is_scp() {
        return match guard.shell_kind(&parsed.remote).await? {
            ShellKind::Dir => Ok(Some(true)),
            ShellKind::Symlink | ShellKind::File => Ok(Some(false)),
            ShellKind::Missing => Ok(None),
        };
    }
    match guard.sftp_ref().symlink_metadata(&parsed.remote).await {
        Ok(meta) => Ok(Some(meta.is_dir() && !meta.is_symlink())),
        Err(SftpClientError::Status(status)) if status.status_code == StatusCode::NoSuchFile => {
            Ok(None)
        }
        Err(err) => Err(map_sftp_error(err)),
    }
}

/// 建立遠端路徑（含父目錄）
pub async fn create_remote_dir_all(path: &str) -> AppResult<()> {
    let parsed = parse_path(path)?;
    let conn = conn_for(&parsed.key).await?;
    let remote = parsed.remote.clone();
    if remote == "/" {
        return Ok(());
    }
    let mut parts: Vec<&str> = remote.split('/').filter(|s| !s.is_empty()).collect();
    if parts.is_empty() {
        return Ok(());
    }
    let mut current = String::new();
    let guard = conn.lock().await;
    if guard.is_scp() {
        let out = guard
            .shell_exec(&format!("mkdir -p -- {}", sh_quote(&remote)))
            .await?;
        out.into_ok()?;
        return Ok(());
    }
    for part in parts.drain(..) {
        current.push('/');
        current.push_str(part);
        if guard.sftp_ref().symlink_metadata(&current).await.is_ok() {
            continue;
        }
        guard
            .sftp_ref()
            .create_dir(&current)
            .await
            .map_err(map_sftp_error)?;
    }
    Ok(())
}

// ============================================================================
// copy_files / move_files 的 SFTP 版本
// ============================================================================

fn check_cancel(cancel: &std::sync::atomic::AtomicBool) -> AppResult<()> {
    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
        Err(AppError::new("CANCELLED", "cancelled"))
    } else {
        Ok(())
    }
}

fn unique_transfer_name(name: &str, is_dir: bool, index: u32) -> String {
    if index == 0 {
        return name.to_string();
    }
    if is_dir {
        return format!("{name} ({index})");
    }
    match name.rfind('.') {
        Some(dot) if dot > 0 => format!("{} ({index}).{}", &name[..dot], &name[dot + 1..]),
        _ => format!("{name} ({index})"),
    }
}

async fn transfer_dest_exists(path: &str) -> AppResult<bool> {
    if is_sftp_path(path) {
        remote_exists(path).await
    } else {
        Ok(std::fs::symlink_metadata(path).is_ok())
    }
}

async fn transfer_remove_dest(path: &str) -> AppResult<()> {
    if is_sftp_path(path) {
        remove_any(path).await
    } else {
        let p = std::path::PathBuf::from(path);
        if std::fs::symlink_metadata(&p).is_err() {
            return Ok(());
        }
        if std::fs::symlink_metadata(&p)
            .map(|m| m.file_type().is_symlink() || !m.is_dir())
            .unwrap_or(false)
        {
            std::fs::remove_file(&p).map_err(|err| AppError::from_io(&err, Some(&p)))
        } else {
            std::fs::remove_dir_all(&p).map_err(|err| AppError::from_io(&err, Some(&p)))
        }
    }
}

fn join_dest_path(dest_dir: &str, name: &str) -> AppResult<String> {
    if is_sftp_path(dest_dir) {
        join_pseudo(dest_dir, name)
            .ok_or_else(|| AppError::new("INVALID_INPUT", "invalid destination"))
    } else {
        Ok(std::path::Path::new(dest_dir)
            .join(name)
            .to_string_lossy()
            .into_owned())
    }
}

async fn source_is_dir(path: &str) -> AppResult<Option<bool>> {
    if is_sftp_path(path) {
        is_remote_dir(path).await
    } else {
        match std::fs::symlink_metadata(path) {
            Ok(meta) => Ok(Some(meta.is_dir() && !meta.file_type().is_symlink())),
            Err(err) => Err(AppError::from_io(&err, Some(std::path::Path::new(path)))),
        }
    }
}

fn transfer_same_parent(src: &str, dest_dir: &str) -> bool {
    if is_sftp_path(src) && is_sftp_path(dest_dir) {
        let Ok(src_p) = parse_path(src) else {
            return false;
        };
        let Ok(dest_p) = parse_path(dest_dir) else {
            return false;
        };
        if src_p.key != dest_p.key {
            return false;
        }
        let Some(parent) = parent_remote(&src_p.remote) else {
            return false;
        };
        return parent == dest_p.remote;
    }
    if !is_sftp_path(src) && !is_sftp_path(dest_dir) {
        let sp = std::path::Path::new(src).parent();
        let dp = std::path::Path::new(dest_dir);
        return match (sp.and_then(|p| std::fs::canonicalize(p).ok()), std::fs::canonicalize(dp).ok())
        {
            (Some(a), Some(b)) => a == b,
            _ => false,
        };
    }
    false
}

fn transfer_dest_inside_source(src: &str, dest: &str) -> bool {
    if is_sftp_path(src) && is_sftp_path(dest) {
        let Ok(s) = parse_path(src) else {
            return false;
        };
        let Ok(d) = parse_path(dest) else {
            return false;
        };
        if s.key != d.key {
            return false;
        }
        if s.remote == "/" {
            return true;
        }
        return d.remote.starts_with(&format!("{}/", s.remote));
    }
    false
}

async fn copy_transfer_file(
    src: &str,
    dst: &str,
    cancel: &std::sync::atomic::AtomicBool,
) -> AppResult<u64> {
    match (is_sftp_path(src), is_sftp_path(dst)) {
        (true, true) => copy_sftp_file_to_sftp(src, dst, cancel).await,
        (true, false) => {
            copy_sftp_file_to_local(src, std::path::Path::new(dst), cancel).await
        }
        (false, true) => {
            copy_local_file_to_sftp(std::path::Path::new(src), dst, cancel).await
        }
        (false, false) => {
            let bytes = std::fs::copy(src, dst)
                .map_err(|err| AppError::from_io(&err, Some(std::path::Path::new(src))))?;
            Ok(bytes)
        }
    }
}

async fn ensure_transfer_dir(path: &str) -> AppResult<()> {
    if is_sftp_path(path) {
        create_remote_dir_all(path).await
    } else {
        std::fs::create_dir_all(path)
            .map_err(|err| AppError::from_io(&err, Some(std::path::Path::new(path))))
    }
}

async fn copy_transfer_dir(
    src: &str,
    dst: &str,
    cancel: &std::sync::atomic::AtomicBool,
) -> AppResult<()> {
    check_cancel(cancel)?;
    ensure_transfer_dir(dst).await?;
    if is_sftp_path(src) {
        let mut stack: Vec<(String, String)> = vec![(src.to_string(), dst.to_string())];
        while let Some((cur_src, cur_dst)) = stack.pop() {
            check_cancel(cancel)?;
            let entries = list_entries_raw(&cur_src).await?;
            for (name, is_dir, is_symlink) in entries {
                check_cancel(cancel)?;
                if is_symlink {
                    continue;
                }
                let child_src = join_pseudo(&cur_src, &name)
                    .ok_or_else(|| AppError::new("INVALID_INPUT", "invalid source path"))?;
                let child_dst = join_dest_path(&cur_dst, &name)?;
                if is_dir {
                    ensure_transfer_dir(&child_dst).await?;
                    stack.push((child_src, child_dst));
                } else {
                    copy_transfer_file(&child_src, &child_dst, cancel).await?;
                }
            }
        }
        return Ok(());
    }

    // 本機 -> SFTP（或本機）
    let mut stack: Vec<(PathBuf, String)> = vec![(PathBuf::from(src), dst.to_string())];
    while let Some((cur_src, cur_dst)) = stack.pop() {
        check_cancel(cancel)?;
        let entries = std::fs::read_dir(&cur_src)
            .map_err(|err| AppError::from_io(&err, Some(&cur_src)))?;
        for entry in entries.flatten() {
            check_cancel(cancel)?;
            let child_src = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&child_src) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let child_dst = join_dest_path(&cur_dst, &name)?;
            if meta.is_dir() {
                ensure_transfer_dir(&child_dst).await?;
                stack.push((child_src, child_dst));
            } else {
                copy_transfer_file(&child_src.to_string_lossy(), &child_dst, cancel).await?;
            }
        }
    }
    Ok(())
}

async fn copy_transfer_entry(
    src: &str,
    dst: &str,
    is_dir: bool,
    cancel: &std::sync::atomic::AtomicBool,
) -> AppResult<()> {
    if is_dir {
        copy_transfer_dir(src, dst, cancel).await
    } else {
        copy_transfer_file(src, dst, cancel).await.map(|_| ())
    }
}

async fn remove_transfer_source(src: &str) -> AppResult<()> {
    if is_sftp_path(src) {
        remove_any(src).await
    } else {
        let p = std::path::PathBuf::from(src);
        if std::fs::symlink_metadata(&p)
            .map(|m| m.file_type().is_symlink() || !m.is_dir())
            .unwrap_or(true)
        {
            std::fs::remove_file(&p).map_err(|err| AppError::from_io(&err, Some(&p)))
        } else {
            std::fs::remove_dir_all(&p).map_err(|err| AppError::from_io(&err, Some(&p)))
        }
    }
}

pub async fn transfer(
    app: tauri::AppHandle,
    cancels: Arc<Mutex<HashMap<String, Arc<std::sync::atomic::AtomicBool>>>>,
    op_id: String,
    kind: &'static str,
    sources: Vec<String>,
    dest_dir: String,
    policy: String,
) -> AppResult<OpResult> {
    use crate::models::{Failure, OpProgress, OpResult};
    use tauri::Emitter;

    let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
    cancels
        .lock()
        .unwrap()
        .insert(op_id.clone(), cancel.clone());

    let total = sources.len() as u64;
    let emit = |current: u64, current_file: &str, done: bool| {
        let _ = app.emit(
            "op-progress",
            OpProgress {
                op_id: op_id.clone(),
                kind: kind.to_string(),
                current,
                total,
                current_file: current_file.to_string(),
                bytes_done: 0,
                bytes_total: 0,
                done,
            },
        );
    };

    let mut result = OpResult::default();
    let mut current = 0u64;
    for source in &sources {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            result.cancelled = true;
            break;
        }
        current += 1;
        emit(current, source, false);

        let outcome: AppResult<Option<String>> = async {
            let Some(name) = path_file_name(source) else {
                return Err(AppError::new("INVALID_PATH", "invalid source path"));
            };
            let Some(is_dir) = source_is_dir(source).await? else {
                return Err(AppError::new("NOT_FOUND", "source not found"));
            };

            if kind == "move" && transfer_same_parent(source, &dest_dir) {
                result.skipped.push(source.clone());
                return Ok(None);
            }

            let mut chosen = unique_transfer_name(&name, is_dir, 0);
            let mut dest_path = join_dest_path(&dest_dir, &chosen)?;
            let exists = transfer_dest_exists(&dest_path).await?;
            if exists {
                match policy.as_str() {
                    "skip" => {
                        result.skipped.push(source.clone());
                        return Ok(None);
                    }
                    "overwrite" => {
                        // 覆蓋前先確認不會覆蓋來源本身
                        if transfer_dest_inside_source(source, &dest_path) {
                            return Err(AppError::new(
                                "INVALID_INPUT",
                                "cannot overwrite a folder that contains the source",
                            ));
                        }
                        transfer_remove_dest(&dest_path).await?;
                    }
                    _ => {
                        let mut index = 1u32;
                        loop {
                            chosen = unique_transfer_name(&name, is_dir, index);
                            dest_path = join_dest_path(&dest_dir, &chosen)?;
                            if !transfer_dest_exists(&dest_path).await? {
                                break;
                            }
                            index += 1;
                        }
                    }
                }
            }

            if transfer_dest_inside_source(source, &dest_path) {
                return Err(AppError::new(
                    "INVALID_INPUT",
                    "cannot copy or move a directory into itself",
                ));
            }

            // 同一 SFTP 位置的搬移直接用 rename（快很多且不搬資料）
            if kind == "move" && is_sftp_path(source) && is_sftp_path(&dest_path) {
                if let (Ok(sp), Ok(dp)) = (parse_path(source), parse_path(&dest_path))
                    && sp.key == dp.key
                {
                    rename_remote(source, &dest_path).await?;
                    return Ok(Some(dest_path));
                }
            }

            copy_transfer_entry(source, &dest_path, is_dir, &cancel).await?;
            if kind == "move" {
                remove_transfer_source(source).await?;
            }
            Ok(Some(dest_path))
        }
        .await;

        match outcome {
            Ok(Some(dest)) => {
                result.succeeded.push(source.clone());
                result.destinations.push(dest);
            }
            Ok(None) => {}
            Err(err) if err.code == "CANCELLED" => {
                result.cancelled = true;
                break;
            }
            Err(err) => result.failed.push(Failure {
                path: source.clone(),
                code: err.code,
                message: err.message,
            }),
        }
    }

    emit(if result.cancelled { current } else { total }, "", true);
    cancels.lock().unwrap().remove(&op_id);
    Ok(result)
}

#[allow(dead_code)]
async fn _unused(conn: &SharedConn, remote: &str) -> Option<bool> {
    remote_stat(conn, remote).await
}
