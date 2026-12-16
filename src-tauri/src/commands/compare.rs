use crate::error::{AppError, AppResult};
use crate::models::{CompareResult, DiffLine};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

const MAX_TEXT_BYTES: u64 = 512 * 1024;
const MAX_LINES: usize = 1500;

fn files_equal(path_a: &Path, path_b: &Path) -> AppResult<bool> {
    let mut fa = File::open(path_a).map_err(|err| AppError::from_io(&err, Some(path_a)))?;
    let mut fb = File::open(path_b).map_err(|err| AppError::from_io(&err, Some(path_b)))?;
    let mut buf_a = vec![0u8; 64 * 1024];
    let mut buf_b = vec![0u8; 64 * 1024];
    loop {
        let na = fa
            .read(&mut buf_a)
            .map_err(|err| AppError::from_io(&err, Some(path_a)))?;
        let nb = fb
            .read(&mut buf_b)
            .map_err(|err| AppError::from_io(&err, Some(path_b)))?;
        if na != nb {
            return Ok(false);
        }
        if na == 0 {
            return Ok(true);
        }
        if buf_a[..na] != buf_b[..nb] {
            return Ok(false);
        }
    }
}

fn decode_lines(bytes: &[u8]) -> Option<Vec<String>> {
    if bytes.contains(&0) {
        return None;
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        return None;
    };
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    Some(
        text.lines()
            .map(|line| line.trim_end_matches('\r').to_string())
            .collect(),
    )
}

fn build_diff(a: &[String], b: &[String]) -> Vec<DiffLine> {
    let n = a.len();
    let m = b.len();
    let width = m + 1;
    let mut dp = vec![0u32; (n + 1) * width];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i * width + j] = if a[i] == b[j] {
                dp[(i + 1) * width + (j + 1)] + 1
            } else {
                dp[(i + 1) * width + j].max(dp[i * width + (j + 1)])
            };
        }
    }
    let mut lines = Vec::new();
    let mut i = 0usize;
    let mut j = 0usize;
    let mut a_no = 1usize;
    let mut b_no = 1usize;
    while i < n && j < m {
        if a[i] == b[j] {
            lines.push(DiffLine {
                kind: "equal".into(),
                text: a[i].clone(),
                a_line: Some(a_no),
                b_line: Some(b_no),
            });
            i += 1;
            j += 1;
            a_no += 1;
            b_no += 1;
        } else if dp[(i + 1) * width + j] >= dp[i * width + (j + 1)] {
            lines.push(DiffLine {
                kind: "del".into(),
                text: a[i].clone(),
                a_line: Some(a_no),
                b_line: None,
            });
            i += 1;
            a_no += 1;
        } else {
            lines.push(DiffLine {
                kind: "add".into(),
                text: b[j].clone(),
                a_line: None,
                b_line: Some(b_no),
            });
            j += 1;
            b_no += 1;
        }
    }
    while i < n {
        lines.push(DiffLine {
            kind: "del".into(),
            text: a[i].clone(),
            a_line: Some(a_no),
            b_line: None,
        });
        i += 1;
        a_no += 1;
    }
    while j < m {
        lines.push(DiffLine {
            kind: "add".into(),
            text: b[j].clone(),
            a_line: None,
            b_line: Some(b_no),
        });
        j += 1;
        b_no += 1;
    }
    lines
}

