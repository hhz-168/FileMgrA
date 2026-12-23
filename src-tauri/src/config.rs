use crate::error::{AppError, AppResult};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::fs;
use std::path::PathBuf;
use tauri::{AppHandle, Manager};

/// Demo/mock injection point: when FILEMGRA_DEMO_DIR is set, all config
/// (settings.json, network.json, ...) is read/written inside that directory
/// instead of the real user config dir, so screenshots/tests never touch
/// real settings. An optional demo.json in that dir describes the scene
/// (see load_demo_scene). Normal mode is unchanged when unset.
pub fn demo_dir() -> Option<PathBuf> {
    std::env::var_os("FILEMGRA_DEMO_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

pub fn config_dir(app: &AppHandle) -> AppResult<PathBuf> {
    if let Some(dir) = demo_dir() {
        fs::create_dir_all(&dir).map_err(|err| AppError::from_io(&err, Some(&dir)))?;
        return Ok(dir);
    }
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

/// Scene description for demo mode (demo.json in FILEMGRA_DEMO_DIR), e.g.
/// { "terminalCommand": "ipconfig" }. Null outside demo mode.
#[tauri::command]
pub fn load_demo_scene() -> serde_json::Value {
    let Some(dir) = demo_dir() else {
        return serde_json::Value::Null;
    };
    let Ok(content) = fs::read_to_string(dir.join("demo.json")) else {
        return serde_json::Value::Null;
    };
    serde_json::from_str(&content).unwrap_or(serde_json::Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_dir_unset_by_default() {
        // Only assert the empty-filter logic via a scoped var set.
        unsafe { std::env::set_var("FILEMGRA_DEMO_DIR", "") };
        assert!(demo_dir().is_none());
        unsafe { std::env::set_var("FILEMGRA_DEMO_DIR", "/tmp/filemgra-demo-test") };
        assert_eq!(demo_dir(), Some(PathBuf::from("/tmp/filemgra-demo-test")));
        unsafe { std::env::remove_var("FILEMGRA_DEMO_DIR") };
    }
}
