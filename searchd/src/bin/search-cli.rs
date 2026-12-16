//! Console client for the headless search daemon.
//!
//! `search` transparently ensures the daemon is running (requesting UAC
//! elevation when it is not) and then issues the query over the named pipe.

use filemgr_searchd::protocol::{
    DEFAULT_PIPE_NAME, Kind, MatchMode, Request, SearchQuery, SearchResponse, StatusInfo,
};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

fn main() -> ExitCode {
    #[cfg(not(windows))]
    {
        eprintln!("filemgr-search-cli 僅支援 Windows");
        return ExitCode::from(1);
    }

    #[cfg(windows)]
    {
        match run() {
            Ok(code) => code,
            Err(msg) => {
                eprintln!("錯誤: {msg}");
                ExitCode::from(1)
            }
        }
    }
}

#[cfg(windows)]
fn run() -> Result<ExitCode, String> {
    use filemgr_searchd::client;

    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut json = false;
    let mut no_launch = false;
    let mut filtered = Vec::with_capacity(args.len());
    for arg in args.drain(..) {
        match arg.as_str() {
            "--json" => json = true,
            "--no-launch" => no_launch = true,
            _ => filtered.push(arg),
        }
    }
    let Some(command) = filtered.first().cloned() else {
        print_usage();
        return Ok(ExitCode::from(2));
    };

    match command.as_str() {
        "search" => {
            let query = parse_search_args(&filtered[1..])?;
            let pong = if no_launch {
                client::ping()?
            } else {
                let exe = resolve_daemon_exe()?;
                client::ensure_daemon(&exe, DEFAULT_PIPE_NAME, Duration::from_secs(120))?
            };
            let _ = pong;
            let response = client::send_request(DEFAULT_PIPE_NAME, &Request::Search(query))?;
            if !response.ok {
                return Err(response.error.unwrap_or_else(|| "搜尋失敗".into()));
            }
            let result = response.search.ok_or("搜尋服務未回傳結果")?;
            if json {
                println!("{}", serde_json::to_string_pretty(&result).unwrap());
            } else {
                print_search_result(&result);
            }
            Ok(ExitCode::SUCCESS)
        }
        "status" => {
            let response = client::send_request(DEFAULT_PIPE_NAME, &Request::Status)?;
            if !response.ok {
                return Err(response.error.unwrap_or_else(|| "查詢狀態失敗".into()));
            }
            let status = response.status.ok_or("搜尋服務未回傳狀態")?;
            if json {
                println!("{}", serde_json::to_string_pretty(&status).unwrap());
            } else {
                print_status(&status);
            }
            Ok(ExitCode::SUCCESS)
        }
        "ping" => {
            let pong = client::ping()?;
            if json {
                println!("{}", serde_json::to_string_pretty(&pong).unwrap());
            } else {
                println!(
                    "執行中 pid={} version={} ready={}",
                    pong.pid, pong.version, pong.ready
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        "stop" => match client::send_request(DEFAULT_PIPE_NAME, &Request::Shutdown) {
            Ok(resp) if resp.ok => {
                println!("已通知搜尋服務結束");
                Ok(ExitCode::SUCCESS)
            }
            Ok(resp) => Err(resp.error.unwrap_or_else(|| "結束失敗".into())),
            Err(_) => {
                println!("搜尋服務未執行");
                Ok(ExitCode::SUCCESS)
            }
        },
        "help" | "--help" | "-h" => {
            print_usage();
            Ok(ExitCode::SUCCESS)
        }
        other => Err(format!("未知的子命令: {other}")),
    }
}

#[cfg(windows)]
fn resolve_daemon_exe() -> Result<PathBuf, String> {
    if let Ok(p) = std::env::var("FILEMGR_SEARCHD_EXE") {
        let path = PathBuf::from(p);
        if path.is_file() {
            return Ok(path);
        }
        return Err(format!(
            "環境變數 FILEMGR_SEARCHD_EXE 指向的檔案不存在: {}",
            path.display()
        ));
    }
    let exe = std::env::current_exe().map_err(|e| format!("無法取得目前執行檔路徑: {e}"))?;
    let dir = exe
        .parent()
        .ok_or_else(|| "無法取得目前執行檔目錄".to_string())?;
    let candidate = dir.join("filemgr-searchd.exe");
    if candidate.is_file() {
        return Ok(candidate);
    }
    Err(format!(
        "找不到搜尋服務程式 {}，請將 filemgr-searchd.exe 放在同一目錄或設定 FILEMGR_SEARCHD_EXE",
        candidate.display()
    ))
}

#[cfg(windows)]
fn parse_search_args(args: &[String]) -> Result<SearchQuery, String> {
    let mut query = SearchQuery::default();
    let mut positional: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i < args.len() {
        let arg = &args[i];
        let mut next_value = |name: &str| -> Result<String, String> {
            i += 1;
            args.get(i)
                .cloned()
                .ok_or_else(|| format!("{name} 缺少參數值"))
        };
        match arg.as_str() {
            "--mode" => {
                let v = next_value("--mode")?;
                query.mode = match v.as_str() {
                    "name" => MatchMode::Name,
                    "path" => MatchMode::Path,
                    "regex" => MatchMode::Regex,
                    _ => return Err(format!("未知的 --mode: {v}（可用 name|path|regex）")),
                };
            }
            "--path" => query.path = Some(next_value("--path")?),
            "--drive" => query.drive = Some(next_value("--drive")?),
            "--kind" => {
                let v = next_value("--kind")?;
                query.kind = match v.as_str() {
                    "any" => Kind::Any,
                    "file" => Kind::File,
                    "dir" => Kind::Dir,
                    _ => return Err(format!("未知的 --kind: {v}（可用 any|file|dir）")),
                };
            }
            "--limit" => {
                let v = next_value("--limit")?;
                query.max_results = v
                    .parse::<usize>()
                    .map_err(|_| format!("無效的 --limit: {v}"))?;
            }
            "--case-sensitive" => query.case_sensitive = true,
            "--hidden" => query.include_hidden = true,
            _ if arg.starts_with("--") => return Err(format!("未知的選項: {arg}")),
            _ => positional.push(arg.clone()),
        }
        i += 1;
    }
    // An empty keyword is allowed (useful together with --path / --drive /
    // --kind to enumerate everything in scope).
    query.query = positional.join(" ");
    Ok(query)
}

#[cfg(windows)]
fn print_search_result(result: &SearchResponse) {
    use std::io::Write;
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    for hit in &result.results {
        let _ = writeln!(out, "{}", hit.path);
    }
    let _ = out.flush();
    eprintln!(
        "共 {} 筆{}，顯示 {} 筆，耗時 {} ms",
        result.total,
        if result.truncated { "（已截斷）" } else { "" },
        result.returned,
        result.elapsed_ms
    );
}

#[cfg(windows)]
fn print_status(status: &StatusInfo) {
    println!(
        "搜尋服務 pid={} version={} ready={} 已執行 {} 秒",
        status.pid, status.version, status.ready, status.uptime_secs
    );
    if status.volumes.is_empty() {
        println!("  （找不到 NTFS 磁碟區）");
    }
    for vol in &status.volumes {
        println!(
            "  {} [{}] 索引 {} 筆, ready={}, indexing={}, journal={}, last_usn={}{}",
            vol.root,
            vol.drive,
            vol.entries,
            vol.ready,
            vol.indexing,
            vol.journal_id,
            vol.last_usn,
            vol.error
                .as_ref()
                .map(|e| format!(", error={e}"))
                .unwrap_or_default()
        );
    }
}

fn print_usage() {
    eprintln!(
        "用法:
  filemgr-search-cli [--json] search <關鍵字> [選項]
      --mode name|path|regex   比對模式（預設 name；name/path 支援 * ? 萬用字元）
      --path <目錄>            限定在此目錄之下
      --drive <C>              限定磁碟機
      --kind any|file|dir      限定類型
      --case-sensitive         區分大小寫
      --hidden                 包含隱藏/系統檔案
      --limit <N>              最多回傳筆數（預設 1000）
      --no-launch              服務未執行時直接失敗（不觸發 UAC 啟動）
  filemgr-search-cli [--json] status
  filemgr-search-cli [--json] ping
  filemgr-search-cli stop
  filemgr-search-cli help

環境變數:
  FILEMGR_SEARCHD_EXE  指定 filemgr-searchd.exe 的完整路徑"
    );
}
