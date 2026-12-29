use std::fs;
use std::io::Write;
use std::path::Path;
use std::time::SystemTime;

use crate::models::{collect_gguf, scan_models};
use crate::paths::read_config;
use crate::runtimes::scan_runtimes;

fn mtime_nanos(path: &Path) -> u128 {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

pub fn runtime_signature(root: &Path) -> String {
    scan_runtimes(root)
        .iter()
        .map(|rt| format!("{}:{}", rt.name, mtime_nanos(Path::new(&rt.path))))
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn append_app_log(root: &Path, msg: &str) {
    let _ = fs::create_dir_all(root.join("logs"));
    if let Ok(mut f) = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(root.join("logs").join("app.log"))
    {
        let secs = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = writeln!(f, "[{secs}] {msg}");
    }
}

/// Channel for the launch-time auto-download when no runtime exists:
/// the last-used (or only) model's requirement, else upstream.
pub fn default_channel_for_autodownload(root: &Path) -> &'static str {
    let cfg = read_config(root);
    let models = scan_models(root);
    let chosen = models
        .iter()
        .find(|m| cfg.get("last_model_id").and_then(|v| v.as_str()) == Some(m.id.as_str()))
        .or_else(|| models.first());
    match chosen {
        Some(m) if m.needs_fork => "fork",
        _ => "upstream",
    }
}

pub fn library_signature(root: &Path) -> String {
    let mut parts: Vec<String> = Vec::new();
    for rt in scan_runtimes(root) {
        parts.push(format!(
            "R:{}:{}",
            rt.name,
            mtime_nanos(Path::new(&rt.path))
        ));
    }
    let mut ggufs = Vec::new();
    collect_gguf(&root.join("models"), &mut ggufs);
    ggufs.sort();
    for p in ggufs {
        let size = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
        parts.push(format!(
            "M:{}:{}:{}",
            p.to_string_lossy(),
            size,
            mtime_nanos(&p)
        ));
    }
    parts.join("\n")
}
