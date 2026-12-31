use crate::config::{read_json, write_json};
use crate::error::{AppError, AppResult};
use crate::models::{Launcher, LauncherInput};
use crate::util::unique_id;
use serde::{Deserialize, Serialize};
use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;
use tauri::AppHandle;
use tauri_plugin_opener::OpenerExt;

const LAUNCHERS_FILE: &str = "launchers.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredLauncher {
    id: String,
    name: String,
    program: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    icon: Option<String>,
}

struct Builtin {
    id: &'static str,
    name: &'static str,
    kind: &'static str,
    icon: &'static str,
    candidates: &'static [&'static str],
    args: &'static [&'static str],
}

const BUILTINS: &[Builtin] = &[
    Builtin {
        id: "vscode",
        name: "Visual Studio Code",
        kind: "editor",
        icon: "code",
        candidates: &[
            "$LOCALAPPDATA/Programs/Microsoft VS Code/Code.exe",
            "$PROGRAMFILES/Microsoft VS Code/Code.exe",
            "code",
            "code.cmd",
            "/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code",
            "/Applications/Visual Studio Code.app",
            "/Applications/Visual Studio Code - Insiders.app",
            "/usr/share/code/bin/code",
            "/snap/bin/code",
            "/var/lib/flatpak/exports/bin/com.visualstudio.code",
            "$LOCALAPPDATA/Programs/Microsoft VS Code/bin/code.cmd",
            "$PROGRAMFILES/Microsoft VS Code/bin/code.cmd",
        ],
        args: &["{path}"],
    },
    Builtin {
        id: "cursor",
        name: "Cursor",
        kind: "editor",
        icon: "code",
        candidates: &[
            "cursor",
            "cursor.cmd",
            "/Applications/Cursor.app/Contents/Resources/app/bin/cursor",
            "/Applications/Cursor.app",
            "/opt/Cursor/cursor",
            "$LOCALAPPDATA/Programs/cursor/resources/app/bin/cursor.cmd",
            "$LOCALAPPDATA/Programs/cursor/Cursor.exe",
        ],
        args: &["{path}"],
    },
    Builtin {
        id: "sublime",
        name: "Sublime Text",
        kind: "editor",
        icon: "code",
        candidates: &[
            "subl",
            "/Applications/Sublime Text.app/Contents/SharedSupport/bin/subl",
            "/Applications/Sublime Text.app",
            "/usr/bin/subl",
            "/opt/sublime_text/sublime_text",
            "$PROGRAMFILES/Sublime Text/subl.exe",
            "$PROGRAMFILES/Sublime Text 3/subl.exe",
        ],
        args: &["{path}"],
    },
    Builtin {
        id: "idea",
        name: "IntelliJ IDEA",
        kind: "editor",
        icon: "code",
        candidates: &[
            "idea",
            "/Applications/IntelliJ IDEA.app",
            "/Applications/IntelliJ IDEA CE.app",
            "/usr/bin/idea",
            "/snap/bin/intellij-idea-ultimate",
        ],
        args: &["{path}"],
    },
    Builtin {
        id: "pycharm",
        name: "PyCharm",
        kind: "editor",
        icon: "code",
        candidates: &[
            "pycharm",
            "/Applications/PyCharm.app",
            "/Applications/PyCharm CE.app",
            "/usr/bin/pycharm",
            "/snap/bin/pycharm-professional",
        ],
        args: &["{path}"],
    },
    Builtin {
        id: "terminal",
        name: "Terminal",
        kind: "terminal",
        icon: "terminal",
        candidates: &[],
        args: &[],
    },
];

fn expand_candidate(candidate: &str) -> PathBuf {
    if let Some(rest) = candidate.strip_prefix('$') {
        let split_index = rest.find(['/', '\\']).unwrap_or(rest.len());
        let var_name = &rest[..split_index];
        let tail = &rest[split_index..];
        if let Ok(value) = env::var(var_name) {
            let mut path = PathBuf::from(value);
            let tail = tail.trim_start_matches(['/', '\\']);
            if !tail.is_empty() {
                for part in tail.split(['/', '\\']) {
                    if !part.is_empty() {
                        path.push(part);
                    }
                }
            }
            return path;
        }
    }
    PathBuf::from(candidate)
}

