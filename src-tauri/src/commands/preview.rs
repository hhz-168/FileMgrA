use crate::error::{AppError, AppResult};
use crate::models::PreviewData;
use base64::Engine;
use std::fs;
use std::io::Read;
use std::path::PathBuf;

const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp"];
const TEXT_EXTS: &[&str] = &[
    "txt", "md", "markdown", "json", "toml", "yaml", "yml", "js", "mjs", "cjs", "ts", "tsx",
    "jsx", "svelte", "rs", "py", "html", "htm", "css", "scss", "less", "xml", "csv", "tsv",
    "sh", "zsh", "bash", "log", "ini", "conf", "cfg", "env", "c", "h", "cpp", "hpp", "cc",
    "java", "go", "rb", "php", "sql", "svg", "lock", "gitignore", "dockerfile", "vue",
];
const MAX_TEXT: u64 = 300 * 1024;

fn image_data_url(path: &PathBuf, max_side: u32) -> AppResult<String> {
    let img = image::open(path).map_err(|err| AppError::new("PREVIEW_FAILED", err.to_string()))?;
    let thumb = img.thumbnail(max_side, max_side);
    let mut buf = std::io::Cursor::new(Vec::new());
    thumb
        .write_to(&mut buf, image::ImageFormat::Png)
        .map_err(|err| AppError::new("PREVIEW_FAILED", err.to_string()))?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(buf.into_inner());
    Ok(format!("data:image/png;base64,{b64}"))
}

#[tauri::command]
pub async fn read_preview(path: String, max_side: Option<u32>) -> AppResult<PreviewData> {
    tauri::async_runtime::spawn_blocking(move || {
        let p = PathBuf::from(&path);
        let meta = fs::metadata(&p).map_err(|err| AppError::from_io(&err, Some(&p)))?;
        if meta.is_dir() {
            return Ok(PreviewData {
                kind: "none".into(),
                content: None,
                data_url: None,
                size: 0,
                truncated: false,
            });
        }
        let ext = p
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();

        if IMAGE_EXTS.contains(&ext.as_str()) {
            let side = max_side.unwrap_or(900).clamp(64, 2048);
            let data_url = image_data_url(&p, side)?;
            return Ok(PreviewData {
                kind: "image".into(),
                content: None,
                data_url: Some(data_url),
                size: meta.len(),
                truncated: false,
            });
        }

        if TEXT_EXTS.contains(&ext.as_str()) || meta.len() <= 64 * 1024 {
            let file = fs::File::open(&p).map_err(|err| AppError::from_io(&err, Some(&p)))?;
            let mut buf = Vec::new();
            file.take(MAX_TEXT)
                .read_to_end(&mut buf)
                .map_err(|err| AppError::from_io(&err, Some(&p)))?;
            if !buf.contains(&0) {
                if let Ok(text) = String::from_utf8(buf) {
                    let truncated = meta.len() > MAX_TEXT;
                    return Ok(PreviewData {
                        kind: "text".into(),
                        content: Some(text),
                        data_url: None,
                        size: meta.len(),
                        truncated,
                    });
                }
            }
        }

        Ok(PreviewData {
            kind: "none".into(),
            content: None,
            data_url: None,
            size: meta.len(),
            truncated: false,
        })
    })
    .await
    .map_err(|err| AppError::new("TASK_ERROR", err.to_string()))?
}

#[tauri::command]
pub async fn get_thumbnail(path: String, size: Option<u32>) -> AppResult<Option<String>> {
    tauri::async_runtime::spawn_blocking(move || {
        let p = PathBuf::from(&path);
        let ext = p
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if !IMAGE_EXTS.contains(&ext.as_str()) {
            return Ok(None);
        }
        let side = size.unwrap_or(96).clamp(32, 512);
        match image_data_url(&p, side) {
            Ok(url) => Ok(Some(url)),
            Err(_) => Ok(None),
        }
    })
    .await
    .map_err(|err| AppError::new("TASK_ERROR", err.to_string()))?
}
