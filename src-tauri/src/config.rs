use crate::error::{AppError, AppResult};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::fs;
use std::path::PathBuf;
use tauri::{AppHandle, Manager};

pub fn config_dir(app: &AppHandle) -> AppResult<PathBuf> {
    let dir = app
        .path()
        .app_config_dir()
        .map_err(|err| AppError::new("CONFIG_ERROR", err.to_string()))?;
    fs::create_dir_all(&dir).map_err(|err| AppError::from_io(&err, Some(&dir)))?;
    Ok(dir)
}

pub fn config_file(app: &AppHandle, file: &str) -> AppResult<PathBuf> {
    Ok(config_dir(app)?.join(file))
}

pub fn read_json<T: DeserializeOwned + Default>(app: &AppHandle, file: &str) -> T {
    let Ok(path) = config_file(app, file) else {
        return T::default();
    };
    let Ok(content) = fs::read_to_string(&path) else {
        return T::default();
    };
    match serde_json::from_str(&content) {
        Ok(value) => value,
        Err(_) => {
            // 解析失敗：保留一份備份，避免下次儲存直接覆蓋掉損壞的原檔
            let backup = path.with_extension("json.bak");
            let _ = fs::copy(&path, backup);
            T::default()
        }
    }
}

pub fn write_json<T: Serialize>(app: &AppHandle, file: &str, value: &T) -> AppResult<()> {
    let path = config_file(app, file)?;
    let content = serde_json::to_string_pretty(value)?;
    // 原子寫入：先寫暫存檔再 rename，避免寫到一半損壞設定檔
    let tmp = path.with_extension(format!("json.tmp-{}", std::process::id()));
    fs::write(&tmp, content).map_err(|err| AppError::from_io(&err, Some(&tmp)))?;
    if let Err(err) = fs::rename(&tmp, &path) {
        let _ = fs::remove_file(&tmp);
        return Err(AppError::from_io(&err, Some(&path)));
    }
    Ok(())
}

#[tauri::command]
pub fn load_settings(app: AppHandle) -> serde_json::Value {
    let value: serde_json::Value = read_json(&app, "settings.json");
    if value.is_object() {
        value
    } else {
        serde_json::json!({})
    }
}

#[tauri::command]
pub fn save_settings(app: AppHandle, settings: serde_json::Value) -> AppResult<()> {
    write_json(&app, "settings.json", &settings)
}