fn find_in_path(program: &str) -> Option<String> {
    if program.trim().is_empty() {
        return None;
    }
    if program.contains('/') || program.contains('\\') {
        let expanded = expand_candidate(program);
        return if expanded.is_file() {
            Some(program.to_string())
        } else {
            None
        };
    }
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let candidate = dir.join(program);
        // On Windows, an extensionless file (e.g. VS Code's `bin/code` shell
        // script) is not executable, so only accept it when the name already
        // carries an extension.
        #[cfg(windows)]
        let bare_ok = program.contains('.');
        #[cfg(not(windows))]
        let bare_ok = true;
        if bare_ok && candidate.is_file() {
            return Some(candidate.to_string_lossy().into_owned());
        }
        #[cfg(windows)]
        {
            if !program.contains('.') {
                let exts =
                    env::var("PATHEXT").unwrap_or_else(|_| ".EXE;.CMD;.BAT;.COM".to_string());
                for ext in exts.split(';') {
                    if ext.trim().is_empty() {
                        continue;
                    }
                    let c = dir.join(format!("{}{}", program, ext.trim().to_lowercase()));
                    if c.is_file() {
                        return Some(c.to_string_lossy().into_owned());
                    }
                    let c2 = dir.join(format!("{}{}", program, ext.trim()));
                    if c2.is_file() {
                        return Some(c2.to_string_lossy().into_owned());
                    }
                }
            }
        }
    }
    None
}

fn resolve_candidates(candidates: &[&str]) -> Option<String> {
    for candidate in candidates {
        let lower = candidate.to_lowercase();
        if lower.ends_with(".app") {
            let path = expand_candidate(candidate);
            if path.is_dir() {
                return Some(path.to_string_lossy().into_owned());
            }
            continue;
        }
        if candidate.starts_with('$') {
            let path = expand_candidate(candidate);
            if path.is_file() {
                return Some(path.to_string_lossy().into_owned());
            }
            continue;
        }
        if candidate.contains('/') || candidate.contains('\\') {
            let path = Path::new(candidate);
            if path.is_file() {
                return Some(candidate.to_string());
            }
            continue;
        }
        if let Some(found) = find_in_path(candidate) {
            return Some(found);
        }
    }
    None
}

fn terminal_program() -> String {
    #[cfg(target_os = "macos")]
    {
        "open -a Terminal".to_string()
    }
    #[cfg(windows)]
    {
        "wt".to_string()
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let mut candidates: Vec<String> = Vec::new();
        if let Ok(term) = env::var("TERMINAL") {
            if !term.trim().is_empty() {
                candidates.push(term);
            }
        }
        for c in [
            "x-terminal-emulator",
            "gnome-terminal",
            "konsole",
            "xfce4-terminal",
            "kitty",
            "alacritty",
        ] {
            candidates.push(c.to_string());
        }
        for c in candidates {
            if find_in_path(&c).is_some() {
                return c;
            }
        }
        "x-terminal-emulator".to_string()
    }
}

fn program_available(program: &str) -> bool {
    let lower = program.to_lowercase();
    if lower.ends_with(".app") {
        return expand_candidate(program).is_dir();
    }
    if program.starts_with('$') {
        return expand_candidate(program).exists();
    }
    find_in_path(program).is_some()
}

fn builtin_to_launcher(def: &Builtin) -> Launcher {
    if def.kind == "terminal" {
        return Launcher {
            id: def.id.to_string(),
            name: def.name.to_string(),
            kind: def.kind.to_string(),
            program: terminal_program(),
            args: Vec::new(),
            builtin: true,
            available: true,
            icon: Some(def.icon.to_string()),
        };
    }
    let resolved = resolve_candidates(def.candidates);
    let available = resolved.is_some();
    Launcher {
        id: def.id.to_string(),
        name: def.name.to_string(),
        kind: def.kind.to_string(),
        program: resolved.unwrap_or_default(),
        args: def.args.iter().map(|s| s.to_string()).collect(),
        builtin: true,
        available,
        icon: Some(def.icon.to_string()),
    }
}

