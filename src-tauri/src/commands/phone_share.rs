//! 分享給手機：單一目錄的臨時區網 HTTP server。
//!
//! 桌面端右鍵選目錄後啟動；手機掃 QR Code 開啟同一個 Svelte 前端
//! （phone 模式），透過本模組的 HTTP API 瀏覽、下載、上傳。
//! 安全邊界：隨機 token 在 URL path、只接受分享根目錄內的相對路徑、
//! canonicalize 後檢查邊界（擋 ../、絕對路徑與 symlink 跳出）、
//! 停止分享或取代 session 後舊 token 立即失效。

use crate::error::{AppError, AppResult};
use crate::models::ListFields;
use serde::Serialize;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::State;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

include!(concat!(env!("OUT_DIR"), "/phone_assets.rs"));

const MAX_HEADER_BYTES: usize = 64 * 1024;
const IO_CHUNK: usize = 64 * 1024;
const MAX_CONNECTIONS: usize = 64;
const HEADER_TIMEOUT: Duration = Duration::from_secs(10);
const IO_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneShareAddress {
    pub ip: String,
    pub interface_name: String,
    pub is_default: bool,
    pub is_vpn_like: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneShareInfo {
    pub root_path: String,
    pub root_name: String,
    pub port: u16,
    pub token: String,
    pub addresses: Vec<PhoneShareAddress>,
    pub default_ip: Option<String>,
    pub qr_svg: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneShareStatus {
    pub active: bool,
    pub root_name: Option<String>,
    pub port: Option<u16>,
    pub requests: u64,
    pub downloads: u64,
    pub uploads: u64,
    pub last_access_ms: Option<u64>,
}

struct SessionInner {
    token: String,
    root: PathBuf,
    root_name: String,
    locale: String,
    port: u16,
    active: Arc<AtomicBool>,
    requests: AtomicU64,
    downloads: AtomicU64,
    uploads: AtomicU64,
    last_access_ms: AtomicU64,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

#[derive(Default)]
pub struct PhoneShareState {
    session: Mutex<Option<Arc<SessionInner>>>,
    /// stop() 遞增；start 期間若被 stop（例如視窗先關閉），
    /// 尚未安裝的 session 不得在關閉後才啟動。
    generation: AtomicU64,
}

fn shutdown_session(session: &SessionInner) {
    session.active.store(false, Ordering::SeqCst);
    if let Ok(mut task) = session.task.lock() {
        if let Some(task) = task.take() {
            task.abort();
        }
    }
}

impl PhoneShareState {
    fn current(&self) -> Option<Arc<SessionInner>> {
        self.session.lock().ok().and_then(|guard| guard.clone())
    }

    fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    /// 原子安裝新 session 並停掉舊的；generation 已被 stop 推進時拒絕安裝。
    fn install(&self, session: Arc<SessionInner>, generation: u64) -> bool {
        let old = {
            let Ok(mut guard) = self.session.lock() else {
                return false;
            };
            if self.generation.load(Ordering::SeqCst) != generation {
                return false;
            }
            guard.replace(session)
        };
        if let Some(old) = old {
            shutdown_session(&old);
        }
        true
    }

    pub fn stop(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        let old = self.session.lock().ok().and_then(|mut guard| guard.take());
        if let Some(session) = old {
            shutdown_session(&session);
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn random_token() -> AppResult<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes)
        .map_err(|err| AppError::new("RANDOM_FAILED", err.to_string()))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn random_suffix() -> String {
    let mut bytes = [0u8; 8];
    if getrandom::fill(&mut bytes).is_err() {
        return format!("{}", now_ms());
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn is_remote_path(path: &str) -> bool {
    let trimmed = path.trim();
    let lower = trimmed.to_ascii_lowercase();
    // UNC 只在 Windows 是遠端路徑；Unix 的 // 仍是本機路徑。
    (cfg!(windows) && (trimmed.starts_with("\\\\") || trimmed.starts_with("//")))
        || lower.starts_with("sftp://")
        || lower.starts_with("smb://")
        || lower.starts_with("webdav://")
        || lower.starts_with("computer://")
}

fn validate_share_root(path: &str) -> AppResult<PathBuf> {
    if is_remote_path(path) {
        return Err(AppError::new(
            "PHONE_SHARE_REMOTE_UNSUPPORTED",
            "phone share only supports local folders",
        ));
    }
    let canonical = std::fs::canonicalize(path)
        .map_err(|err| AppError::from_io(&err, Some(Path::new(path))))?;
    if !canonical.is_dir() {
        return Err(AppError::new(
            "PHONE_SHARE_NOT_DIRECTORY",
            "phone share target is not a folder",
        ));
    }
    Ok(canonical)
}

fn root_display_name(root: &Path) -> String {
    root.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| root.to_string_lossy().into_owned())
}

fn is_vpn_like(name: &str, ip: Ipv4Addr) -> bool {
    let lower = name.to_ascii_lowercase();
    let name_hit = [
        "tailscale",
        "wireguard",
        "openvpn",
        "zerotier",
        "hamachi",
        "vpn",
        "wintun",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
        // macOS utun*、Linux tun*/tap*/wg*、PPP 撥號介面。
        || ["utun", "tun", "tap", "wg", "ppp", "ipsec"]
            .iter()
            .any(|prefix| lower.starts_with(prefix));
    // 100.64.0.0/10 是 CGNAT 區段，Tailscale 預設使用此區段。
    let cgnat = ip.octets()[0] == 100 && (64..=127).contains(&ip.octets()[1]);
    name_hit || cgnat
}

/// 預設位址評分（越小越優先）：實體區網介面優先，Docker/VM 橋接等
/// 虛擬介面排後。主路由判定不到（無外網）時避免預設選到 docker0。
fn address_score(name: &str, ip: Ipv4Addr) -> i32 {
    let lower = name.to_ascii_lowercase();
    let mut score = 0;
    if ["docker", "virbr", "veth", "vmnet", "vboxnet", "awdl", "llw", "bridge", "hyper-v", "vethernet"]
        .iter()
        .any(|needle| lower.contains(needle))
    {
        score += 40;
    }
    // macOS en*、Linux eth*/enp*/ens*/eno*/wlan*/wlp*/wl*、Windows Wi-Fi/Ethernet。
    if ["en", "eth", "wlan", "wlp", "wl", "wi-fi", "wifi", "ethernet"]
        .iter()
        .any(|prefix| lower.starts_with(prefix))
    {
        score -= 20;
    }
    if ip.is_private() {
        score -= 10;
    }
    score
}

fn primary_route_ip() -> Option<Ipv4Addr> {
    // UDP connect 不送封包，只讓 OS 選出往外網的介面位址（主介面/gateway）。
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) => Some(ip),
        IpAddr::V6(_) => None,
    }
}

fn list_addresses() -> Vec<PhoneShareAddress> {
    let primary = primary_route_ip();
    let mut seen: Vec<(String, Ipv4Addr)> = Vec::new();
    if let Ok(interfaces) = if_addrs::get_if_addrs() {
        for iface in interfaces {
            if iface.is_loopback() {
                continue;
            }
            let IpAddr::V4(ip) = iface.ip() else {
                continue;
            };
            if ip.is_loopback() || ip.is_link_local() || ip.is_unspecified() || ip.is_multicast() {
                continue;
            }
            if seen.iter().any(|(_, existing)| *existing == ip) {
                continue;
            }
            seen.push((iface.name.clone(), ip));
        }
    }
    if seen.is_empty() {
        if let Some(ip) = primary {
            seen.push(("default".to_string(), ip));
        }
    }

    let mut addresses: Vec<PhoneShareAddress> = seen
        .into_iter()
        .map(|(name, ip)| PhoneShareAddress {
            ip: ip.to_string(),
            is_vpn_like: is_vpn_like(&name, ip),
            interface_name: name,
            is_default: false,
        })
        .collect();

    // 預設選主介面；若主介面是 VPN-like 且另有一般區網位址，改選區網位址，
    // 避免手機在同 Wi-Fi 卻連到 Tailscale/VPN 位址。
    let default_ip = primary
        .filter(|ip| addresses.iter().any(|addr| addr.ip == ip.to_string()))
        .filter(|ip| {
            let vpn = addresses
                .iter()
                .find(|addr| addr.ip == ip.to_string())
                .map(|addr| addr.is_vpn_like)
                .unwrap_or(false);
            !vpn || addresses.iter().all(|addr| addr.is_vpn_like)
        })
        .map(|ip| ip.to_string())
        .or_else(|| {
            addresses
                .iter()
                .filter(|addr| !addr.is_vpn_like)
                .min_by_key(|addr| {
                    address_score(
                        &addr.interface_name,
                        addr.ip.parse().unwrap_or(Ipv4Addr::UNSPECIFIED),
                    )
                })
                .map(|addr| addr.ip.clone())
        })
        .or_else(|| addresses.first().map(|addr| addr.ip.clone()));

    for addr in &mut addresses {
        addr.is_default = Some(&addr.ip) == default_ip.as_ref();
    }
    addresses.sort_by_key(|addr| {
        (
            !addr.is_default,
            addr.is_vpn_like,
            address_score(
                &addr.interface_name,
                addr.ip.parse().unwrap_or(Ipv4Addr::UNSPECIFIED),
            ),
        )
    });
    addresses
}

fn share_url(ip: &str, port: u16, token: &str) -> String {
    format!("http://{ip}:{port}/s/{token}/phone")
}

fn qr_svg_for(url: &str) -> Option<String> {
    let code = qrcode::QrCode::new(url.as_bytes()).ok()?;
    Some(
        code.render::<qrcode::render::svg::Color>()
            .min_dimensions(240, 240)
            .quiet_zone(true)
            .build(),
    )
}

#[tauri::command]
pub async fn start_phone_share(
    state: State<'_, PhoneShareState>,
    path: String,
    locale: Option<String>,
) -> AppResult<PhoneShareInfo> {
    let generation = state.generation();
    let root = validate_share_root(&path)?;
    let root_name = root_display_name(&root);
    let token = random_token()?;
    let listener = TcpListener::bind(SocketAddr::from(([0, 0, 0, 0], 0)))
        .await
        .map_err(|err| AppError::new("PHONE_SHARE_BIND_FAILED", err.to_string()))?;
    let port = listener
        .local_addr()
        .map_err(|err| AppError::new("PHONE_SHARE_BIND_FAILED", err.to_string()))?
        .port();

    let session = Arc::new(SessionInner {
        token: token.clone(),
        root: root.clone(),
        root_name: root_name.clone(),
        locale: locale.unwrap_or_else(|| "zh-TW".to_string()),
        port,
        active: Arc::new(AtomicBool::new(true)),
        requests: AtomicU64::new(0),
        downloads: AtomicU64::new(0),
        uploads: AtomicU64::new(0),
        last_access_ms: AtomicU64::new(0),
        task: Mutex::new(None),
    });

    let server_session = session.clone();
    let task = tokio::spawn(async move {
        serve(listener, server_session).await;
    });
    if let Ok(mut guard) = session.task.lock() {
        *guard = Some(task);
    }
    // 原子取代舊 session（舊 token 立即失效）；若 start 期間已被 stop
    // （視窗先關閉），拒絕安裝並關掉剛啟動的 server。
    if !state.install(session.clone(), generation) {
        shutdown_session(&session);
        return Err(AppError::new(
            "PHONE_SHARE_INACTIVE",
            "phone share was stopped while starting",
        ));
    }

    let addresses = list_addresses();
    let default_ip = addresses
        .iter()
        .find(|addr| addr.is_default)
        .map(|addr| addr.ip.clone());
    let qr_svg = default_ip
        .as_deref()
        .and_then(|ip| qr_svg_for(&share_url(ip, port, &token)));

    Ok(PhoneShareInfo {
        root_path: root.to_string_lossy().into_owned(),
        root_name,
        port,
        token,
        addresses,
        default_ip,
        qr_svg,
    })
}

#[tauri::command]
pub fn stop_phone_share(state: State<'_, PhoneShareState>) {
    state.stop();
}

#[tauri::command]
pub fn phone_share_status(state: State<'_, PhoneShareState>) -> PhoneShareStatus {
    match state.current() {
        Some(session) if session.active.load(Ordering::SeqCst) => PhoneShareStatus {
            active: true,
            root_name: Some(session.root_name.clone()),
            port: Some(session.port),
            requests: session.requests.load(Ordering::Relaxed),
            downloads: session.downloads.load(Ordering::Relaxed),
            uploads: session.uploads.load(Ordering::Relaxed),
            last_access_ms: match session.last_access_ms.load(Ordering::Relaxed) {
                0 => None,
                value => Some(value),
            },
        },
        _ => PhoneShareStatus {
            active: false,
            root_name: None,
            port: None,
            requests: 0,
            downloads: 0,
            uploads: 0,
            last_access_ms: None,
        },
    }
}

#[tauri::command]
pub fn phone_share_qr(state: State<'_, PhoneShareState>, ip: String) -> AppResult<Option<String>> {
    let session = state
        .current()
        .filter(|session| session.active.load(Ordering::SeqCst))
        .ok_or_else(|| AppError::new("PHONE_SHARE_INACTIVE", "phone share is not active"))?;
    // 只允許目前列出的介面位址，避免前端任意組 URL。
    if !list_addresses().iter().any(|addr| addr.ip == ip) {
        return Err(AppError::new(
            "PHONE_SHARE_BAD_ADDRESS",
            "address is not an available interface",
        ));
    }
    Ok(qr_svg_for(&share_url(&ip, session.port, &session.token)))
}

/// 把手機送來的相對路徑解析到分享根目錄內。
/// 拒絕絕對路徑、..、磁碟代號與 UNC；canonicalize 後必須仍在根目錄內，
/// 因此指向外部的 symlink 也會被擋下。
fn resolve_in_root(root: &Path, relative: &str) -> Result<PathBuf, HttpError> {
    // 契約：root 必須是 validate_share_root 產生的 canonical 路徑。
    // 若分享期間根目錄被改名並換成指向外部的 symlink/junction，
    // canonicalize(root) 會解析到外部，必須拒絕，不能跟著跳出去。
    // Windows verbatim 前綴（\\?\）只是形式差異，正規化後再比。
    fn normalize(path: &Path) -> PathBuf {
        let text = path.to_string_lossy();
        PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text))
    }
    let canonical_root = std::fs::canonicalize(root).map_err(|_| HttpError::not_found())?;
    if normalize(&canonical_root) != normalize(root) {
        return Err(HttpError::not_found());
    }
    let root = canonical_root;
    // 只去掉頭尾斜線，不 trim 空白：目錄名本身可能有前後空白。
    let relative = relative.strip_prefix('/').unwrap_or(relative);
    let relative = relative.strip_suffix('/').unwrap_or(relative);
    let mut candidate = root.clone();
    if !relative.is_empty() {
        for part in relative.split('/') {
            if part.is_empty() || part == "." {
                continue;
            }
            // 反斜線/冒號只在 Windows 是分隔符/磁碟代號；Unix 檔名可含這些字元。
            if part == ".."
                || part.chars().any(|ch| ch.is_control())
                || (cfg!(windows) && (part.contains('\\') || part.contains(':')))
            {
                return Err(HttpError::not_found());
            }
            candidate.push(part);
        }
    }
    for component in candidate.components() {
        if matches!(component, Component::ParentDir) {
            return Err(HttpError::not_found());
        }
    }
    let canonical = std::fs::canonicalize(&candidate).map_err(|_| HttpError::not_found())?;
    if canonical != root && !canonical.starts_with(&root) {
        return Err(HttpError::not_found());
    }
    Ok(canonical)
}

/// 上傳目標目錄必須存在且在根目錄內；檔名只取 basename 並消毒。
fn sanitize_upload_name(name: &str) -> Option<String> {
    // 只取 basename；反斜線只在 Windows 是路徑分隔符，Unix 檔名可含反斜線。
    let base = if cfg!(windows) {
        name.rsplit(['/', '\\']).next()?
    } else {
        name.rsplit('/').next()?
    };
    let base = if cfg!(windows) { base.trim() } else { base };
    if base.is_empty() || base == "." || base == ".." {
        return None;
    }
    // < > : " | ? * 與保留裝置名只在 Windows 不合法；Unix 上是正常檔名，不改名。
    let cleaned: String = base
        .chars()
        .map(|ch| {
            if ch.is_control()
                || (cfg!(windows) && matches!(ch, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
            {
                '_'
            } else {
                ch
            }
        })
        .collect();
    let cleaned = if cfg!(windows) {
        cleaned.trim().trim_end_matches(['.', ' ']).to_string()
    } else {
        cleaned
    };
    if cleaned.is_empty() {
        return None;
    }
    let cleaned = if cfg!(windows) {
        let stem = cleaned
            .split('.')
            .next()
            .unwrap_or("")
            .to_ascii_uppercase();
        const RESERVED: &[&str] = &[
            "CON", "PRN", "AUX", "NUL", "COM0", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6",
            "COM7", "COM8", "COM9", "LPT0", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6",
            "LPT7", "LPT8", "LPT9",
        ];
        if RESERVED.contains(&stem.as_str()) {
            format!("_{cleaned}")
        } else {
            cleaned
        }
    } else {
        cleaned
    };
    // 超長檔名截到 200 bytes（保留副檔名、切在 char 邊界），
    // 避免寫入時才因檔名過長失敗。
    const MAX_NAME_BYTES: usize = 200;
    if cleaned.len() <= MAX_NAME_BYTES {
        return Some(cleaned);
    }
    let (stem_part, ext_part) = match cleaned.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && ext.len() <= 16 => {
            (stem.to_string(), format!(".{ext}"))
        }
        _ => (cleaned.clone(), String::new()),
    };
    let budget = MAX_NAME_BYTES.saturating_sub(ext_part.len());
    let mut truncated = String::new();
    for ch in stem_part.chars() {
        if truncated.len() + ch.len_utf8() > budget {
            break;
        }
        truncated.push(ch);
    }
    let truncated = if cfg!(windows) {
        truncated.trim_end_matches(['.', ' ']).to_string()
    } else {
        truncated
    };
    if truncated.is_empty() {
        return None;
    }
    Some(format!("{truncated}{ext_part}"))
}

fn unique_upload_path(dir: &Path, name: &str) -> PathBuf {
    let candidate = dir.join(name);
    if !candidate.exists() {
        return candidate;
    }
    let path = Path::new(name);
    let stem = path
        .file_stem()
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_else(|| name.to_string());
    let ext = path
        .extension()
        .map(|value| format!(".{}", value.to_string_lossy()))
        .unwrap_or_default();
    for index in 1..10_000 {
        let candidate = dir.join(format!("{stem} ({index}){ext}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    dir.join(format!("{stem}-{}{ext}", random_suffix()))
}

#[derive(Debug)]
struct HttpError {
    status: u16,
    code: &'static str,
    message: &'static str,
}

impl HttpError {
    fn not_found() -> Self {
        Self {
            status: 404,
            code: "NOT_FOUND",
            message: "not found",
        }
    }
    fn bad_request(message: &'static str) -> Self {
        Self {
            status: 400,
            code: "BAD_REQUEST",
            message,
        }
    }
    fn forbidden() -> Self {
        Self {
            status: 403,
            code: "FORBIDDEN",
            message: "forbidden",
        }
    }
    fn method_not_allowed() -> Self {
        Self {
            status: 405,
            code: "METHOD_NOT_ALLOWED",
            message: "method not allowed",
        }
    }
    fn internal() -> Self {
        Self {
            status: 500,
            code: "INTERNAL",
            message: "internal error",
        }
    }
}

struct Request {
    method: String,
    path: String,
    query: HashMap<String, String>,
    headers: HashMap<String, String>,
    /// 標頭之後已讀到的 body 前綴（上傳串流用）
    body_prefix: Vec<u8>,
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'%' if index + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).unwrap_or("");
                if let Ok(value) = u8::from_str_radix(hex, 16) {
                    out.push(value);
                    index += 3;
                } else {
                    out.push(bytes[index]);
                    index += 1;
                }
            }
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn percent_encode(input: &str) -> String {
    let mut out = String::new();
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

async fn read_request(stream: &mut TcpStream) -> Option<Request> {
    let mut buffer: Vec<u8> = Vec::with_capacity(8192);
    let mut chunk = [0u8; 8192];
    let header_end;
    loop {
        if let Some(pos) = find_subslice(&buffer, b"\r\n\r\n") {
            header_end = pos + 4;
            if header_end > MAX_HEADER_BYTES {
                return None;
            }
            break;
        }
        if buffer.len() > MAX_HEADER_BYTES {
            return None;
        }
        let read = stream.read(&mut chunk).await.ok()?;
        if read == 0 {
            return None;
        }
        buffer.extend_from_slice(&chunk[..read]);
    }
    let header_text = std::str::from_utf8(&buffer[..header_end]).ok()?;
    let mut lines = header_text.lines();
    let request_line = lines.next()?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next()?.to_ascii_uppercase();
    let target = parts.next()?.to_string();
    let version = parts.next()?;
    if parts.next().is_some() || !matches!(version, "HTTP/1.0" | "HTTP/1.1") {
        return None;
    }
    if target.len() > 8192 || !target.starts_with('/') {
        return None;
    }
    let mut headers: HashMap<String, String> = HashMap::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        // 拒絕 obs-fold 與無冒號的畸形標頭，避免解析歧義。
        if line.starts_with([' ', '\t']) {
            return None;
        }
        let (name, value) = line.split_once(':')?;
        let name = name.trim().to_ascii_lowercase();
        if name.is_empty()
            || !name
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
        {
            return None;
        }
        // 關鍵標頭重複出現即拒絕（request smuggling 防護）。
        if headers.contains_key(&name)
            && matches!(
                name.as_str(),
                "content-length" | "host" | "transfer-encoding" | "origin"
            )
        {
            return None;
        }
        headers.insert(name, value.trim().to_string());
    }
    // 不支援 chunked；同時出現 CL+TE 一律拒絕，避免歧義。
    if headers.contains_key("transfer-encoding") {
        return None;
    }
    if let Some(cl) = headers.get("content-length") {
        if cl.is_empty() || !cl.chars().all(|ch| ch.is_ascii_digit()) {
            return None;
        }
    }
    let (raw_path, raw_query) = match target.split_once('?') {
        Some((path, query)) => (path.to_string(), query.to_string()),
        None => (target, String::new()),
    };
    let mut query = HashMap::new();
    for pair in raw_query.split('&').filter(|pair| !pair.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        query.insert(percent_decode(key), percent_decode(value));
    }
    Some(Request {
        method,
        path: percent_decode(&raw_path),
        query,
        headers,
        body_prefix: buffer[header_end..].to_vec(),
    })
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

async fn write_response(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    body: &[u8],
    extra_headers: &[(&str, String)],
) {
    write_response_inner(stream, status, content_type, body, extra_headers, false).await
}

async fn write_response_inner(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    body: &[u8],
    extra_headers: &[(&str, String)],
    head_only: bool,
) {
    let reason = match status {
        200 => "OK",
        206 => "Partial Content",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        416 => "Range Not Satisfiable",
        _ => "Internal Server Error",
    };
    let cache = extra_headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("cache-control"))
        .map(|(_, value)| value.as_str())
        .unwrap_or("no-store");
    let mut head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: {cache}\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nX-Frame-Options: DENY\r\n",
        body.len()
    );
    for (name, value) in extra_headers {
        if name.eq_ignore_ascii_case("cache-control") {
            continue;
        }
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    let write = async {
        stream.write_all(head.as_bytes()).await?;
        if !head_only {
            stream.write_all(body).await?;
        }
        stream.flush().await
    };
    let _ = tokio::time::timeout(IO_TIMEOUT, write).await;
}

fn accepts_gzip(request: &Request) -> bool {
    let Some(value) = request.headers.get("accept-encoding") else {
        return false;
    };
    value.split(',').any(|part| {
        let mut pieces = part.split(';');
        let coding = pieces.next().unwrap_or("").trim();
        if coding != "gzip" && coding != "*" {
            return false;
        }
        !pieces.any(|param| {
            let param = param.trim();
            param == "q=0" || param == "q=0.0" || param == "q=0.00" || param == "q=0.000"
        })
    })
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Host 必須是 IP literal 或 localhost（QR Code 用 IP），擋 DNS rebinding；
/// port 若有寫必須等於 session port。
fn host_allowed(request: &Request, session: &SessionInner) -> bool {
    let Some(host) = request.headers.get("host") else {
        return false;
    };
    let host = host.trim();
    let (name, port) = if let Some(rest) = host.strip_prefix('[') {
        match rest.split_once(']') {
            Some((addr, tail)) => (
                addr.to_string(),
                tail.strip_prefix(':').map(|value| value.to_string()),
            ),
            None => return false,
        }
    } else {
        match host.rsplit_once(':') {
            Some((name, port)) if port.chars().all(|ch| ch.is_ascii_digit()) => {
                (name.to_string(), Some(port.to_string()))
            }
            _ => (host.to_string(), None),
        }
    };
    if let Some(port) = port {
        if port.parse::<u16>().ok() != Some(session.port) {
            return false;
        }
    }
    name.eq_ignore_ascii_case("localhost") || name.parse::<IpAddr>().is_ok()
}

/// 上傳是唯一寫入操作：Origin/Sec-Fetch-Site 必須同源，擋任意網站
/// 拿著洩漏 token 跨站 POST（CSRF）。
fn upload_origin_allowed(request: &Request) -> bool {
    if let Some(site) = request.headers.get("sec-fetch-site") {
        if !matches!(site.trim(), "same-origin" | "none") {
            return false;
        }
    }
    if let Some(origin) = request.headers.get("origin") {
        let Some(host) = request.headers.get("host") else {
            return false;
        };
        let expected = format!("http://{}", host.trim());
        if !origin.trim().eq_ignore_ascii_case(&expected) {
            return false;
        }
    }
    true
}

async fn write_json(stream: &mut TcpStream, status: u16, value: serde_json::Value) {
    let body = serde_json::to_vec(&value).unwrap_or_default();
    write_response(stream, status, "application/json; charset=utf-8", &body, &[]).await;
}

async fn write_error(stream: &mut TcpStream, error: HttpError) {
    write_json(
        stream,
        error.status,
        serde_json::json!({ "code": error.code, "message": error.message }),
    )
    .await;
}

async fn serve(listener: TcpListener, session: Arc<SessionInner>) {
    let permits = Arc::new(tokio::sync::Semaphore::new(MAX_CONNECTIONS));
    loop {
        if !session.active.load(Ordering::SeqCst) {
            return;
        }
        match listener.accept().await {
            Ok((stream, _addr)) => {
                let Ok(permit) = permits.clone().try_acquire_owned() else {
                    drop(stream);
                    continue;
                };
                let session = session.clone();
                tokio::spawn(async move {
                    let _permit = permit;
                    handle_connection(stream, session).await;
                });
            }
            Err(_) => {
                if !session.active.load(Ordering::SeqCst) {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        }
    }
}

async fn handle_connection(mut stream: TcpStream, session: Arc<SessionInner>) {
    let request = match tokio::time::timeout(HEADER_TIMEOUT, read_request(&mut stream)).await {
        Ok(Some(request)) => request,
        Ok(None) => {
            write_error(&mut stream, HttpError::bad_request("bad request")).await;
            return;
        }
        Err(_) => return, // 慢速/半開連線逾時直接關閉
    };
    if !session.active.load(Ordering::SeqCst) || !host_allowed(&request, &session) {
        write_error(&mut stream, HttpError::not_found()).await;
        return;
    }
    // 路由一律在 /s/{token}/ 之下；token 常數時間比對，不符直接 404。
    let Some(rest) = request.path.strip_prefix("/s/") else {
        write_error(&mut stream, HttpError::not_found()).await;
        return;
    };
    let Some((token, rest)) = rest.split_once('/') else {
        write_error(&mut stream, HttpError::not_found()).await;
        return;
    };
    if !constant_time_eq(token.as_bytes(), session.token.as_bytes()) {
        write_error(&mut stream, HttpError::not_found()).await;
        return;
    }
    session.requests.fetch_add(1, Ordering::Relaxed);
    session.last_access_ms.store(now_ms(), Ordering::Relaxed);

    let result = route(&mut stream, &session, &request, rest).await;
    if let Err(error) = result {
        write_error(&mut stream, error).await;
    }
}

async fn route(
    stream: &mut TcpStream,
    session: &Arc<SessionInner>,
    request: &Request,
    rest: &str,
) -> Result<(), HttpError> {
    match rest {
        "phone" | "phone/" | "" => {
            if request.method != "GET" && request.method != "HEAD" {
                return Err(HttpError::method_not_allowed());
            }
            serve_index(stream, session, request).await;
            Ok(())
        }
        "api/session" => {
            if request.method != "GET" && request.method != "HEAD" {
                return Err(HttpError::method_not_allowed());
            }
            let body = serde_json::to_vec(&serde_json::json!({
                "rootName": session.root_name,
                "locale": session.locale,
            }))
            .unwrap_or_default();
            write_response_inner(
                stream,
                200,
                "application/json; charset=utf-8",
                &body,
                &[],
                request.method == "HEAD",
            )
            .await;
            Ok(())
        }
        "api/list" => handle_list(stream, session, request).await,
        "api/download" => handle_download(stream, session, request).await,
        "api/thumbnail" => handle_thumbnail(stream, session, request).await,
        "api/upload" => handle_upload(stream, session, request).await,
        _ => {
            if let Some(asset_path) = rest.strip_prefix("assets/") {
                serve_asset(stream, request, asset_path).await;
                Ok(())
            } else if rest.starts_with("_app/") || !rest.contains('/') {
                // SvelteKit 資產與 favicon 等根層檔案，改寫後的 index 會指向
                // /s/{token}/_app/...，這裡直接以 rest 查資產表。
                serve_asset(stream, request, rest).await;
                Ok(())
            } else {
                Err(HttpError::not_found())
            }
        }
    }
}

async fn serve_index(stream: &mut TcpStream, session: &SessionInner, request: &Request) {
    let index = include_str!(concat!(env!("OUT_DIR"), "/phone_index.html"));
    // 把絕對資產路徑改到 token 前綴下，並設定 SvelteKit base，
    // 讓 client router 把 /s/{token}/phone 解析為 /phone 路由。
    let prefix = format!("/s/{}", session.token);
    let html = index
        .replace("\"/_app/", &format!("\"{prefix}/_app/"))
        .replace("href=\"/favicon.png\"", &format!("href=\"{prefix}/favicon.png\""))
        .replace("src=\"/brand-icon.png\"", &format!("src=\"{prefix}/brand-icon.png\""))
        .replace("base: \"\"", &format!("base: \"{prefix}\""));
    if accepts_gzip(request) {
        let mut encoder =
            flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        use std::io::Write as _;
        let _ = encoder.write_all(html.as_bytes());
        if let Ok(body) = encoder.finish() {
            write_response_inner(
                stream,
                200,
                "text/html; charset=utf-8",
                &body,
                &[("Content-Encoding", "gzip".to_string())],
                request.method == "HEAD",
            )
            .await;
            return;
        }
    }
    write_response_inner(
        stream,
        200,
        "text/html; charset=utf-8",
        html.as_bytes(),
        &[],
        request.method == "HEAD",
    )
    .await;
}

async fn serve_asset(stream: &mut TcpStream, request: &Request, asset_path: &str) {
    if request.method != "GET" && request.method != "HEAD" {
        write_error(stream, HttpError::method_not_allowed()).await;
        return;
    }
    let Some((_, mime, gz_bytes, raw_len)) = PHONE_ASSETS
        .iter()
        .find(|(path, _, _, _)| *path == asset_path)
    else {
        write_error(stream, HttpError::not_found()).await;
        return;
    };
    if accepts_gzip(request) {
        write_response_inner(
            stream,
            200,
            mime,
            gz_bytes,
            &[
                ("Content-Encoding", "gzip".to_string()),
                (
                    "Cache-Control",
                    "private, max-age=31536000, immutable".to_string(),
                ),
            ],
            request.method == "HEAD",
        )
        .await;
        return;
    }
    let mut decoder = flate2::read::GzDecoder::new(*gz_bytes);
    let mut raw = Vec::with_capacity(*raw_len as usize);
    use std::io::Read as _;
    if decoder.read_to_end(&mut raw).is_err() {
        write_error(stream, HttpError::internal()).await;
        return;
    }
    write_response_inner(stream, 200, mime, &raw, &[], request.method == "HEAD").await;
}

async fn handle_list(
    stream: &mut TcpStream,
    session: &Arc<SessionInner>,
    request: &Request,
) -> Result<(), HttpError> {
    if request.method != "GET" && request.method != "HEAD" {
        return Err(HttpError::method_not_allowed());
    }
    let relative = request.query.get("path").cloned().unwrap_or_default();
    let dir = resolve_in_root(&session.root, &relative)?;
    if !dir.is_dir() {
        return Err(HttpError::not_found());
    }
    let root = session.root.clone();
    let rel_clean = relative
        .strip_prefix('/')
        .unwrap_or(&relative)
        .strip_suffix('/')
        .unwrap_or_else(|| relative.strip_prefix('/').unwrap_or(&relative))
        .to_string();
    let listing = tokio::task::spawn_blocking(move || {
        crate::commands::fs::list_dir_blocking(
            dir.to_string_lossy().into_owned(),
            Some(ListFields {
                size: true,
                modified: true,
            }),
        )
    })
    .await
    .map_err(|_| HttpError::internal())?
    .map_err(|_| HttpError::internal())?;
    if !session.active.load(Ordering::SeqCst) {
        return Err(HttpError::not_found());
    }

    // 回傳相對路徑，不洩漏根目錄絕對路徑；entry 沿用精簡 tuple 格式。
    let parent = if rel_clean.is_empty() {
        None
    } else {
        Some(
            rel_clean
                .rsplit_once('/')
                .map(|(parent, _)| parent.to_string())
                .unwrap_or_default(),
        )
    };
    let entries: Vec<serde_json::Value> = listing
        .entries
        .iter()
        // 指向分享範圍外的 symlink 不列出，避免洩漏外部檔案資訊/點了才 404。
        .filter(|entry| {
            !entry.is_symlink
                || resolve_in_root(
                    &session.root,
                    &if rel_clean.is_empty() {
                        entry.name.clone()
                    } else {
                        format!("{rel_clean}/{}", entry.name)
                    },
                )
                .is_ok()
        })
        .map(|entry| {
            let flags = (entry.is_dir as u8)
                | ((entry.is_symlink as u8) << 1)
                | ((entry.is_hidden as u8) << 2);
            serde_json::json!([entry.name, flags, entry.size, entry.modified])
        })
        .collect();
    let _ = root;
    let body = serde_json::to_vec(&serde_json::json!({
        "path": rel_clean,
        "parent": parent,
        "entries": entries,
        "truncated": listing.truncated,
    }))
    .unwrap_or_default();
    write_response_inner(
        stream,
        200,
        "application/json; charset=utf-8",
        &body,
        &[],
        request.method == "HEAD",
    )
    .await;
    Ok(())
}

fn content_type_for(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" | "oga" => "audio/ogg",
        "pdf" => "application/pdf",
        "txt" | "md" | "log" => "text/plain; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    }
}

/// 解析單一 Range（bytes=start-end / start- / -suffix）。
fn parse_range(header: &str, total: u64) -> Option<(u64, u64)> {
    let spec = header.trim().strip_prefix("bytes=")?.trim();
    if spec.contains(',') {
        return None;
    }
    let (start_raw, end_raw) = spec.split_once('-')?;
    let start_raw = start_raw.trim();
    let end_raw = end_raw.trim();
    if total == 0 {
        return None;
    }
    if start_raw.is_empty() {
        let suffix: u64 = end_raw.parse().ok()?;
        if suffix == 0 {
            return None;
        }
        let start = total.saturating_sub(suffix);
        return Some((start, total - 1));
    }
    let start: u64 = start_raw.parse().ok()?;
    if start >= total {
        return None;
    }
    let end = if end_raw.is_empty() {
        total - 1
    } else {
        end_raw.parse::<u64>().ok()?.min(total - 1)
    };
    if end < start {
        return None;
    }
    Some((start, end))
}

async fn handle_download(
    stream: &mut TcpStream,
    session: &Arc<SessionInner>,
    request: &Request,
) -> Result<(), HttpError> {
    if request.method != "GET" && request.method != "HEAD" {
        return Err(HttpError::method_not_allowed());
    }
    let relative = request.query.get("path").cloned().unwrap_or_default();
    let file_path = resolve_in_root(&session.root, &relative)?;
    let metadata = std::fs::metadata(&file_path).map_err(|_| HttpError::not_found())?;
    if !metadata.is_file() {
        return Err(HttpError::not_found());
    }
    let total = metadata.len();
    let file_name = file_path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "download".to_string());
    let ascii_fallback: String = file_name
        .chars()
        .map(|ch| {
            if ch.is_ascii_graphic() && ch != '"' {
                ch
            } else {
                '_'
            }
        })
        .collect();
    let inline = request.query.get("inline").map(|v| v == "1").unwrap_or(false);
    let disposition = format!(
        "{}; filename=\"{}\"; filename*=UTF-8''{}",
        if inline { "inline" } else { "attachment" },
        ascii_fallback,
        percent_encode(&file_name)
    );

    let (start, end, status) = match request.headers.get("range") {
        Some(range) => match parse_range(range, total) {
            Some((start, end)) => (start, end, 206),
            None => {
                write_response(
                    stream,
                    416,
                    "text/plain; charset=utf-8",
                    b"range not satisfiable",
                    &[("Content-Range", format!("bytes */{total}"))],
                )
                .await;
                return Ok(());
            }
        },
        None => (0, total.saturating_sub(1), 200),
    };
    let length = if total == 0 { 0 } else { end - start + 1 };

    let reason = if status == 206 { "Partial Content" } else { "OK" };
    let mut head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {}\r\nContent-Length: {length}\r\nContent-Disposition: {disposition}\r\nAccept-Ranges: bytes\r\nConnection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: sandbox\r\nReferrer-Policy: no-referrer\r\n",
        content_type_for(&file_path)
    );
    if status == 206 {
        head.push_str(&format!("Content-Range: bytes {start}-{end}/{total}\r\n"));
    }
    head.push_str("\r\n");
    tokio::time::timeout(IO_TIMEOUT, stream.write_all(head.as_bytes()))
        .await
        .map_err(|_| HttpError::internal())?
        .map_err(|_| HttpError::internal())?;

    if request.method == "HEAD" || length == 0 {
        return Ok(());
    }
    session.downloads.fetch_add(1, Ordering::Relaxed);

    let mut file = tokio::fs::File::open(&file_path)
        .await
        .map_err(|_| HttpError::not_found())?;
    use tokio::io::{AsyncReadExt as _, AsyncSeekExt as _};
    file.seek(std::io::SeekFrom::Start(start))
        .await
        .map_err(|_| HttpError::internal())?;
    let mut remaining = length;
    let mut buffer = vec![0u8; IO_CHUNK];
    while remaining > 0 {
        if !session.active.load(Ordering::SeqCst) {
            return Ok(());
        }
        let want = remaining.min(IO_CHUNK as u64) as usize;
        let read = file
            .read(&mut buffer[..want])
            .await
            .map_err(|_| HttpError::internal())?;
        if read == 0 {
            break;
        }
        match tokio::time::timeout(IO_TIMEOUT, stream.write_all(&buffer[..read])).await {
            Ok(Ok(())) => {}
            // 手機端取消下載或寫入逾時：直接結束，不視為錯誤。
            _ => return Ok(()),
        }
        remaining -= read as u64;
    }
    let _ = stream.flush().await;
    Ok(())
}

async fn handle_thumbnail(
    stream: &mut TcpStream,
    session: &Arc<SessionInner>,
    request: &Request,
) -> Result<(), HttpError> {
    if request.method != "GET" && request.method != "HEAD" {
        return Err(HttpError::method_not_allowed());
    }
    let relative = request.query.get("path").cloned().unwrap_or_default();
    let file_path = resolve_in_root(&session.root, &relative)?;
    if !file_path.is_file() {
        return Err(HttpError::not_found());
    }
    let size = request
        .query
        .get("size")
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(96)
        .clamp(32, 512);
    let bytes = tokio::task::spawn_blocking(move || {
        crate::commands::preview::produce_thumbnail(&file_path, size)
    })
    .await
    .map_err(|_| HttpError::internal())?;
    if !session.active.load(Ordering::SeqCst) {
        return Err(HttpError::not_found());
    }
    match bytes {
        Some(bytes) => {
            write_response_inner(
                stream,
                200,
                "image/jpeg",
                &bytes,
                &[("Cache-Control", "private, max-age=300".to_string())],
                request.method == "HEAD",
            )
            .await;
            Ok(())
        }
        None => Err(HttpError::not_found()),
    }
}

async fn handle_upload(
    stream: &mut TcpStream,
    session: &Arc<SessionInner>,
    request: &Request,
) -> Result<(), HttpError> {
    if request.method != "POST" {
        return Err(HttpError::method_not_allowed());
    }
    if !upload_origin_allowed(request) {
        return Err(HttpError::forbidden());
    }
    let dir_relative = request.query.get("dir").cloned().unwrap_or_default();
    let dir = resolve_in_root(&session.root, &dir_relative)?;
    if !dir.is_dir() {
        return Err(HttpError::not_found());
    }
    let raw_name = request.query.get("name").cloned().unwrap_or_default();
    let Some(file_name) = sanitize_upload_name(&raw_name) else {
        return Err(HttpError::bad_request("invalid file name"));
    };
    let content_length: u64 = request
        .headers
        .get("content-length")
        .and_then(|value| value.parse().ok())
        .ok_or_else(|| HttpError::bad_request("content-length required"))?;

    let part_path = dir.join(format!(".filemgra-upload-{}.part", random_suffix()));
    let result = receive_upload(stream, session, request, &part_path, content_length).await;
    match result {
        Ok(received) if received == content_length => {
            // 停止分享後不得再落地檔案（body 已在 prefix 時尤其重要）。
            if !session.active.load(Ordering::SeqCst) {
                let _ = std::fs::remove_file(&part_path);
                return Err(HttpError::not_found());
            }
            // 上傳期間目錄被換成外部 symlink 時拒絕落地。
            if resolve_in_root(&session.root, &dir_relative).ok().as_deref() != Some(dir.as_path()) {
                let _ = std::fs::remove_file(&part_path);
                return Err(HttpError::not_found());
            }
            // 以 hard_link 原子佔名，避免覆寫同名既有檔案；不支援時退回 rename。
            let mut final_path = unique_upload_path(&dir, &file_name);
            let mut landed = false;
            for _ in 0..100 {
                match std::fs::hard_link(&part_path, &final_path) {
                    Ok(()) => {
                        landed = true;
                        break;
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                        final_path = unique_upload_path(&dir, &file_name);
                    }
                    Err(_) => {
                        if final_path.exists() {
                            final_path = unique_upload_path(&dir, &file_name);
                            continue;
                        }
                        match std::fs::rename(&part_path, &final_path) {
                            Ok(()) => {
                                landed = true;
                                break;
                            }
                            Err(_) if final_path.exists() => {
                                final_path = unique_upload_path(&dir, &file_name);
                            }
                            Err(_) => return Err(HttpError::internal()),
                        }
                    }
                }
            }
            if !landed {
                let _ = std::fs::remove_file(&part_path);
                return Err(HttpError::internal());
            }
            let _ = std::fs::remove_file(&part_path);
            session.uploads.fetch_add(1, Ordering::Relaxed);
            let saved_name = final_path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or(file_name);
            write_json(
                stream,
                200,
                serde_json::json!({ "name": saved_name, "size": received }),
            )
            .await;
            Ok(())
        }
        Ok(_) => {
            let _ = std::fs::remove_file(&part_path);
            Err(HttpError::bad_request("upload incomplete"))
        }
        Err(error) => {
            let _ = std::fs::remove_file(&part_path);
            Err(error)
        }
    }
}

async fn receive_upload(
    stream: &mut TcpStream,
    session: &Arc<SessionInner>,
    request: &Request,
    part_path: &Path,
    content_length: u64,
) -> Result<u64, HttpError> {
    // create_new：不跟隨預先放置的 symlink、不截斷既有檔案。
    let mut file = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(part_path)
        .await
        .map_err(|_| HttpError::forbidden())?;
    let mut received: u64 = 0;
    let prefix = &request.body_prefix;
    if !prefix.is_empty() {
        let take = (prefix.len() as u64).min(content_length) as usize;
        file.write_all(&prefix[..take])
            .await
            .map_err(|_| HttpError::internal())?;
        received += take as u64;
    }
    let mut buffer = vec![0u8; IO_CHUNK];
    while received < content_length {
        if !session.active.load(Ordering::SeqCst) {
            return Err(HttpError::not_found());
        }
        let want = (content_length - received).min(IO_CHUNK as u64) as usize;
        let read = tokio::time::timeout(IO_TIMEOUT, stream.read(&mut buffer[..want]))
            .await
            .map_err(|_| HttpError::bad_request("upload timed out"))?
            .map_err(|_| HttpError::bad_request("upload interrupted"))?;
        if read == 0 {
            break;
        }
        file.write_all(&buffer[..read])
            .await
            .map_err(|_| HttpError::internal())?;
        received += read as u64;
    }
    file.flush().await.map_err(|_| HttpError::internal())?;
    Ok(received)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read as _, Write as _};

    fn temp_root(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "filemgra-phone-share-test-{}-{name}-{}",
            std::process::id(),
            random_suffix()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::canonicalize(&dir).unwrap()
    }

    #[test]
    fn token_is_128_bit_hex() {
        let token = random_token().unwrap();
        assert_eq!(token.len(), 32);
        assert!(token.chars().all(|ch| ch.is_ascii_hexdigit()));
        assert_ne!(token, random_token().unwrap());
    }

    #[test]
    fn resolve_rejects_traversal_and_absolute() {
        let root = temp_root("traversal");
        std::fs::write(root.join("a.txt"), b"hi").unwrap();
        assert!(resolve_in_root(&root, "a.txt").is_ok());
        assert!(resolve_in_root(&root, "").is_ok());
        assert!(resolve_in_root(&root, "../a.txt").is_err());
        assert!(resolve_in_root(&root, "sub/../../a.txt").is_err());
        assert!(resolve_in_root(&root, "/etc/passwd").is_err());
        assert!(resolve_in_root(&root, "C:/Windows/win.ini").is_err());
        assert!(resolve_in_root(&root, "..\\a.txt").is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn resolve_rejects_symlink_escape() {
        let root = temp_root("symlink");
        let outside = temp_root("outside");
        std::fs::write(outside.join("secret.txt"), b"secret").unwrap();
        std::os::unix::fs::symlink(outside.join("secret.txt"), root.join("link.txt")).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("linkdir")).unwrap();
        assert!(resolve_in_root(&root, "link.txt").is_err());
        assert!(resolve_in_root(&root, "linkdir/secret.txt").is_err());
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&outside);
    }

    #[cfg(unix)]
    #[test]
    fn resolve_accepts_unix_names() {
        let root = temp_root("unix-names");
        // 反斜線、冒號在 Unix 是合法檔名字元；macOS 檔名常為 NFD 正規化。
        std::fs::write(root.join("back\\slash.txt"), b"hi").unwrap();
        std::fs::create_dir(root.join("cafe\u{301}")).unwrap();
        std::fs::write(root.join("cafe\u{301}").join("a:b.txt"), b"hi").unwrap();
        assert!(resolve_in_root(&root, "back\\slash.txt").is_ok());
        assert!(resolve_in_root(&root, "cafe\u{301}/a:b.txt").is_ok());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn range_parsing() {
        assert_eq!(parse_range("bytes=0-3", 10), Some((0, 3)));
        assert_eq!(parse_range("bytes=4-", 10), Some((4, 9)));
        assert_eq!(parse_range("bytes=-3", 10), Some((7, 9)));
        assert_eq!(parse_range("bytes=0-99", 10), Some((0, 9)));
        assert_eq!(parse_range("bytes=10-", 10), None);
        assert_eq!(parse_range("bytes=5-2", 10), None);
        assert_eq!(parse_range("bytes=0-1,3-4", 10), None);
        assert_eq!(parse_range("items=0-1", 10), None);
    }

    #[test]
    fn upload_name_sanitized() {
        assert_eq!(sanitize_upload_name("photo.jpg").as_deref(), Some("photo.jpg"));
        assert_eq!(
            sanitize_upload_name("../../etc/passwd").as_deref(),
            Some("passwd")
        );
        assert_eq!(sanitize_upload_name("..").as_deref(), None);
        assert_eq!(sanitize_upload_name("").as_deref(), None);
        #[cfg(windows)]
        {
            assert_eq!(sanitize_upload_name("CON.txt").as_deref(), Some("_CON.txt"));
            assert_eq!(sanitize_upload_name("a:b?.txt").as_deref(), Some("a_b_.txt"));
        }
        #[cfg(unix)]
        {
            // Windows 保留名/特殊字元在 Unix 是合法檔名，不可誤改。
            assert_eq!(sanitize_upload_name("CON.txt").as_deref(), Some("CON.txt"));
            assert_eq!(sanitize_upload_name("a:b?.txt").as_deref(), Some("a:b?.txt"));
            assert_eq!(
                sanitize_upload_name("back\\slash.txt").as_deref(),
                Some("back\\slash.txt")
            );
            assert_eq!(sanitize_upload_name("trailing. ").as_deref(), Some("trailing. "));
        }
    }

    #[test]
    fn vpn_like_detection() {
        assert!(is_vpn_like("Tailscale", Ipv4Addr::new(100, 100, 1, 2)));
        assert!(is_vpn_like("Ethernet", Ipv4Addr::new(100, 64, 0, 5)));
        assert!(!is_vpn_like("Wi-Fi", Ipv4Addr::new(192, 168, 1, 10)));
        // macOS / Linux 介面命名
        assert!(is_vpn_like("utun3", Ipv4Addr::new(10, 8, 0, 2)));
        assert!(is_vpn_like("wg0", Ipv4Addr::new(10, 9, 0, 2)));
        assert!(is_vpn_like("tun0", Ipv4Addr::new(10, 8, 0, 2)));
        assert!(!is_vpn_like("en0", Ipv4Addr::new(192, 168, 1, 10)));
        assert!(!is_vpn_like("wlan0", Ipv4Addr::new(192, 168, 1, 10)));
        // 無主路由時實體介面優先於 Docker/虛擬橋接
        assert!(
            address_score("en0", Ipv4Addr::new(192, 168, 1, 10))
                < address_score("docker0", Ipv4Addr::new(172, 17, 0, 1))
        );
        assert!(
            address_score("wlp2s0", Ipv4Addr::new(192, 168, 1, 10))
                < address_score("virbr0", Ipv4Addr::new(192, 168, 122, 1))
        );
    }

    struct TestServer {
        port: u16,
        token: String,
        session: Arc<SessionInner>,
        root: PathBuf,
    }

    fn start_test_server(root: PathBuf) -> TestServer {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let token = random_token().unwrap();
        let listener = runtime
            .block_on(async { TcpListener::bind("127.0.0.1:0").await.unwrap() });
        let port = listener.local_addr().unwrap().port();
        let session = Arc::new(SessionInner {
            token: token.clone(),
            root: root.clone(),
            root_name: "test".to_string(),
            locale: "zh-TW".to_string(),
            port,
            active: Arc::new(AtomicBool::new(true)),
            requests: AtomicU64::new(0),
            downloads: AtomicU64::new(0),
            uploads: AtomicU64::new(0),
            last_access_ms: AtomicU64::new(0),
            task: Mutex::new(None),
        });
        let server_session = session.clone();
        runtime.spawn(async move {
            serve(listener, server_session).await;
        });
        // runtime 必須存活；leak 讓測試程序結束時一併回收。
        std::mem::forget(runtime);
        TestServer {
            port,
            token,
            session,
            root,
        }
    }

    fn http(port: u16, request: &str) -> (u16, String, Vec<u8>) {
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(10)))
            .unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        let mut raw = Vec::new();
        let _ = stream.read_to_end(&mut raw);
        let split = find_subslice(&raw, b"\r\n\r\n").unwrap_or(raw.len());
        let head = String::from_utf8_lossy(&raw[..split]).into_owned();
        let status = head
            .split_whitespace()
            .nth(1)
            .and_then(|value| value.parse().ok())
            .unwrap_or(0);
        let body = raw[split + 4.min(raw.len() - split)..].to_vec();
        (status, head, body)
    }

    #[test]
    fn http_list_download_upload_and_stop() {
        let root = temp_root("http");
        std::fs::create_dir_all(root.join("子目錄")).unwrap();
        std::fs::write(root.join("中文檔.txt"), b"0123456789").unwrap();
        std::fs::write(root.join("子目錄").join("inner.txt"), b"inner").unwrap();
        let server = start_test_server(root.clone());
        let base = format!("/s/{}", server.token);

        // 錯 token → 404
        let (status, _, _) = http(
            server.port,
            "GET /s/deadbeefdeadbeefdeadbeefdeadbeef/api/list HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
        );
        assert_eq!(status, 404);

        // list 根目錄（相對路徑，不含絕對路徑）
        let (status, _, body) = http(
            server.port,
            &format!("GET {base}/api/list?path= HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"),
        );
        assert_eq!(status, 200);
        let text = String::from_utf8_lossy(&body).into_owned();
        assert!(text.contains("中文檔.txt"), "{text}");
        assert!(!text.contains(&root.to_string_lossy().to_string()), "{text}");

        // 穿越 → 404
        let (status, _, _) = http(
            server.port,
            &format!("GET {base}/api/download?path=..%2Fsecret HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"),
        );
        assert_eq!(status, 404);

        // Range 下載 + 中文檔名 disposition
        let encoded = percent_encode("中文檔.txt");
        let (status, head, body) = http(
            server.port,
            &format!(
                "GET {base}/api/download?path={encoded} HTTP/1.1\r\nHost: 127.0.0.1\r\nRange: bytes=2-5\r\n\r\n"
            ),
        );
        assert_eq!(status, 206);
        assert_eq!(body, b"2345");
        assert!(head.contains("filename*=UTF-8''"), "{head}");
        assert!(head.contains("Content-Range: bytes 2-5/10"), "{head}");

        // 上傳同名不覆寫
        let upload = |body: &str| {
            http(
                server.port,
                &format!(
                    "POST {base}/api/upload?dir=&name={} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\n\r\n{}",
                    percent_encode("中文檔.txt"),
                    body.len(),
                    body
                ),
            )
        };
        let (status, _, body) = upload("new-content");
        assert_eq!(status, 200);
        assert!(String::from_utf8_lossy(&body).contains("(1)"));
        assert_eq!(
            std::fs::read(root.join("中文檔.txt")).unwrap(),
            b"0123456789",
            "original must not be overwritten"
        );
        assert_eq!(
            std::fs::read(root.join("中文檔 (1).txt")).unwrap(),
            b"new-content"
        );

        // 上傳到子目錄
        let (status, _, _) = http(
            server.port,
            &format!(
                "POST {base}/api/upload?dir={}&name=up.txt HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 2\r\n\r\nhi",
                percent_encode("子目錄")
            ),
        );
        assert_eq!(status, 200);
        assert_eq!(
            std::fs::read(root.join("子目錄").join("up.txt")).unwrap(),
            b"hi"
        );

        // 斷線：宣告長度大於實際送出後關閉，不留 .part 與成品
        {
            let mut stream = std::net::TcpStream::connect(("127.0.0.1", server.port)).unwrap();
            let request = format!(
                "POST {base}/api/upload?dir=&name=broken.bin HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 1000\r\n\r\nshort"
            );
            stream.write_all(request.as_bytes()).unwrap();
            drop(stream);
        }
        std::thread::sleep(std::time::Duration::from_millis(400));
        assert!(!root.join("broken.bin").exists());
        let leftovers: Vec<_> = std::fs::read_dir(&root)
            .unwrap()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".part"))
            .collect();
        assert!(leftovers.is_empty(), "part files left: {leftovers:?}");

        // 手機首頁：index 改寫到 token 前綴，資產可 gzip 取得
        let (status, head, body) = http(
            server.port,
            &format!("GET {base}/phone HTTP/1.1\r\nHost: 127.0.0.1\r\nAccept-Encoding: gzip\r\n\r\n"),
        );
        assert_eq!(status, 200);
        assert!(head.to_ascii_lowercase().contains("content-encoding: gzip"), "{head}");
        assert!(!body.is_empty());
        if let Some((asset_path, _, gz, _)) = PHONE_ASSETS
            .iter()
            .find(|(path, _, _, _)| path.ends_with(".js"))
        {
            let (status, head, body) = http(
                server.port,
                &format!(
                    "GET {base}/{asset_path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAccept-Encoding: gzip\r\n\r\n"
                ),
            );
            assert_eq!(status, 200);
            assert_eq!(body.len(), gz.len());
            assert!(head.to_ascii_lowercase().contains("content-encoding: gzip"));
        }

        // 停止後失效
        server.session.active.store(false, Ordering::SeqCst);
        let (status, _, _) = http(
            server.port,
            &format!("GET {base}/api/list?path= HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"),
        );
        assert_eq!(status, 404);

        let _ = std::fs::remove_dir_all(&server.root);
    }


    #[test]
    fn resolve_accepts_noncanonical_root() {
        let dir = std::env::temp_dir().join(format!(
            "filemgra-phone-share-noncanonical-{}-{}",
            std::process::id(),
            random_suffix()
        ));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("a.txt"), b"hi").unwrap();
        let dir = std::fs::canonicalize(&dir).unwrap();
        // Windows verbatim 前綴去掉後仍應接受（形式差異，非跳出）。
        let dir = PathBuf::from(
            dir.to_string_lossy()
                .strip_prefix(r"\\?\")
                .map(|stripped| stripped.to_string())
                .unwrap_or_else(|| dir.to_string_lossy().into_owned()),
        );
        assert!(resolve_in_root(&dir, "").is_ok());
        assert!(resolve_in_root(&dir, "sub").is_ok());
        assert!(resolve_in_root(&dir, "a.txt").is_ok());
        assert!(resolve_in_root(&dir, "../a.txt").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn http_browser_chain_assets_session_and_lists() {
        let root = temp_root("browser-chain");
        std::fs::create_dir_all(root.join("空目錄")).unwrap();
        std::fs::create_dir_all(root.join("中文 目錄")).unwrap();
        std::fs::write(root.join("中文 目錄").join("檔案.txt"), b"data").unwrap();
        for index in 0..300 {
            std::fs::write(root.join(format!("file-{index:03}.txt")), b"x").unwrap();
        }
        let server = start_test_server(root.clone());
        let base = format!("/s/{}", server.token);
        let mobile = "User-Agent: Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15\r\nAccept-Encoding: gzip\r\nConnection: keep-alive\r\n";
        let (status, head, body) = http(
            server.port,
            &format!("GET {base}/phone HTTP/1.1\r\nHost: 127.0.0.1\r\n{mobile}\r\n"),
        );
        assert_eq!(status, 200, "{head}");
        assert!(!body.is_empty());
        for (asset_path, _, _, _) in PHONE_ASSETS.iter() {
            let (status, _, _) = http(
                server.port,
                &format!("GET {base}/{asset_path} HTTP/1.1\r\nHost: 127.0.0.1\r\n{mobile}\r\n"),
            );
            assert_eq!(status, 200, "asset {asset_path}");
        }
        let (status, _, body) = http(
            server.port,
            &format!("GET {base}/api/session HTTP/1.1\r\nHost: 127.0.0.1\r\n{mobile}\r\n"),
        );
        assert_eq!(status, 200);
        assert!(String::from_utf8_lossy(&body).contains("rootName"));
        for (path, needle) in [
            ("", "file-299.txt"),
            ("空目錄", "\"entries\":[]"),
            ("中文 目錄", "檔案.txt"),
            ("/", "file-000.txt"),
        ] {
            let encoded = percent_encode(path);
            let (status, _, body) = http(
                server.port,
                &format!("GET {base}/api/list?path={encoded} HTTP/1.1\r\nHost: 127.0.0.1\r\n{mobile}\r\n"),
            );
            assert_eq!(status, 200, "list {path}");
            assert!(
                String::from_utf8_lossy(&body).contains(needle),
                "list {path} missing {needle}"
            );
        }
        let mut handles = Vec::new();
        for index in 0..24 {
            let port = server.port;
            let base = base.clone();
            handles.push(std::thread::spawn(move || {
                let target = if index % 3 == 0 {
                    format!("{base}/api/list?path=")
                } else if index % 3 == 1 {
                    format!("{base}/api/session")
                } else {
                    format!("{base}/phone")
                };
                http(
                    port,
                    &format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1\r\nAccept-Encoding: gzip\r\nConnection: keep-alive\r\n\r\n"),
                )
                .0
            }));
        }
        for handle in handles {
            assert_eq!(handle.join().unwrap(), 200);
        }
        let _ = std::fs::remove_dir_all(&server.root);
    }

    #[test]
    fn probe_adversarial_http_and_names() {
        let root = temp_root("probe");
        std::fs::create_dir_all(root.join(" name ")).unwrap();
        std::fs::write(root.join(" name ").join("a.txt"), b"hi").unwrap();
        std::fs::write(root.join("a.txt"), b"hello").unwrap();
        assert!(resolve_in_root(&root, " name ").is_ok(), "leading/trailing space dir");
        let long = format!("{}.txt", "a".repeat(300));
        assert!(sanitize_upload_name(&long).map(|n| n.len() <= 220).unwrap_or(false));
        let server = start_test_server(root.clone());
        let base = format!("/s/{}", server.token);
        let (status, _, _) = http(server.port, &format!("POST {base}/api/upload?dir=&name=evil.txt HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nOrigin: http://evil.example\r\nContent-Length: 4\r\n\r\nevil", server.port));
        assert_eq!(status, 403, "cross-site upload");
        assert!(!root.join("evil.txt").exists());
        let (status, _, _) = http(server.port, &format!("GET {base}/api/list?path= HTTP/1.1\r\nHost: evil.example\r\n\r\n"));
        assert!(status == 403 || status == 404, "rebinding host status {status}");
        let (status, _, _) = http(server.port, &format!("POST {base}/api/upload?dir=&name=dup.txt HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Length: 2\r\nContent-Length: 4\r\n\r\nhi", server.port));
        assert_eq!(status, 400, "duplicate content-length");
        let (status, _, _) = http(server.port, &format!("POST {base}/api/upload?dir=&name=chunk.txt HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nhi\r\n0\r\n\r\n", server.port));
        assert_eq!(status, 400, "chunked upload");
        let (status, head, body) = http(server.port, &format!("HEAD {base}/phone HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n", server.port));
        assert_eq!(status, 200);
        assert!(body.is_empty(), "HEAD body {} bytes head={head}", body.len());
        let _ = std::fs::remove_dir_all(&server.root);
    }

    fn bare_session(root: PathBuf) -> Arc<SessionInner> {
        Arc::new(SessionInner {
            token: random_token().unwrap(),
            root,
            root_name: "test".to_string(),
            locale: "zh-TW".to_string(),
            port: 0,
            active: Arc::new(AtomicBool::new(true)),
            requests: AtomicU64::new(0),
            downloads: AtomicU64::new(0),
            uploads: AtomicU64::new(0),
            last_access_ms: AtomicU64::new(0),
            task: Mutex::new(None),
        })
    }

    #[test]
    fn stop_invalidates_pending_start_and_install_replaces() {
        let root = temp_root("generation");
        let state = PhoneShareState::default();
        let generation = state.generation();
        state.stop(); // 視窗在 start 完成前關閉
        let pending = bare_session(root.clone());
        assert!(!state.install(pending, generation), "pending start must not install after stop");
        let first = bare_session(root.clone());
        assert!(state.install(first.clone(), state.generation()));
        let second = bare_session(root.clone());
        assert!(state.install(second.clone(), state.generation()));
        assert!(!first.active.load(Ordering::SeqCst), "replaced session stopped");
        assert!(second.active.load(Ordering::SeqCst));
        state.stop();
        assert!(!second.active.load(Ordering::SeqCst));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn http_more_adversarial_cases() {
        let root = temp_root("more");
        std::fs::write(root.join("empty.bin"), b"").unwrap();
        std::fs::write(root.join("a.txt"), b"0123456789").unwrap();
        let server = start_test_server(root.clone());
        let base = format!("/s/{}", server.token);
        // 0 byte download + range on empty -> 416
        let (status, _, body) = http(server.port, &format!("GET {base}/api/download?path=empty.bin HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"));
        assert_eq!(status, 200); assert!(body.is_empty());
        let (status, _, _) = http(server.port, &format!("GET {base}/api/download?path=empty.bin HTTP/1.1\r\nHost: 127.0.0.1\r\nRange: bytes=0-\r\n\r\n"));
        assert_eq!(status, 416);
        // range overflow / spaces
        let (status, _, body) = http(server.port, &format!("GET {base}/api/download?path=a.txt HTTP/1.1\r\nHost: 127.0.0.1\r\nRange: bytes= 2 - 4 \r\n\r\n"));
        assert_eq!(status, 206); assert_eq!(body, b"234");
        let (status, _, _) = http(server.port, &format!("GET {base}/api/download?path=a.txt HTTP/1.1\r\nHost: 127.0.0.1\r\nRange: bytes=99999999999999999999999-\r\n\r\n"));
        assert_eq!(status, 416);
        // method not allowed
        let (status, _, _) = http(server.port, &format!("DELETE {base}/api/list?path= HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"));
        assert_eq!(status, 405);
        let (status, _, _) = http(server.port, &format!("POST {base}/api/session HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 0\r\n\r\n"));
        assert_eq!(status, 405);
        // gzip q=0 must not receive gzip
        if let Some((asset_path, _, _, _)) = PHONE_ASSETS.iter().find(|(path, _, _, _)| path.ends_with(".js")) {
            let (status, head, _) = http(server.port, &format!("GET {base}/{asset_path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAccept-Encoding: gzip;q=0\r\n\r\n"));
            assert_eq!(status, 200);
            assert!(!head.to_ascii_lowercase().contains("content-encoding: gzip"), "{head}");
            assert_eq!(head.to_ascii_lowercase().matches("cache-control:").count(), 1, "{head}");
        }
        // concurrent same-name uploads: all land, none overwrite
        let mut handles = Vec::new();
        for index in 0..8 {
            let port = server.port;
            let base = base.clone();
            handles.push(std::thread::spawn(move || {
                let body = format!("content-{index}");
                http(port, &format!("POST {base}/api/upload?dir=&name=same.txt HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\n\r\n{}", body.len(), body)).0
            }));
        }
        for handle in handles { assert_eq!(handle.join().unwrap(), 200); }
        let landed = std::fs::read_dir(&root).unwrap().flatten()
            .filter(|entry| entry.file_name().to_string_lossy().starts_with("same"))
            .count();
        assert_eq!(landed, 8);
        // stopped session: upload with full body must not land
        server.session.active.store(false, Ordering::SeqCst);
        let (status, _, _) = http(server.port, &format!("POST {base}/api/upload?dir=&name=after-stop.txt HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 2\r\n\r\nhi"));
        assert_eq!(status, 404);
        assert!(!root.join("after-stop.txt").exists());
        let _ = std::fs::remove_dir_all(&server.root);
    }

    #[test]
    fn http_abnormal_connections_do_not_block_others() {
        let root = temp_root("abnormal");
        std::fs::write(root.join("a.txt"), b"hi").unwrap();
        let server = start_test_server(root.clone());
        let base = format!("/s/{}", server.token);
        // 半開連線：送一半 header 後不送了，其他請求仍應正常。
        let mut slow = std::net::TcpStream::connect(("127.0.0.1", server.port)).unwrap();
        slow.write_all(b"GET /s/partial HTTP/1.1\r\nHost: 127.0.0.1\r\n").unwrap();
        let (status, _, _) = http(server.port, &format!("GET {base}/api/list?path= HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"));
        assert_eq!(status, 200);
        drop(slow);
        // 超大 header -> 400，不掛住。
        let big = "x".repeat(80 * 1024);
        let (status, _, _) = http(server.port, &format!("GET {base}/api/list?path= HTTP/1.1\r\nHost: 127.0.0.1\r\nX-Big: {big}\r\n\r\n"));
        assert_eq!(status, 400);
        // 畸形 request line -> 400
        let (status, _, _) = http(server.port, "GARBAGE\r\n\r\n");
        assert_eq!(status, 400);
        let _ = std::fs::remove_dir_all(&server.root);
    }

    #[cfg(windows)]
    #[test]
    fn resolve_rejects_root_replaced_by_junction() {
        let parent = temp_root("junction-parent");
        let root = parent.join("share");
        let outside = parent.join("outside");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("secret.txt"), b"secret").unwrap();
        let canonical_root = std::fs::canonicalize(&root).unwrap();
        assert!(resolve_in_root(&canonical_root, "").is_ok());
        // 分享期間根目錄被改名，換成指向外部的 junction。
        std::fs::rename(&root, parent.join("share-old")).unwrap();
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&root)
            .arg(&outside)
            .status()
            .unwrap();
        assert!(status.success());
        assert!(resolve_in_root(&canonical_root, "").is_err());
        assert!(resolve_in_root(&canonical_root, "secret.txt").is_err());
        let _ = std::fs::remove_dir(&root);
        let _ = std::fs::remove_dir_all(&parent);
    }

}
