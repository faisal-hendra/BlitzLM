use std::fs;
use std::path::{Path, PathBuf};

pub fn data_dir() -> Result<PathBuf, String> {
    let home = dirs::home_dir().ok_or_else(|| "could not determine home directory".to_string())?;
    Ok(home.join(".blitzlm"))
}

pub fn ensure_layout() -> Result<PathBuf, String> {
    let root = data_dir()?;
    for sub in ["runtime", "models", "downloads", "logs"] {
        fs::create_dir_all(root.join(sub)).map_err(|e| format!("{e}"))?;
    }
    Ok(root)
}

pub fn read_config(root: &Path) -> serde_json::Value {
    fs::read(root.join("config.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_else(|| serde_json::json!({}))
}

pub fn write_config(root: &Path, value: &serde_json::Value) -> Result<(), String> {
    let text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    fs::write(root.join("config.json"), text).map_err(|e| e.to_string())
}
