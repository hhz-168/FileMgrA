use crate::config::read_json;
use crate::config::write_json;
use crate::error::{AppError, AppResult};
use crate::models::{NetworkLocation, NetworkLocationInput};
use crate::util::unique_id;
use tauri::AppHandle;

const NETWORK_FILE: &str = "network.json";

#[tauri::command]
pub fn list_network_locations(app: AppHandle) -> Vec<NetworkLocation> {
    let list = read_json::<Vec<NetworkLocation>>(&app, NETWORK_FILE);
    for location in &list {
        if location.kind.eq_ignore_ascii_case("sftp") {
            crate::commands::sftp::register_location(location);
        }
    }
    list
}

#[tauri::command]
pub fn save_network_location(
    app: AppHandle,
    input: NetworkLocationInput,
) -> AppResult<NetworkLocation> {
    let kind = input.kind.trim().to_lowercase();
    if kind != "smb" && kind != "webdav" && kind != "sftp" {
        return Err(AppError::new("INVALID_INPUT", "kind must be smb, webdav or sftp"));
    }
    let address = input
        .address
        .trim()
        .trim_end_matches(['/', '\\'])
        .to_string();
    if address.is_empty() {
        return Err(AppError::new("INVALID_INPUT", "address is empty"));
    }
    let name = {
        let n = input.name.trim().to_string();
        if n.is_empty() { address.clone() } else { n }
    };
    let username = input
        .username
        .map(|u| u.trim().to_string())
        .filter(|u| !u.is_empty());
    let auth_method = input
        .auth_method
        .as_deref()
        .map(|m| m.trim().to_lowercase())
        .filter(|m| m == "password" || m == "key");
    let key_path = input
        .key_path
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty());
    let remember_password = if kind == "sftp" {
        input.remember_password.filter(|v| *v)
    } else {
        None
    };

    let mut list: Vec<NetworkLocation> = read_json(&app, NETWORK_FILE);
    let old_location = input
        .id
        .as_deref()
        .and_then(|id| list.iter().find(|item| item.id == id))
        .cloned();
    let saved = if let Some(id) = input.id.filter(|id| !id.trim().is_empty()) {
        if let Some(existing) = list.iter_mut().find(|item| item.id == id) {
            existing.name = name;
            existing.kind = kind;
            existing.address = address;
            existing.username = username;
            existing.auth_method = auth_method;
            existing.key_path = key_path;
            existing.remember_password = remember_password;
            existing.clone()
        } else {
            let mut id = id;
            while list.iter().any(|item| item.id == id) {
                id.push('x');
            }
            let loc = NetworkLocation {
                id,
                name,
                kind,
                address,
                username,
                auth_method,
                key_path,
                remember_password,
            };
            list.push(loc.clone());
            loc
        }
    } else {
        let mut id = unique_id("net");
        while list.iter().any(|item| item.id == id) {
            id.push('x');
        }
        let loc = NetworkLocation {
            id,
            name,
            kind,
            address,
            username,
            auth_method,
            key_path,
            remember_password,
        };
        list.push(loc.clone());
        loc
    };
    write_json(&app, NETWORK_FILE, &list)?;
    if let Some(old) = old_location {
        crate::commands::sftp::unregister_location(&old);
    }
    if saved.kind == "sftp" {
        crate::commands::sftp::register_location(&saved);
    }
    Ok(saved)
}

#[tauri::command]
pub fn delete_network_location(app: AppHandle, id: String) -> AppResult<()> {
    let mut list: Vec<NetworkLocation> = read_json(&app, NETWORK_FILE);
    if let Some(old) = list.iter().find(|item| item.id == id).cloned() {
        crate::commands::sftp::unregister_location(&old);
    }
    let before = list.len();
    list.retain(|item| item.id != id);
    if list.len() == before {
        return Err(AppError::new("NOT_FOUND", "network location not found"));
    }
    write_json(&app, NETWORK_FILE, &list)
}