fn stored_to_launcher(stored: &StoredLauncher) -> Launcher {
    Launcher {
        id: stored.id.clone(),
        name: stored.name.clone(),
        kind: "custom".to_string(),
        program: stored.program.clone(),
        args: stored.args.clone(),
        builtin: false,
        available: program_available(&stored.program),
        icon: stored.icon.clone(),
    }
}

fn load_custom(app: &AppHandle) -> Vec<StoredLauncher> {
    read_json::<Vec<StoredLauncher>>(app, LAUNCHERS_FILE)
}

#[tauri::command]
pub fn list_launchers(app: AppHandle) -> Vec<Launcher> {
    let mut list: Vec<Launcher> = BUILTINS.iter().map(builtin_to_launcher).collect();
    for stored in load_custom(&app) {
        list.push(stored_to_launcher(&stored));
    }
    list
}

#[tauri::command]
pub fn save_launcher(app: AppHandle, launcher: LauncherInput) -> AppResult<Launcher> {
    let name = launcher.name.trim().to_string();
    let program = launcher.program.trim().to_string();
    if name.is_empty() {
        return Err(AppError::new("INVALID_NAME", "launcher name is empty"));
    }
    if program.is_empty() {
        return Err(AppError::new("INVALID_INPUT", "launcher program is empty"));
    }
    let args: Vec<String> = launcher
        .args
        .into_iter()
        .map(|a| a.trim().to_string())
        .filter(|a| !a.is_empty())
        .collect();
    let mut list = load_custom(&app);
    let saved = if let Some(id) = launcher.id.filter(|id| !id.trim().is_empty()) {
        if let Some(existing) = list.iter_mut().find(|item| item.id == id) {
            existing.name = name;
            existing.program = program;
            existing.args = args;
            existing.icon = launcher.icon;
            existing.clone()
        } else {
            let mut id = id;
            if list.iter().any(|item| item.id == id) {
                id = unique_id("custom");
            }
            let stored = StoredLauncher {
                id,
                name,
                program,
                args,
                icon: launcher.icon,
            };
            list.push(stored.clone());
            stored
        }
    } else {
        let mut id = unique_id("custom");
        while list.iter().any(|item| item.id == id) {
            id.push('x');
        }
        let stored = StoredLauncher {
            id,
            name,
            program,
            args,
            icon: launcher.icon,
        };
        list.push(stored.clone());
        stored
    };
    write_json(&app, LAUNCHERS_FILE, &list)?;
    Ok(stored_to_launcher(&saved))
}

#[tauri::command]
pub fn delete_launcher(app: AppHandle, id: String) -> AppResult<()> {
    let mut list = load_custom(&app);
    let before = list.len();
    list.retain(|item| item.id != id);
    if list.len() == before {
        return Err(AppError::new("NOT_FOUND", "launcher not found"));
    }
    write_json(&app, LAUNCHERS_FILE, &list)
}

fn expand_args(template: &[String], paths: &[String]) -> Vec<String> {
    let template: Vec<String> = if template.is_empty() {
        vec!["{path}".to_string()]
    } else {
        template.to_vec()
    };
    let mut out = Vec::new();
    for tmpl in &template {
        if tmpl == "{paths}" {
            out.extend(paths.iter().cloned());
            continue;
        }
        if tmpl == "{names}" {
            for p in paths {
                if let Some(name) = Path::new(p).file_name() {
                    out.push(name.to_string_lossy().into_owned());
                }
            }
            continue;
        }
        let has_placeholder =
            tmpl.contains("{path}") || tmpl.contains("{dir}") || tmpl.contains("{name}");
        if !has_placeholder {
            out.push(tmpl.clone());
            continue;
        }
        for p in paths {
            let path = Path::new(p);
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let dir = if path.is_dir() {
                path.to_path_buf()
            } else {
                path.parent().map(|x| x.to_path_buf()).unwrap_or_default()
            };
            out.push(
                tmpl.replace("{path}", p)
                    .replace("{name}", &name)
                    .replace("{dir}", &dir.to_string_lossy()),
            );
        }
    }
    out
}

