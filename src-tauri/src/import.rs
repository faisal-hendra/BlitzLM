use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::paths::ensure_layout;
use crate::server::sanitize_name;

fn clone_copy(src: &Path, dst: &Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let status = Command::new("/bin/cp")
            .arg("-c")
            .arg(src)
            .arg(dst)
            .status()
            .map_err(|e| e.to_string())?;
        if status.success() {
            return Ok(());
        }
    }
    fs::copy(src, dst).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn import_paths_blocking(paths: Vec<PathBuf>, mode: &str) -> Result<Vec<String>, String> {
    let root = ensure_layout()?;
    let models_root = root.join("models");
    let mut imported = Vec::new();
    for src in paths {
        if !src
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("gguf"))
        {
            continue;
        }
        let stem = src
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "model".to_string());
        let mut dir = models_root.join(sanitize_name(&stem));
        let mut n = 2;
        while dir.exists() {
            dir = models_root.join(format!("{}-{}", sanitize_name(&stem), n));
            n += 1;
        }
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let dest = dir.join(src.file_name().unwrap_or_default());
        if mode == "move" {
            if fs::rename(&src, &dest).is_err() {
                clone_copy(&src, &dest)?;
                fs::remove_file(&src).map_err(|e| e.to_string())?;
            }
        } else {
            clone_copy(&src, &dest)?;
        }
        imported.push(
            dest.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
        );
    }
    Ok(imported)
}