fn smb_rest(address: &str) -> String {
    let mut rest = address.trim();
    if rest.len() >= 6 && rest[..6].eq_ignore_ascii_case("smb://") {
        rest = &rest[6..];
    }
    let rest = rest.trim_start_matches(['/', '\\']);
    match rest.rfind('@') {
        Some(index) => rest[index + 1..].to_string(),
        None => rest.to_string(),
    }
}

fn smb_parts(address: &str) -> (String, Vec<String>) {
    let cleaned = smb_rest(address).replace('\\', "/");
    let mut parts = cleaned
        .split('/')
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    let host = parts.next().unwrap_or_default();
    let shares: Vec<String> = parts.collect();
    (host, shares)
}

#[cfg_attr(windows, allow(dead_code))]
fn smb_share_name(address: &str) -> String {
    smb_parts(address).1.last().cloned().unwrap_or_default()
}

#[cfg_attr(windows, allow(dead_code))]
fn smb_uri(location: &NetworkLocation) -> String {
    let (host, shares) = smb_parts(&location.address);
    let user = location.username.as_deref().map(|u| u.trim()).unwrap_or("");
    let host_part = if user.is_empty() {
        host
    } else {
        format!("{user}@{host}")
    };
    let mut uri = format!("smb://{host_part}");
    for share in shares {
        uri.push('/');
        uri.push_str(&share);
    }
    uri
}

struct WebDavParts {
    scheme: String,
    #[cfg_attr(windows, allow(dead_code))]
    authority: String,
    #[allow(dead_code)]
    host: String,
    path: String,
}

fn webdav_parts(address: &str) -> AppResult<WebDavParts> {
    let address = address.trim();
    let lower = address.to_lowercase();
    let full = if lower.starts_with("http://") || lower.starts_with("https://") {
        address.to_string()
    } else {
        format!("https://{address}")
    };
    let (scheme, rest) = full
        .split_once("://")
        .ok_or_else(|| AppError::new("INVALID_INPUT", "invalid webdav address"))?;
    let (authority_raw, path) = match rest.find('/') {
        Some(index) => (&rest[..index], rest[index + 1..].to_string()),
        None => (rest, String::new()),
    };
    if authority_raw.is_empty() {
        return Err(AppError::new("INVALID_INPUT", "invalid webdav address"));
    }
    let authority = authority_raw.to_string();
    let host_no_user = authority_raw
        .rsplit('@')
        .next()
        .unwrap_or(authority_raw)
        .to_string();
    let host = host_no_user
        .split(':')
        .next()
        .unwrap_or(&host_no_user)
        .to_string();
    Ok(WebDavParts {
        scheme: scheme.to_lowercase(),
        authority,
        host,
        path: path.trim_matches('/').to_string(),
    })
}