fn spawn_program(program: &str, args: &[String], cwd: Option<&Path>) -> AppResult<()> {
    let lower = program.to_lowercase();
    #[cfg(target_os = "macos")]
    if lower.ends_with(".app") {
        let mut cmd = Command::new("open");
        cmd.arg("-a").arg(program);
        cmd.args(args);
        cmd.spawn()
            .map_err(|err| AppError::new("LAUNCH_FAILED", format!("{program}: {err}")))?;
        return Ok(());
    }
    let mut cmd = Command::new(program);
    cmd.args(args);
    if let Some(cwd) = cwd {
        cmd.current_dir(cwd);
    }
    #[cfg(windows)]
    {
        // .cmd／.bat 由 Command 直接透過 cmd.exe 安全處理引數；
        // 加上 CREATE_NO_WINDOW 避免閃出主控台視窗。
        if lower.ends_with(".cmd") || lower.ends_with(".bat") {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
    }
    #[cfg(not(windows))]
    let _ = lower;
    cmd.spawn()
        .map_err(|err| AppError::new("LAUNCH_FAILED", format!("{program}: {err}")))?;
    Ok(())
}

/// 外部終端機視窗（僅供「開啟方式」內建 terminal launcher 使用）
pub fn open_in_terminal(dir: String) -> AppResult<()> {
    if is_virtual_remote_scheme(&dir) {
        return Err(AppError::new(
            "NOT_SUPPORTED",
            "無法在遠端位置開啟終端機",
        ));
    }
    if crate::commands::sftp::is_sftp_path(&dir) {
        return Err(AppError::new(
            "NOT_SUPPORTED",
            "無法在遠端 SFTP 位置開啟終端機",
        ));
    }
    let path = PathBuf::from(&dir);
    let target = if path.is_dir() {
        path
    } else {
        path.parent()
            .map(|p| p.to_path_buf())
            .ok_or_else(|| AppError::new("INVALID_PATH", "no parent directory"))?
    };
    if !target.is_dir() {
        return Err(AppError::new("NOT_FOUND", "directory not found"));
    }
    let target_str = target.to_string_lossy().into_owned();

    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg("-a")
            .arg("Terminal")
            .arg(&target_str)
            .spawn()
            .map_err(|err| AppError::new("LAUNCH_FAILED", err.to_string()))?;
        Ok(())
    }

    #[cfg(windows)]
    {
        if Command::new("wt")
            .arg("-d")
            .arg(&target_str)
            .spawn()
            .is_ok()
        {
            return Ok(());
        }
        // 不把路徑拼進 cmd 命令列（目錄名含 & 會被 cmd 當命令分隔符執行）；
        // 以 current_dir 指定起始目錄，start 開出的 cmd 繼承之。
        Command::new("cmd")
            .args(["/C", "start", "", "cmd", "/K"])
            .current_dir(&target)
            .spawn()
            .map_err(|err| AppError::new("LAUNCH_FAILED", err.to_string()))?;
        Ok(())
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let mut candidates: Vec<String> = Vec::new();
        if let Ok(term) = env::var("TERMINAL") {
            if !term.trim().is_empty() {
                candidates.push(term);
            }
        }
        for c in [
            "x-terminal-emulator",
            "gnome-terminal",
            "konsole",
            "xfce4-terminal",
            "kitty",
            "alacritty",
        ] {
            candidates.push(c.to_string());
        }
        for term in candidates {
            let mut cmd = Command::new(&term);
            let base = Path::new(&term)
                .file_name()
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            if base.starts_with("gnome-terminal") || base.starts_with("xfce4-terminal") {
                cmd.arg("--working-directory").arg(&target_str);
            } else if base.starts_with("konsole") {
                cmd.arg("--workdir").arg(&target_str);
            }
            cmd.current_dir(&target);
            if cmd.spawn().is_ok() {
                return Ok(());
            }
        }
        Err(AppError::new("LAUNCH_FAILED", "no terminal emulator found"))
    }
}

