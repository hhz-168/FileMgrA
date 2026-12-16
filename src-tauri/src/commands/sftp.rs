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
}

struct SftpConn {
    sftp: SftpSession,
    handle: russh::client::Handle<SftpHandler>,
}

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
    let mut authed = false;
    let mut password_failed = false;

    if let Some(password) = target.password.as_deref().filter(|p| !p.is_empty()) {
        match handle.authenticate_password(&username, password).await {
            Ok(result) if result.success() => authed = true,
            Ok(_) => password_failed = true,
            Err(_) => password_failed = true,
        }
    }

    if !authed {
        let rsa_hash = handle
            .best_supported_rsa_hash()
            .await
            .ok()
            .flatten()
            .flatten();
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
        for key_path in keys {
            let Ok(key) = load_secret_key(&key_path, None) else {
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

    let channel = handle
        .channel_open_session()
        .await
        .map_err(map_russh_error)?;
    channel
        .request_subsystem(true, "sftp")
        .await
        .map_err(map_russh_error)?;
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

    Ok(SftpConn { sftp, handle })
}

async fn conn_for(key: &str) -> AppResult<SharedConn> {
    if let Some(conn) = conns().lock().await.get(key).cloned() {
        return Ok(conn);
    }
    let target = targets()
        .lock()
        .unwrap()
        .get(key)
        .cloned()
        .ok_or_else(|| AppError::new("NOT_FOUND", format!("SFTP 位置尚未連線：{key}")))?;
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
    guard.insert(
        key,
        SftpTarget {
            host: parts.host,
            port: parts.port,
            username: parts.username,
            password: existing_password,
        },
    );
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
    let password = password
        .filter(|p| !p.is_empty())
        .or(existing_password);
    let target = SftpTarget {
        host: parts.host.clone(),
        port: parts.port,
        username: parts.username.clone(),
        password,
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
    if let Err(err) = conn.sftp.metadata(&parts.remote).await {
        let app_err = map_sftp_error(err);
        return Err(app_err);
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
        let read_dir = guard
            .sftp
            .read_dir(&parsed.remote)
            .await
            .map_err(map_sftp_error)?;
        let mut entries: Vec<DirEntryInfo> = Vec::new();
        let mut truncated = false;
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
                if let Ok(target) = guard.sftp.metadata(&child_remote).await {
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
        if guard.sftp.metadata(&child_remote).await.is_ok() {
            return Err(AppError::new("ALREADY_EXISTS", "already exists")
                .with_params(serde_json::json!({ "name": name })));
        }
        guard
            .sftp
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
        guard
            .sftp
            .symlink_metadata(&parsed.remote)
            .await
            .map_err(map_sftp_error)?;
        if guard.sftp.symlink_metadata(&dest_remote).await.is_ok() {
            return Err(AppError::new("ALREADY_EXISTS", "already exists")
                .with_params(serde_json::json!({ "name": new_name })));
        }
        guard
            .sftp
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

pub async fn remove_any(path: &str) -> AppResult<()> {
    let parsed = parse_path(path)?;
    let conn = conn_for(&parsed.key).await?;
    let guard = conn.lock().await;
    let result: AppResult<()> = async {
        let meta = guard
            .sftp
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
                    .sftp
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
                    .sftp
                    .remove_file(&file)
                    .await
                    .map_err(map_sftp_error)?;
            }
            for dir in dirs.into_iter().rev() {
                guard
                    .sftp
                    .remove_dir(&dir)
                    .await
                    .map_err(map_sftp_error)?;
            }
        } else {
            guard
                .sftp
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
            if let Ok(meta) = guard.sftp.symlink_metadata(&dest_remote).await {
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
        let link_meta = guard
            .sftp
            .symlink_metadata(&parsed.remote)
            .await
            .map_err(map_sftp_error)?;
        let is_symlink = link_meta.is_symlink();
        let link_target = if is_symlink {
            guard.sftp.read_link(&parsed.remote).await.ok()
        } else {
            None
        };
        let meta = if is_symlink {
            guard
                .sftp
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
        let meta = guard
            .sftp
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
            let Ok(entries) = guard.sftp.read_dir(&dir).await else {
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
        let mut file = guard
            .sftp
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

pub async fn remote_size(path: &str) -> AppResult<u64> {
    let parsed = parse_path(path)?;
    let conn = conn_for(&parsed.key).await?;
    let guard = conn.lock().await;
    let result: AppResult<u64> = async {
        let meta = guard
            .sftp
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

    let conn = conn_for(&parsed.key).await?;
    let guard = conn.lock().await;
    let result: AppResult<PathBuf> = async {
        let mut remote = guard
            .sftp
            .open_with_flags(&parsed.remote, OpenFlags::READ)
            .await
            .map_err(map_sftp_error)?;
        let mut local = std::fs::File::create(&local_path)
            .map_err(|err| AppError::from_io(&err, Some(&local_path)))?;
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let n = remote
                .read(&mut buf)
                .await
                .map_err(map_io_error)?;
            if n == 0 {
                break;
            }
            use std::io::Write;
            local
                .write_all(&buf[..n])
                .map_err(|err| AppError::from_io(&err, Some(&local_path)))?;
        }
        use std::io::Write;
        local.flush().ok();
        let _ = remote.shutdown().await;
        Ok(local_path.clone())
    }
    .await;
    drop(guard);
    if let Err(err) = &result {
        invalidate_if_network(&parsed.key, err).await;
    }
    result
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
    match guard.sftp.symlink_metadata(remote).await {
        Ok(meta) => Some(meta.is_dir() && !meta.is_symlink()),
        Err(_) => None,
    }
}

pub async fn remote_exists(path: &str) -> AppResult<bool> {
    let parsed = parse_path(path)?;
    let conn = conn_for(&parsed.key).await?;
    let guard = conn.lock().await;
    let res = guard.sftp.symlink_metadata(&parsed.remote).await;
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
    guard
        .sftp
        .create_dir(remote)
        .await
        .map_err(map_sftp_error)
}

async fn sftp_remove_file(conn: &SharedConn, remote: &str) -> AppResult<()> {
    let guard = conn.lock().await;
    guard
        .sftp
        .remove_file(remote)
        .await
        .map_err(map_sftp_error)
}

async fn sftp_remove_dir(conn: &SharedConn, remote: &str) -> AppResult<()> {
    let guard = conn.lock().await;
    guard
        .sftp
        .remove_dir(remote)
        .await
        .map_err(map_sftp_error)
}

pub async fn remove_remote_entry(conn: &SharedConn, remote: &str) -> AppResult<()> {
    let meta = {
        let guard = conn.lock().await;
        guard
            .sftp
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
                    .sftp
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
    let res = guard
        .sftp
        .rename(&from_p.remote, &to_p.remote)
        .await
        .map_err(map_sftp_error);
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
        let mut remote = guard
            .sftp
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
            use std::io::Write;
            local
                .write_all(&buf[..n])
                .map_err(|err| AppError::from_io(&err, Some(local_path)))?;
            total += n as u64;
        }
        use std::io::Write;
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
        let mut local = std::fs::File::open(local_path)
            .map_err(|err| AppError::from_io(&err, Some(local_path)))?;
        let mut remote = guard
            .sftp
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
    if src.key == dest.key {
        // 同一條連線：鎖一次即可避免死鎖
        let guard = src_conn.lock().await;
        let result: AppResult<u64> = async {
            let mut reader = guard
                .sftp
                .open_with_flags(&src.remote, OpenFlags::READ)
                .await
                .map_err(map_sftp_error)?;
            let mut writer = guard
                .sftp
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
                .sftp
                .open_with_flags(&src.remote, OpenFlags::READ)
                .await
                .map_err(map_sftp_error)?;
            let mut writer = dest_guard
                .sftp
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
        let entries = guard
            .sftp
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
    match guard.sftp.symlink_metadata(&parsed.remote).await {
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
    for part in parts.drain(..) {
        current.push('/');
        current.push_str(part);
        if guard.sftp.symlink_metadata(&current).await.is_ok() {
            continue;
        }
        guard
            .sftp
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