fn compare_blocking(path_a: String, path_b: String) -> AppResult<CompareResult> {
    let pa = PathBuf::from(&path_a);
    let pb = PathBuf::from(&path_b);
    let meta_a = fs::metadata(&pa).map_err(|err| AppError::from_io(&err, Some(&pa)))?;
    let meta_b = fs::metadata(&pb).map_err(|err| AppError::from_io(&err, Some(&pb)))?;
    if meta_a.is_dir() || meta_b.is_dir() {
        return Err(AppError::new("INVALID_INPUT", "cannot compare directories"));
    }
    let size_a = meta_a.len();
    let size_b = meta_b.len();

    // 先快速判斷是否完全相同
    if size_a == size_b && files_equal(&pa, &pb)? {
        return Ok(CompareResult {
            same: true,
            binary: false,
            size_a,
            size_b,
            truncated: false,
            lines: Vec::new(),
        });
    }

    // 過大檔案只做位元組比較，不產生逐行差異
    if size_a > MAX_TEXT_BYTES || size_b > MAX_TEXT_BYTES {
        return Ok(CompareResult {
            same: false,
            binary: false,
            size_a,
            size_b,
            truncated: true,
            lines: Vec::new(),
        });
    }

    let bytes_a = fs::read(&pa).map_err(|err| AppError::from_io(&err, Some(&pa)))?;
    let bytes_b = fs::read(&pb).map_err(|err| AppError::from_io(&err, Some(&pb)))?;

    let (Some(lines_a), Some(lines_b)) = (decode_lines(&bytes_a), decode_lines(&bytes_b)) else {
        return Ok(CompareResult {
            same: false,
            binary: true,
            size_a,
            size_b,
            truncated: false,
            lines: Vec::new(),
        });
    };

    if lines_a.len() > MAX_LINES || lines_b.len() > MAX_LINES {
        return Ok(CompareResult {
            same: false,
            binary: false,
            size_a,
            size_b,
            truncated: true,
            lines: Vec::new(),
        });
    }

    if lines_a == lines_b {
        // 內容行相同但結尾換行不同
        return Ok(CompareResult {
            same: true,
            binary: false,
            size_a,
            size_b,
            truncated: false,
            lines: Vec::new(),
        });
    }

    let lines = build_diff(&lines_a, &lines_b);
    Ok(CompareResult {
        same: false,
        binary: false,
        size_a,
        size_b,
        truncated: false,
        lines,
    })
}

#[tauri::command]
pub async fn compare_files(path_a: String, path_b: String) -> AppResult<CompareResult> {
    let mut a = path_a;
    let mut b = path_b;
    if crate::commands::sftp::is_sftp_path(&a) {
        if let Ok(Some(true)) = crate::commands::sftp::is_remote_dir(&a).await {
            return Err(AppError::new("INVALID_INPUT", "cannot compare directories"));
        }
        a = crate::commands::sftp::materialize_local(&a)
            .await?
            .to_string_lossy()
            .into_owned();
    }
    if crate::commands::sftp::is_sftp_path(&b) {
        if let Ok(Some(true)) = crate::commands::sftp::is_remote_dir(&b).await {
            return Err(AppError::new("INVALID_INPUT", "cannot compare directories"));
        }
        b = crate::commands::sftp::materialize_local(&b)
            .await?
            .to_string_lossy()
            .into_owned();
    }
    tauri::async_runtime::spawn_blocking(move || compare_blocking(a, b))
        .await
        .map_err(|err| AppError::new("TASK_ERROR", err.to_string()))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("filemgra-compare-{tag}-{ms}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn identical_files_are_same() {
        let dir = temp_dir("same");
        let a = dir.join("a.txt");
        let b = dir.join("b.txt");
        fs::write(&a, "hello\nworld\n").unwrap();
        fs::write(&b, "hello\nworld\n").unwrap();
        let result = compare_blocking(
            a.to_string_lossy().into_owned(),
            b.to_string_lossy().into_owned(),
        )
        .unwrap();
        assert!(result.same);
        assert!(result.lines.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn text_diff_reports_added_and_removed_lines() {
        let dir = temp_dir("diff");
        let a = dir.join("a.txt");
        let b = dir.join("b.txt");
        fs::write(&a, "one\ntwo\nthree\n").unwrap();
        fs::write(&b, "one\nTWO\nthree\nfour\n").unwrap();
        let result = compare_blocking(
            a.to_string_lossy().into_owned(),
            b.to_string_lossy().into_owned(),
        )
        .unwrap();
        assert!(!result.same);
        assert!(!result.binary);
        let added = result.lines.iter().filter(|l| l.kind == "add").count();
        let removed = result.lines.iter().filter(|l| l.kind == "del").count();
        assert_eq!(added, 2);
        assert_eq!(removed, 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn binary_files_are_detected() {
        let dir = temp_dir("bin");
        let a = dir.join("a.bin");
        let b = dir.join("b.bin");
        fs::write(&a, [0u8, 1, 2, 3]).unwrap();
        fs::write(&b, [0u8, 1, 9, 3]).unwrap();
        let result = compare_blocking(
            a.to_string_lossy().into_owned(),
            b.to_string_lossy().into_owned(),
        )
        .unwrap();
        assert!(!result.same);
        assert!(result.binary);
        let _ = fs::remove_dir_all(&dir);
    }
}
