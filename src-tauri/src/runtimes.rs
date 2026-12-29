use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

use tauri::Emitter;

use crate::types::SharedInner;

pub fn server_exe_name() -> &'static str {
    if cfg!(windows) {
        "llama-server.exe"
    } else {
        "llama-server"
    }
}

fn arch_label() -> &'static str {
    if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    }
}

pub fn scan_runtimes(root: &Path) -> Vec<crate::types::RuntimeInfo> {
    use crate::types::RuntimeInfo;

    let runtime_root = root.join("runtime");
    let mut found: Vec<(SystemTime, RuntimeInfo)> = Vec::new();
    if let Ok(entries) = fs::read_dir(&runtime_root) {
        for entry in entries.flatten() {
            let dir = entry.path();
            if !dir.is_dir() {
                continue;
            }
            let server = dir.join(server_exe_name());
            if !server.exists() {
                continue;
            }
            let dirname = dir
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let channel = infer_channel(&dirname);
            let tag = dirname.clone();
            let mtime = fs::metadata(&dir)
                .and_then(|m| m.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            found.push((
                mtime,
                RuntimeInfo {
                    name: dirname,
                    channel,
                    tag,
                    path: dir.to_string_lossy().into_owned(),
                    server: server.to_string_lossy().into_owned(),
                },
            ));
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0));
    found.into_iter().map(|(_, r)| r).collect()
}

pub fn infer_channel(dirname: &str) -> String {
    let lower = dirname.to_lowercase();
    if lower.starts_with("fork") || lower.contains("prism") {
        "fork".to_string()
    } else if lower.starts_with("upstream") {
        "upstream".to_string()
    } else {
        "custom".to_string()
    }
}

pub fn find_runtime(root: &Path, channel: &str) -> Option<crate::types::RuntimeInfo> {
    scan_runtimes(root)
        .into_iter()
        .find(|r| r.channel == channel)
}

pub fn find_runtime_by_name(root: &Path, name: &str) -> Option<crate::types::RuntimeInfo> {
    scan_runtimes(root).into_iter().find(|r| r.name == name)
}

pub fn http_agent(timeout_secs: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(timeout_secs)))
        .build()
        .new_agent()
}

fn fetch_json(url: &str) -> Result<serde_json::Value, String> {
    use crate::types::USER_AGENT;
    let mut resp = http_agent(30)
        .get(url)
        .header("User-Agent", USER_AGENT)
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("request to {url} failed: {e}"))?;
    if resp.status() != 200 {
        return Err(format!("request to {url} returned HTTP {}", resp.status()));
    }
    let bytes = resp
        .body_mut()
        .read_to_vec()
        .map_err(|e| format!("failed to read response from {url}: {e}"))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("invalid JSON from {url}: {e}"))
}

fn asset_matches(name: &str) -> bool {
    let lower = name.to_lowercase();
    if !(lower.ends_with(".tar.gz") || lower.ends_with(".zip")) {
        return false;
    }
    if ["cuda", "rocm", "hip", "vulkan", "sycl"]
        .iter()
        .any(|bad| lower.contains(bad))
    {
        return false;
    }
    let arch = arch_label();
    let want: String = match std::env::consts::OS {
        "macos" => format!("bin-macos-{arch}"),
        "windows" => format!("bin-win-{arch}"),
        "linux" => {
            if arch == "arm64" {
                "bin-ubuntu-arm64".to_string()
            } else {
                "bin-ubuntu-x64".to_string()
            }
        }
        _ => return false,
    };
    lower.contains(&want)
}

fn latest_release_asset(channel: &str) -> Result<(String, String), String> {
    use crate::types::{LLAMACPP_REPO, PRISMML_REPO};

    let find_in = |release: &serde_json::Value| -> Option<(String, String)> {
        let tag = release.get("tag_name")?.as_str()?.to_string();
        for asset in release.get("assets")?.as_array()? {
            let name = asset.get("name")?.as_str()?;
            if asset_matches(name) {
                let url = asset.get("browser_download_url")?.as_str()?;
                return Some((tag, url.to_string()));
            }
        }
        None
    };

    if channel == "fork" {
        let releases = fetch_json(PRISMML_REPO)?;
        for rel in releases.as_array().cloned().unwrap_or_default() {
            if let Some(found) = find_in(&rel) {
                return Ok(found);
            }
        }
        Err("no recent PrismML fork release contains a build for this platform".into())
    } else {
        let release = fetch_json(LLAMACPP_REPO)?;
        find_in(&release)
            .ok_or_else(|| "latest upstream release has no build for this platform".to_string())
    }
}

