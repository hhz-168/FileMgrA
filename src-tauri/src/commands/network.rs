use crate::config::read_json;
use crate::config::write_json;
use crate::error::{AppError, AppResult};
use crate::models::{NetworkLocation, NetworkLocationInput};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::AppHandle;

const NETWORK_FILE: &str = "network.json";

fn now_id() -> String {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    format!("net-{ms}")
}

#[tauri::command]
pub fn list_network_locations(app: AppHandle) -> Vec<NetworkLocation> {
    read_json::<Vec<NetworkLocation>>(&app, NETWORK_FILE)
}

#[tauri::command]
pub fn save_network_location(
    app: AppHandle,
    input: NetworkLocationInput,
) -> AppResult<NetworkLocation> {
    let kind = input.kind.trim().to_lowercase();
    if kind != "smb" && kind != "webdav" {
        return Err(AppError::new("INVALID_INPUT", "kind must be smb or webdav"));
    }
    let address = input.address.trim().trim_end_matches('/').to_string();
    if address.is_empty() {
        return Err(AppError::new("INVALID_INPUT", "address is empty"));
    }
    let name = {
        let n = input.name.trim().to_string();
        if n.is_empty() {
            address.clone()
        } else {
            n
        }
    };
    let username = input
        .username
        .map(|u| u.trim().to_string())
        .filter(|u| !u.is_empty());

    let mut list: Vec<NetworkLocation> = read_json(&app, NETWORK_FILE);
    let saved = if let Some(id) = input.id.filter(|id| !id.trim().is_empty()) {
        if let Some(existing) = list.iter_mut().find(|item| item.id == id) {
            existing.name = name;
            existing.kind = kind;
            existing.address = address;
            existing.username = username;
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
            };
            list.push(loc.clone());
            loc
        }
    } else {
        let mut id = now_id();
        while list.iter().any(|item| item.id == id) {
            id.push('x');
        }
        let loc = NetworkLocation {
            id,
            name,
            kind,
            address,
            username,
        };
        list.push(loc.clone());
        loc
    };
    write_json(&app, NETWORK_FILE, &list)?;
    Ok(saved)
}

#[tauri::command]
pub fn delete_network_location(app: AppHandle, id: String) -> AppResult<()> {
    let mut list: Vec<NetworkLocation> = read_json(&app, NETWORK_FILE);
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

fn smb_share_name(address: &str) -> String {
    smb_parts(address).1.last().cloned().unwrap_or_default()
}

fn smb_uri(location: &NetworkLocation) -> String {
    let (host, shares) = smb_parts(&location.address);
    let user = location
        .username
        .as_deref()
        .map(|u| u.trim())
        .unwrap_or("");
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

fn webdav_uri(location: &NetworkLocation) -> AppResult<String> {
    let parts = webdav_parts(&location.address)?;
    let user = location
        .username
        .as_deref()
        .map(|u| u.trim())
        .unwrap_or("");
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
    if !expected_name.is_empty() {
        if let Ok(entries) = std::fs::read_dir("/Volumes") {
            for entry in entries.flatten() {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().to_string();
                if path.is_dir() && name.eq_ignore_ascii_case(expected_name) {
                    return Ok(path.to_string_lossy().into_owned());
                }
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
                let mount_dir = crate::config::config_dir(app)?.join("mounts").join(&location.id);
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
                    .unwrap_or(UNIX_EPOCH);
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

#[cfg(windows)]
fn mount_impl(_app: &AppHandle, location: &NetworkLocation) -> AppResult<String> {
    match location.kind.as_str() {
        "smb" => {
            let (host, shares) = smb_parts(&location.address);
            if host.is_empty() || shares.is_empty() {
                return Err(AppError::new("INVALID_INPUT", "invalid smb address"));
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
) -> AppResult<String> {
    tauri::async_runtime::spawn_blocking(move || mount_impl(&app, &location))
        .await
        .map_err(|err| AppError::new("TASK_ERROR", err.to_string()))?
}

#[tauri::command]
pub async fn unmount_network_location(
    location: NetworkLocation,
    mount_path: String,
) -> AppResult<()> {
    tauri::async_runtime::spawn_blocking(move || {
        #[cfg(target_os = "macos")]
        {
            let _ = &location;
            let diskutil = std::process::Command::new("diskutil")
                .args(["unmount", &mount_path])
                .output();
            if let Ok(out) = diskutil {
                if out.status.success() {
                    return Ok(());
                }
            }
            let out = std::process::Command::new("umount")
                .arg(&mount_path)
                .output()
                .map_err(|err| AppError::new("UNMOUNT_FAILED", err.to_string()))?;
            if out.status.success() {
                return Ok(());
            }
            return Err(AppError::new(
                "UNMOUNT_FAILED",
                String::from_utf8_lossy(&out.stderr).trim().to_string(),
            ));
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