#[cfg_attr(windows, allow(dead_code))]
fn webdav_uri(location: &NetworkLocation) -> AppResult<String> {
    let parts = webdav_parts(&location.address)?;
    let user = location.username.as_deref().map(|u| u.trim()).unwrap_or("");
    let authority = if !user.is_empty() && !parts.authority.contains('@') {
        format!("{user}@{}", parts.authority)
    } else {
        parts.authority.clone()
    };
    let mut uri = format!("{}://{}", parts.scheme, authority);
    if !parts.path.is_empty() {
        uri.push('/');
        uri.push_str(&parts.path);
    }
    Ok(uri)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn webdav_gio_uri(location: &NetworkLocation) -> AppResult<String> {
    let uri = webdav_uri(location)?;
    if let Some(rest) = uri.strip_prefix("https://") {
        Ok(format!("davs://{rest}"))
    } else if let Some(rest) = uri.strip_prefix("http://") {
        Ok(format!("dav://{rest}"))
    } else {
        Ok(uri)
    }
}

#[cfg(target_os = "macos")]
fn mount_macos_volume(uri: &str, expected_name: &str) -> AppResult<String> {
    let escaped = uri.replace('\\', "\\\\").replace('"', "\\\"");
    let script = format!("mount volume \"{escaped}\"");
    let output = std::process::Command::new("osascript")
        .arg("-e")
        .arg(&script)
        .output()
        .map_err(|err| AppError::new("MOUNT_FAILED", err.to_string()))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(AppError::new(
            "MOUNT_FAILED",
            if stderr.is_empty() {
                "mount failed".to_string()
            } else {
                stderr
            },
        ));
    }
    let stdout = String::from_utf8_lossy(&output.stdout)
        .trim()
        .trim_matches('"')
        .trim()
        .to_string();

    let mut candidates = Vec::new();
    if stdout.starts_with('/') {
        candidates.push(std::path::PathBuf::from(&stdout));
    }
    if !stdout.is_empty() && !stdout.contains('/') {
        candidates.push(std::path::Path::new("/Volumes").join(&stdout));
    }
    if !expected_name.is_empty() {
        candidates.push(std::path::Path::new("/Volumes").join(expected_name));
    }
    for candidate in &candidates {
        if candidate.is_dir() {
            return Ok(candidate.to_string_lossy().into_owned());
        }
    }
    if !expected_name.is_empty()
        && let Ok(entries) = std::fs::read_dir("/Volumes")
    {
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if path.is_dir() && name.eq_ignore_ascii_case(expected_name) {
                return Ok(path.to_string_lossy().into_owned());
            }
        }
    }
    if stdout.starts_with('/') {
        return Ok(stdout);
    }
    Err(AppError::new(
        "MOUNT_FAILED",
        format!("mounted but volume path is unknown ({stdout})"),
    ))
}