fn open_with_launcher_impl(app: AppHandle, launcher_id: String, paths: Vec<String>) -> AppResult<()> {
    if paths.is_empty() {
        return Err(AppError::new("INVALID_INPUT", "no paths"));
    }
    for def in BUILTINS {
        if def.id == launcher_id {
            if def.kind == "terminal" {
                return open_in_terminal(paths[0].clone());
            }
            let launcher = builtin_to_launcher(def);
            if !launcher.available {
                return Err(AppError::new("LAUNCHER_UNAVAILABLE", def.name));
            }
            let args = expand_args(&launcher.args, &paths);
            let cwd = Path::new(&paths[0]).parent();
            return spawn_program(&launcher.program, &args, cwd);
        }
    }

    let custom = load_custom(&app)
        .into_iter()
        .find(|item| item.id == launcher_id)
        .ok_or_else(|| AppError::new("LAUNCHER_NOT_FOUND", "launcher not found"))?;
    if !program_available(&custom.program) {
        return Err(AppError::new("LAUNCHER_UNAVAILABLE", custom.name));
    }
    let args = expand_args(&custom.args, &paths);
    spawn_program(&custom.program, &args, Path::new(&paths[0]).parent())
}

/// smb://、webdav://、computer:// 等虛擬遠端 scheme（sftp:// 由專屬流程處理）。
/// 單斜線／反斜線變體（smb:/server）也拒絕，避免偽裝成本機相對路徑；
/// sftp 的非標準變體（sftp:/host）同樣拒絕，標準 sftp:// 不在此列。
fn is_virtual_remote_scheme(path: &str) -> bool {
    let lower = path.trim_start().to_ascii_lowercase();
    for scheme in ["smb", "webdav", "computer"] {
        if lower.starts_with(&format!("{scheme}:/")) || lower.starts_with(&format!("{scheme}:\\"))
        {
            return true;
        }
    }
    (lower.starts_with("sftp:/") && !lower.starts_with("sftp://"))
        || lower.starts_with("sftp:\\")
}

/// 回傳第一個不存在的本機路徑（斷裂 symlink 以 symlink_metadata 視為存在）。
fn first_missing_path<'a>(paths: &'a [String]) -> Option<&'a str> {
    paths
        .iter()
        .find(|p| std::fs::symlink_metadata(p.as_str()).is_err())
        .map(|p| p.as_str())
}

#[tauri::command]
pub async fn open_with_launcher(
    app: AppHandle,
    launcher_id: String,
    paths: Vec<String>,
) -> AppResult<()> {
    // 虛擬遠端 scheme 不可當本機路徑送給啟動器（可能誤開同名本機路徑）；
    // SFTP 檔案另有 materialize 流程，SFTP 目錄在下方明確拒絕。
    if paths.iter().any(|p| is_virtual_remote_scheme(p)) {
        return Err(AppError::new(
            "NOT_SUPPORTED",
            "無法以外部程式開啟遠端目錄",
        ));
    }
    if paths.iter().any(|p| crate::commands::sftp::is_sftp_path(p)) {
        if paths
            .iter()
            .any(|p| crate::commands::sftp::is_sftp_path(p) && p.ends_with('/'))
        {
            return Err(AppError::new(
                "NOT_SUPPORTED",
                "無法以外部程式開啟遠端資料夾",
            ));
        }
        let mut local_paths: Vec<String> = Vec::with_capacity(paths.len());
        for path in &paths {
            if crate::commands::sftp::is_sftp_path(path) {
                if let Ok(Some(true)) = crate::commands::sftp::is_remote_dir(path).await {
                    return Err(AppError::new(
                        "NOT_SUPPORTED",
                        "無法以外部程式開啟遠端資料夾",
                    ));
                }
                let local = crate::commands::sftp::materialize_local(path).await?;
                local_paths.push(local.to_string_lossy().into_owned());
            } else {
                local_paths.push(path.clone());
            }
        }
        return open_with_launcher_impl(app, launcher_id, local_paths);
    }
    // 已刪除／不存在的路徑明確報錯，不讓啟動器 spawn 成功冒充開啟成功
    if let Some(missing) = first_missing_path(&paths) {
        return Err(AppError::new(
            "NOT_FOUND",
            format!("路徑不存在：{missing}"),
        ));
    }
    open_with_launcher_impl(app, launcher_id, paths)
}