pub fn download_file(
    app: &tauri::AppHandle,
    url: &str,
    dest: &Path,
    channel: &str,
) -> Result<(), String> {
    use crate::types::{DownloadProgress, USER_AGENT};

    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let resp = ureq::Agent::config_builder()
        .build()
        .new_agent()
        .get(url)
        .header("User-Agent", USER_AGENT)
        .call()
        .map_err(|e| format!("download request failed: {e}"))?;
    if resp.status() != 200 {
        return Err(format!("download returned HTTP {}", resp.status()));
    }
    let total: u64 = resp
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let mut reader = resp.into_body().into_reader();
    let mut file = fs::File::create(dest).map_err(|e| e.to_string())?;
    let mut buf = [0u8; 64 * 1024];
    let mut downloaded: u64 = 0;
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("download interrupted: {e}"))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        downloaded += n as u64;
        let _ = app.emit(
            "download-progress",
            DownloadProgress {
                channel: channel.to_string(),
                downloaded,
                total,
            },
        );
    }
    Ok(())
}

fn extract_tar_gz(archive: &Path, dest: &Path) -> Result<(), String> {
    let file = fs::File::open(archive).map_err(|e| e.to_string())?;
    let decoder = flate2::read::GzDecoder::new(file);
    let mut tar = tar::Archive::new(decoder);
    tar.unpack(dest)
        .map_err(|e| format!("failed to extract archive: {e}"))
}

fn extract_zip(archive: &Path, dest: &Path) -> Result<(), String> {
    let file = fs::File::open(archive).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
        let Some(rel) = entry.enclosed_name() else {
            continue;
        };
        let out = dest.join(rel);
        #[cfg(unix)]
        {
            if entry.unix_mode().is_some_and(|m| m & 0o170000 == 0o120000) {
                let mut target = String::new();
                let _ = entry.read_to_string(&mut target);
                if let Some(parent) = out.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                let _ = std::os::unix::fs::symlink(&target, &out);
                continue;
            }
        }
        if entry.is_dir() {
            fs::create_dir_all(&out).map_err(|e| e.to_string())?;
        } else {
            if let Some(parent) = out.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let mut f = fs::File::create(&out).map_err(|e| e.to_string())?;
            std::io::copy(&mut entry, &mut f).map_err(|e| e.to_string())?;
            #[cfg(unix)]
            if let Some(mode) = entry.unix_mode() {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&out, fs::Permissions::from_mode(mode & 0o777));
            }
        }
    }
    Ok(())
}

fn flatten_single_dir(dir: &Path) -> Result<(), String> {
    let entries: Vec<_> = fs::read_dir(dir)
        .map_err(|e| e.to_string())?
        .flatten()
        .collect();
    if entries.len() == 1 && entries[0].path().is_dir() {
        let sub = entries[0].path();
        for e in fs::read_dir(&sub).map_err(|e| e.to_string())?.flatten() {
            fs::rename(e.path(), dir.join(e.file_name())).map_err(|e| e.to_string())?;
        }
        let _ = fs::remove_dir(&sub);
    }
    Ok(())
}

fn find_server_exe(dir: &Path) -> Option<PathBuf> {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        if let Ok(entries) = fs::read_dir(&d) {
            for e in entries.flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.file_name().is_some_and(|n| n == server_exe_name()) {
                    return Some(p);
                }
            }
        }
    }
    None
}

#[cfg(unix)]
pub fn chmod_executable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(meta) = fs::metadata(path) {
        let mode = meta.permissions().mode() | 0o755;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(mode));
    }
}
#[cfg(not(unix))]
pub fn chmod_executable(_path: &Path) {}