#[cfg(target_os = "macos")]
fn mount_impl(app: &AppHandle, location: &NetworkLocation) -> AppResult<String> {
    match location.kind.as_str() {
        "smb" => {
            let uri = smb_uri(location);
            mount_macos_volume(&uri, &smb_share_name(&location.address))
        }
        _ => {
            let uri = webdav_uri(location)?;
            let tool = std::path::Path::new("/sbin/mount_webdav");
            if tool.exists() {
                let mount_dir = crate::config::config_dir(app)?
                    .join("mounts")
                    .join(&location.id);
                std::fs::create_dir_all(&mount_dir)
                    .map_err(|err| AppError::from_io(&err, Some(&mount_dir)))?;
                let output = std::process::Command::new(tool)
                    .arg(&uri)
                    .arg(&mount_dir)
                    .output()
                    .map_err(|err| AppError::new("MOUNT_FAILED", err.to_string()))?;
                if output.status.success() {
                    return Ok(mount_dir.to_string_lossy().into_owned());
                }
                let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
                if let Ok(path) = mount_macos_volume(&uri, "") {
                    return Ok(path);
                }
                return Err(AppError::new(
                    "MOUNT_FAILED",
                    if stderr.is_empty() {
                        "mount_webdav failed".to_string()
                    } else {
                        stderr
                    },
                ));
            }
            mount_macos_volume(&uri, "")
        }
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn mount_impl(_app: &AppHandle, location: &NetworkLocation) -> AppResult<String> {
    let (uri, host, smb) = match location.kind.as_str() {
        "smb" => {
            let (host, _) = smb_parts(&location.address);
            (smb_uri(location), host, true)
        }
        _ => {
            let parts = webdav_parts(&location.address)?;
            (webdav_gio_uri(location)?, parts.host, false)
        }
    };
    let output = std::process::Command::new("gio")
        .arg("mount")
        .arg(&uri)
        .output()
        .map_err(|err| AppError::new("MOUNT_FAILED", format!("gio: {err}")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        return Err(AppError::new(
            "MOUNT_FAILED",
            if !stderr.is_empty() { stderr } else { stdout },
        ));
    }

    // 先嘗試 gio info 取得掛載點
    if let Ok(info) = std::process::Command::new("gio")
        .args(["info", "-a", "unix::mountpoint", &uri])
        .output()
    {
        if info.status.success() {
            let text = String::from_utf8_lossy(&info.stdout);
            for line in text.lines() {
                if let Some(rest) = line.trim().strip_prefix("unix::mountpoint:") {
                    let p = rest.trim();
                    if std::path::Path::new(p).is_dir() {
                        return Ok(p.to_string());
                    }
                }
            }
        }
    }

    // 後備：掃描 gvfs 目錄
    let runtime_dir = std::env::var("XDG_RUNTIME_DIR")
        .ok()
        .map(std::path::PathBuf::from);
    let base = match runtime_dir {
        Some(dir) => dir.join("gvfs"),
        None => {
            let uid = std::process::Command::new("id")
                .arg("-u")
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .unwrap_or_else(|| "1000".to_string());
            std::path::PathBuf::from(format!("/run/user/{uid}/gvfs"))
        }
    };
    let mut best: Option<(std::time::SystemTime, std::path::PathBuf)> = None;
    if let Ok(entries) = std::fs::read_dir(&base) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let path = entry.path();
            if !path.is_dir() || host.is_empty() {
                continue;
            }
            let host_matches = if smb {
                name.contains(&format!("server={host}"))
            } else {
                name.contains(&format!("host={host}")) || name.contains(&host)
            };
            if host_matches {
                let modified = entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(std::time::UNIX_EPOCH);
                if best.as_ref().map(|(t, _)| modified > *t).unwrap_or(true) {
                    best = Some((modified, path));
                }
            }
        }
    }
    if let Some((_, path)) = best {
        return Ok(path.to_string_lossy().into_owned());
    }
    Err(AppError::new(
        "MOUNT_FAILED",
        format!("mounted but mount point not found ({uri})"),
    ))
}

/// Windows：透過 `NetShareEnum` 列舉遠端伺服器的磁碟共用資料夾
/// （`\\host` 本身無法用一般檔案 API 列出，需走網路管理 API）。
#[cfg(windows)]
pub(crate) fn windows_list_shares(host: &str) -> AppResult<Vec<(String, String)>> {
    use windows::Win32::NetworkManagement::NetManagement::NetApiBufferFree;
    use windows::Win32::Storage::FileSystem::{
        NetShareEnum, SHARE_INFO_1, STYPE_DISKTREE, STYPE_MASK, STYPE_SPECIAL,
    };
    use windows::core::PCWSTR;

    let server = format!("\\\\{}", host.trim_start_matches(['\\', '/']));
    if server == "\\\\" {
        return Err(AppError::new("INVALID_INPUT", "invalid smb host"));
    }
    let wide: Vec<u16> = server.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let mut buf: *mut u8 = std::ptr::null_mut();
        let mut read = 0u32;
        let mut total = 0u32;
        let mut resume = 0u32;
        // level 1: SHARE_INFO_1；ERROR_MORE_DATA = 234 時仍可讀取已填入的部分
        let status = NetShareEnum(
            PCWSTR(wide.as_ptr()),
            1,
            &mut buf,
            u32::MAX,
            &mut read,
            &mut total,
            Some(&mut resume),
        );
        if status != 0 && status != 234 {
            return Err(AppError::new(
                "MOUNT_FAILED",
                format!("無法連線到 {}（Win32 錯誤碼 {}）", server, status),
            ));
        }
        let mut shares = Vec::new();
        if !buf.is_null() && read > 0 {
            let items = std::slice::from_raw_parts(buf as *const SHARE_INFO_1, read as usize);
            for item in items {
                let stype = item.shi1_type.0;
                // 只列出磁碟共用，隱藏 IPC$/print$/系統管理共用
                if stype & STYPE_MASK.0 != STYPE_DISKTREE.0 {
                    continue;
                }
                if stype & STYPE_SPECIAL.0 != 0 {
                    continue;
                }
                let name = item.shi1_netname.to_string().unwrap_or_default();
                if name.is_empty() {
                    continue;
                }
                let remark = if item.shi1_remark.0.is_null() {
                    String::new()
                } else {
                    item.shi1_remark.to_string().unwrap_or_default()
                };
                shares.push((name, remark));
            }
        }
        if !buf.is_null() {
            NetApiBufferFree(Some(buf as *const core::ffi::c_void));
        }
        shares.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
        Ok(shares)
    }
}