#[tauri::command]
pub async fn open_default(app: AppHandle, path: String) -> AppResult<()> {
    let open_path = if crate::commands::sftp::is_sftp_path(&path) {
        if let Ok(Some(true)) = crate::commands::sftp::is_remote_dir(&path).await {
            return Err(AppError::new(
                "NOT_SUPPORTED",
                "無法以預設程式開啟遠端資料夾",
            ));
        }
        crate::commands::sftp::materialize_local(&path)
            .await?
            .to_string_lossy()
            .into_owned()
    } else {
        path
    };
    app.opener()
        .open_path(open_path, None::<&str>)
        .map_err(|err| AppError::new("OPEN_FAILED", err.to_string()))
}

#[tauri::command]
pub async fn print_file(path: String) -> AppResult<()> {
    let print_path = if crate::commands::sftp::is_sftp_path(&path) {
        if let Ok(Some(true)) = crate::commands::sftp::is_remote_dir(&path).await {
            return Err(AppError::new("NOT_SUPPORTED", "無法列印遠端資料夾"));
        }
        crate::commands::sftp::materialize_local(&path)
            .await?
            .to_string_lossy()
            .into_owned()
    } else {
        path
    };

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
        use windows::core::PCWSTR;
        let wide = |s: &str| -> Vec<u16> {
            std::ffi::OsStr::new(s)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect()
        };
        let verb = wide("print");
        let file = wide(&print_path);
        let result = unsafe {
            ShellExecuteW(
                None,
                PCWSTR(verb.as_ptr()),
                PCWSTR(file.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_HIDE,
            )
        };
        if result.0 as isize <= 32 {
            return Err(AppError::new(
                "PRINT_FAILED",
                format!("ShellExecute print failed: {}", result.0 as isize),
            ));
        }
        Ok(())
    }

    #[cfg(not(target_os = "windows"))]
    {
        Command::new("lp")
            .arg(&print_path)
            .spawn()
            .map_err(|err| AppError::new("PRINT_FAILED", format!("lp: {err}")))?;
        Ok(())
    }
}

#[tauri::command]
pub fn reveal_in_file_manager(app: AppHandle, path: String) -> AppResult<()> {
    if crate::commands::sftp::is_sftp_path(&path) {
        return Err(AppError::new(
            "NOT_SUPPORTED",
            "無法在系統檔案總管中顯示遠端檔案",
        ));
    }
    app.opener()
        .reveal_item_in_dir(path)
        .map_err(|err| AppError::new("OPEN_FAILED", err.to_string()))
}

#[cfg(test)]
mod tests {
    use super::{first_missing_path, is_virtual_remote_scheme};

    #[test]
    fn virtual_remote_schemes_rejected_local_paths_kept() {
        assert!(is_virtual_remote_scheme("smb://server/share"));
        assert!(is_virtual_remote_scheme("webdav://host/dav"));
        assert!(is_virtual_remote_scheme("computer://"));
        assert!(is_virtual_remote_scheme("  SMB://server/share"));
        assert!(!is_virtual_remote_scheme(r"C:\Users\demo"));
        assert!(!is_virtual_remote_scheme(r"\\server\share\dir"));
        assert!(!is_virtual_remote_scheme("/home/demo"));
        assert!(!is_virtual_remote_scheme("sftp://user@host/x"));
        // 單斜線／反斜線偽裝變體
        assert!(is_virtual_remote_scheme("smb:/server/share"));
        assert!(is_virtual_remote_scheme(r"webdav:\\host\dav"));
        assert!(is_virtual_remote_scheme("computer:/"));
        assert!(is_virtual_remote_scheme("sftp:/user@host/x"));
        assert!(is_virtual_remote_scheme(r"sftp:\user@host\x"));
        // 本機路徑含 scheme 字樣不誤擋
        assert!(!is_virtual_remote_scheme("/home/demo/smb://x"));
        assert!(!is_virtual_remote_scheme(r"C:\demo\sftp:\x"));
    }

    #[test]
    fn missing_local_path_detected() {
        let dir = std::env::temp_dir();
        let existing = vec![dir.to_string_lossy().into_owned()];
        assert_eq!(first_missing_path(&existing), None);
        let missing = vec![
            dir.to_string_lossy().into_owned(),
            dir.join("filemgra-no-such-entry-xyz")
                .to_string_lossy()
                .into_owned(),
        ];
        assert!(first_missing_path(&missing).is_some());
    }
}