#[cfg(target_os = "macos")]
fn synthesize_macos_lib_links(runtime_dir: &Path) {
    let Ok(entries) = fs::read_dir(runtime_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let lib = entry.path();
        if !lib.is_file() || lib.extension().is_none_or(|x| x != "dylib") {
            continue;
        }
        let Ok(out) = Command::new("/usr/bin/otool").arg("-D").arg(&lib).output() else {
            continue;
        };
        let text = String::from_utf8_lossy(&out.stdout);
        let Some(id_name) = text.lines().last().map(|s| s.trim()) else {
            continue;
        };
        let Some(short) = id_name.strip_prefix("@rpath/") else {
            continue;
        };
        let link = runtime_dir.join(short);
        let fname = lib.file_name().unwrap_or_default();
        if link != lib && !link.exists() {
            let _ = std::os::unix::fs::symlink(fname, &link);
        }
    }
}
#[cfg(not(target_os = "macos"))]
fn synthesize_macos_lib_links(_runtime_dir: &Path) {}

pub fn prepare_runtime_dir(runtime_dir: &Path) {
    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("/usr/bin/xattr")
            .arg("-dr")
            .arg("com.apple.quarantine")
            .arg(runtime_dir)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        synthesize_macos_lib_links(runtime_dir);
    }
    chmod_executable(&runtime_dir.join(server_exe_name()));
    #[cfg(unix)]
    if let Ok(entries) = fs::read_dir(runtime_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("llama-") || name.starts_with("ggml-") {
                chmod_executable(&path);
            }
        }
    }
}

pub fn ensure_runtime(
    app: &tauri::AppHandle,
    root: &Path,
    channel: &str,
    runtime_name: Option<&str>,
    inner: &SharedInner,
) -> Result<PathBuf, String> {
    if let Some(name) = runtime_name {
        return match find_runtime_by_name(root, name) {
            Some(rt) => {
                let path = PathBuf::from(&rt.path);
                prepare_runtime_dir(&path);
                Ok(path)
            }
            None => Err(format!("runtime '{name}' not found in ~/.blitzlm/runtime")),
        };
    }

    if let Some(rt) = find_runtime(root, channel) {
        let path = PathBuf::from(&rt.path);
        prepare_runtime_dir(&path);
        return Ok(path);
    }
    if let Some(rt) = scan_runtimes(root).into_iter().next() {
        let path = PathBuf::from(&rt.path);
        prepare_runtime_dir(&path);
        return Ok(path);
    }

    {
        let mut guard = inner
            .lock()
            .map_err(|_| "internal state lock poisoned".to_string())?;
        if guard.downloading {
            drop(guard);
            for _ in 0..300 {
                if let Some(rt) = scan_runtimes(root).into_iter().next() {
                    let path = PathBuf::from(&rt.path);
                    prepare_runtime_dir(&path);
                    return Ok(path);
                }
                std::thread::sleep(Duration::from_secs(2));
            }
            return Err("timed out waiting for the runtime download to finish".into());
        }
        guard.downloading = true;
    }

    let download_result = (|| -> Result<PathBuf, String> {
        let (tag, url) = latest_release_asset(channel)?;
        let archive_name = url
            .rsplit('/')
            .next()
            .unwrap_or("runtime.tar.gz")
            .to_string();
        let archive = root.join("downloads").join(&archive_name);
        download_file(app, &url, &archive, channel)?;

        let dest = root
            .join("runtime")
            .join(format!("{channel}-{tag}-{}", arch_label()));
        let stage = root
            .join("downloads")
            .join(format!("extract-{channel}-{tag}"));
        let _ = fs::remove_dir_all(&stage);
        fs::create_dir_all(&stage).map_err(|e| e.to_string())?;

        if archive_name.ends_with(".zip") {
            extract_zip(&archive, &stage)?;
        } else {
            extract_tar_gz(&archive, &stage)?;
        }
        flatten_single_dir(&stage)?;
        let server = find_server_exe(&stage)
            .ok_or_else(|| "downloaded runtime does not contain llama-server".to_string())?;
        let extracted_root = server.parent().unwrap_or(&stage).to_path_buf();
        if dest.exists() {
            let _ = fs::remove_dir_all(&dest);
        }
        fs::rename(&extracted_root, &dest)
            .map_err(|e| format!("failed to install runtime: {e}"))?;
        let _ = fs::remove_dir_all(&stage);
        prepare_runtime_dir(&dest);
        Ok(dest)
    })();

    if let Ok(mut guard) = inner.lock() {
        guard.downloading = false;
    }
    let dest = download_result?;
    let _ = app.emit(
        "runtime-downloaded",
        serde_json::json!({
            "channel": channel,
            "name": dest.file_name().unwrap_or_default().to_string_lossy(),
        }),
    );
    Ok(dest)
}