#[cfg(windows)]
fn mount_impl(_app: &AppHandle, location: &NetworkLocation) -> AppResult<String> {
    match location.kind.as_str() {
        "smb" => {
            let (host, shares) = smb_parts(&location.address);
            if host.is_empty() {
                return Err(AppError::new("INVALID_INPUT", "invalid smb address"));
            }
            if shares.is_empty() {
                // 只給了主機位址（例如 \\192.168.8.8 或 smb://192.168.8.8）：
                // 先確認可連線，之後開啟 \\host 會列出所有共用資料夾。
                windows_list_shares(&host)?;
                return Ok(format!("\\\\{}", host));
            }
            Ok(format!("\\\\{}\\{}", host, shares.join("\\")))
        }
        _ => {
            let parts = webdav_parts(&location.address)?;
            let ssl = if parts.scheme == "https" { "@SSL" } else { "" };
            let mut unc = format!("\\\\{}{}\\DavWWWRoot", parts.host, ssl);
            if !parts.path.is_empty() {
                unc.push('\\');
                unc.push_str(&parts.path.replace('/', "\\"));
            }
            Ok(unc)
        }
    }
}

#[tauri::command]
pub async fn mount_network_location(
    app: AppHandle,
    location: NetworkLocation,
    password: Option<String>,
) -> AppResult<String> {
    if location.kind.eq_ignore_ascii_case("sftp") {
        return crate::commands::sftp::mount(&location, password).await;
    }
    let _ = password;
    tauri::async_runtime::spawn_blocking(move || mount_impl(&app, &location))
        .await
        .map_err(|err| AppError::new("TASK_ERROR", err.to_string()))?
}

#[tauri::command]
pub async fn unmount_network_location(
    location: NetworkLocation,
    mount_path: String,
) -> AppResult<()> {
    if location.kind.eq_ignore_ascii_case("sftp") {
        return crate::commands::sftp::unmount(&location).await;
    }
    tauri::async_runtime::spawn_blocking(move || {
        #[cfg(target_os = "macos")]
        {
            let _ = &location;
            let diskutil = std::process::Command::new("diskutil")
                .args(["unmount", &mount_path])
                .output();
            if let Ok(out) = diskutil
                && out.status.success()
            {
                return Ok(());
            }
            let out = std::process::Command::new("umount")
                .arg(&mount_path)
                .output()
                .map_err(|err| AppError::new("UNMOUNT_FAILED", err.to_string()))?;
            if out.status.success() {
                return Ok(());
            }
            Err(AppError::new(
                "UNMOUNT_FAILED",
                String::from_utf8_lossy(&out.stderr).trim().to_string(),
            ))
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let _ = &mount_path;
            let uri = match location.kind.as_str() {
                "smb" => smb_uri(&location),
                _ => webdav_gio_uri(&location)?,
            };
            let out = std::process::Command::new("gio")
                .args(["mount", "-u", &uri])
                .output()
                .map_err(|err| AppError::new("UNMOUNT_FAILED", err.to_string()))?;
            if out.status.success() {
                return Ok(());
            }
            let out2 = std::process::Command::new("fusermount")
                .args(["-u", &mount_path])
                .output();
            if let Ok(o) = out2 {
                if o.status.success() {
                    return Ok(());
                }
            }
            return Err(AppError::new(
                "UNMOUNT_FAILED",
                String::from_utf8_lossy(&out.stderr).trim().to_string(),
            ));
        }
        #[cfg(windows)]
        {
            let _ = (&location, &mount_path);
            Ok(())
        }
    })
    .await
    .map_err(|err| AppError::new("TASK_ERROR", err.to_string()))?
}
