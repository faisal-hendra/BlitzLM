//! BlitzLM backend: model library management, llama.cpp runtime
//! auto-download (upstream + PrismML fork channels), llama-server
//! lifecycle, and opening the server's web UI in a native window.
//! All user data lives in `~/.blitzlm/` (see DESIGN.md).

use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_dialog::{DialogExt, FilePath};

const USER_AGENT: &str = "BlitzLM/0.1";
const LLAMACPP_REPO: &str = "https://api.github.com/repos/ggml-org/llama.cpp/releases/latest";
const PRISMML_REPO: &str =
    "https://api.github.com/repos/PrismML-Eng/llama.cpp/releases?per_page=30";

// ---------------------------------------------------------------------------
// Types shared with the frontend
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
struct ModelInfo {
    id: String,
    name: String,
    path: String,
    size: u64,
    arch: Option<String>,
    quant: String,
    context: Option<u64>,
    has_mmproj: bool,
    mmproj_path: Option<String>,
    needs_fork: bool,
    is_bonsai: bool,
}

#[derive(Debug, Clone, Serialize)]
struct RuntimeInfo {
    /// Folder name verbatim — this is the runtime's display/selection name.
    name: String,
    /// Inferred capability channel: "fork", "upstream", or "custom".
    channel: String,
    tag: String,
    path: String,
    server: String,
}

#[derive(Debug, Clone, Serialize)]
struct AppInfo {
    data_dir: String,
    models: Vec<ModelInfo>,
    runtimes: Vec<RuntimeInfo>,
    server_running: bool,
    port: u16,
    last_model_id: Option<String>,
    last_runtime_name: Option<String>,
    system_prompt: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
struct DownloadProgress {
    channel: String,
    downloaded: u64,
    total: u64,
}

#[derive(Debug, Default)]
struct Inner {
    child: Option<Child>,
    port: u16,
    downloading: bool,
}

type SharedInner = Arc<Mutex<Inner>>;

// ---------------------------------------------------------------------------
// Data directory layout (~/.blitzlm) and legacy migration
// ---------------------------------------------------------------------------

fn data_dir() -> Result<PathBuf, String> {
    let home = dirs::home_dir().ok_or_else(|| "could not determine home directory".to_string())?;
    Ok(home.join(".blitzlm"))
}

fn ensure_layout() -> Result<PathBuf, String> {
    let root = data_dir()?;
    for sub in ["runtime", "models", "downloads", "logs"] {
        fs::create_dir_all(root.join(sub)).map_err(|e| format!("{e}"))?;
    }
    Ok(root)
}

fn read_config(root: &Path) -> serde_json::Value {
    fs::read(root.join("config.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_else(|| serde_json::json!({}))
}

fn write_config(root: &Path, value: &serde_json::Value) -> Result<(), String> {
    let text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    fs::write(root.join("config.json"), text).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------
// GGUF header parsing (bounded reads of the header only)
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
struct GgufMeta {
    arch: Option<String>,
    name: Option<String>,
    context: Option<u64>,
    hadamard: bool,
    tensor_types: BTreeSet<u32>,
    chat_template: Option<String>,
}

struct HeaderReader {
    inner: BufReader<fs::File>,
}

impl HeaderReader {
    fn bytes(&mut self, n: usize) -> Result<Vec<u8>, String> {
        if n > 16 * 1024 * 1024 {
            return Err("gguf header field too large".into());
        }
        let mut buf = vec![0u8; n];
        self.inner
            .read_exact(&mut buf)
            .map_err(|e| format!("failed to read gguf header: {e}"))?;
        Ok(buf)
    }
    fn u32v(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.bytes(4)?.try_into().unwrap()))
    }
    fn u64v(&mut self) -> Result<u64, String> {
        Ok(u64::from_le_bytes(self.bytes(8)?.try_into().unwrap()))
    }
    fn string(&mut self) -> Result<String, String> {
        let len = usize::try_from(self.u64v()?).map_err(|_| "gguf string too large".to_string())?;
        let b = self.bytes(len)?;
        Ok(String::from_utf8_lossy(&b).into_owned())
    }
    fn skip(&mut self, n: u64) -> Result<(), String> {
        let n = i64::try_from(n).map_err(|_| "gguf field too large".to_string())?;
        self.inner.seek_relative(n).map_err(|e| e.to_string())
    }
    fn skip_value(&mut self, ty: u32) -> Result<(), String> {
        match ty {
            0 | 1 | 7 => self.skip(1),
            2 | 3 => self.skip(2),
            4..=6 => self.skip(4),
            10..=12 => self.skip(8),
            8 => {
                let len = self.u64v()?;
                self.skip(len)
            }
            9 => {
                let elem = self.u32v()?;
                let len = self.u64v()?;
                if len > 1_000_000 {
                    return Err("gguf array too large".into());
                }
                (0..len).try_for_each(|_| self.skip_value(elem))
            }
            _ => Err(format!("unknown gguf metadata type {ty}")),
        }
    }

    fn read_value(&mut self, key: &str, ty: u32, meta: &mut GgufMeta) -> Result<(), String> {
        let is_context = key.ends_with(".context_length");
        match (key, ty) {
            ("general.architecture", 8) => meta.arch = Some(self.string()?),
            ("general.name", 8) => meta.name = Some(self.string()?),
            ("tokenizer.chat_template", 8) => meta.chat_template = Some(self.string()?),
            (_, 4 | 5) if is_context => meta.context = Some(self.u32v()?.into()),
            (_, 10 | 11) if is_context => meta.context = Some(self.u64v()?),
            _ => return self.skip_value(ty),
        }
        Ok(())
    }
}

fn parse_gguf(path: &Path) -> GgufMeta {
    let mut meta = GgufMeta::default();
    let file = match fs::File::open(path) {
        Ok(f) => f,
        Err(_) => return meta,
    };
    let mut r = HeaderReader {
        inner: BufReader::new(file),
    };
    let _ = (|| -> Result<(), String> {
        if r.u32v()? != 0x4655_4747 {
            return Err("not a gguf file".into());
        }
        let version = r.u32v()?;
        let (tensor_count, meta_count) = if version == 1 {
            (u64::from(r.u32v()?), u64::from(r.u32v()?))
        } else {
            (r.u64v()?, r.u64v()?)
        };
        if meta_count > 100_000 || tensor_count > 1_000_000 {
            return Err("implausible gguf header".into());
        }
        for _ in 0..meta_count {
            let key = r.string()?;
            let ty = r.u32v()?;
            if key.to_lowercase().contains("hadamard") {
                meta.hadamard = true;
            }
            r.read_value(&key, ty, &mut meta)?;
        }
        for _ in 0..tensor_count {
            let _name = r.string()?;
            let ndims = r.u32v()?;
            if ndims > 8 {
                return Err("implausible tensor dims".into());
            }
            for _ in 0..ndims {
                let _ = r.u64v()?;
            }
            let ty = r.u32v()?;
            meta.tensor_types.insert(ty);
            let _ = r.u64v()?; // offset
        }
        Ok(())
    })();
    meta
}

// ---------------------------------------------------------------------------
// Model library scanning
// ---------------------------------------------------------------------------

fn is_mmproj(name: &str) -> bool {
    name.to_lowercase().contains("mmproj")
}

fn is_draft(name: &str) -> bool {
    let n = name.to_lowercase();
    n.contains("draft") || n.contains("dflash") || n.contains("-mtp") || n.contains("_mtp")
}

/// "model-00001-of-00003" -> "model"; "model-Q4_K_M" -> "model-Q4_K_M"
fn split_base_key(file_name: &str) -> String {
    let stem = Path::new(file_name)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| file_name.to_string());
    if let Some(pos) = stem.find("-of-") {
        let left = &stem[..pos];
        let trimmed = left.trim_end_matches(|c: char| c.is_ascii_digit());
        return trimmed.trim_end_matches('-').to_string();
    }
    stem
}

fn collect_gguf(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_gguf(&p, out);
        } else if p
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("gguf"))
        {
            out.push(p);
        }
    }
}

fn quant_label(file_name: &str) -> String {
    let upper = file_name.to_uppercase();
    for tok in [
        "PQ2_0", "PTQ1_0", "Q2_0", "Q3_K_M", "Q3_K_S", "Q4_K_M", "Q4_K_S", "Q4_0", "Q5_K_M",
        "Q5_K_S", "Q5_0", "Q6_K", "Q8_0", "Q2_K", "IQ4_XS", "IQ4_NL", "BF16", "F16", "F32",
    ] {
        if upper.contains(tok) {
            return tok.to_string();
        }
    }
    "GGUF".to_string()
}

fn scan_models(root: &Path) -> Vec<ModelInfo> {
    let models_root = root.join("models");
    let mut all = Vec::new();
    collect_gguf(&models_root, &mut all);
    all.sort();

    // Group split files; collect mmproj companions per directory.
    let mut groups: BTreeMap<(String, String), Vec<PathBuf>> = BTreeMap::new();
    let mut mmprojs: Vec<PathBuf> = Vec::new();
    for p in &all {
        let name = p.file_name().unwrap_or_default().to_string_lossy();
        if is_mmproj(&name) {
            mmprojs.push(p.clone());
        } else if !is_draft(&name) {
            let parent = p
                .parent()
                .map(|d| d.to_string_lossy().into_owned())
                .unwrap_or_default();
            groups
                .entry((parent, split_base_key(&name)))
                .or_default()
                .push(p.clone());
        }
    }
    fn pick_mmproj(model: &str, candidates: &[&PathBuf]) -> Option<PathBuf> {
        let score = |p: &PathBuf| {
            let key = split_base_key(&p.file_name().unwrap_or_default().to_string_lossy());
            common_prefix_len(model, key.split("-mmproj").next().unwrap_or(&key))
        };
        candidates
            .iter()
            .rev() // so that ties go to the first file
            .copied()
            .filter(|p| score(p) > 0)
            .max_by_key(|p| score(p))
            .or_else(|| match candidates {
                [only] => Some(*only),
                _ => None,
            })
            .cloned()
    }
    let mut models = Vec::new();
    for ((parent, base), mut files) in groups {
        files.sort();
        let main = files[0].clone();
        let size: u64 = files
            .iter()
            .filter_map(|f| fs::metadata(f).ok())
            .map(|m| m.len())
            .sum();
        let file_name = main
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let parent_path = PathBuf::from(&parent);

        // Pair an mmproj from the same folder: prefer a name-prefix match,
        // else the only mmproj when there is a single model in that folder.
        let same_dir_mmproj: Vec<&PathBuf> = mmprojs
            .iter()
            .filter(|m| m.parent() == Some(parent_path.as_path()))
            .collect();
        let mmproj = pick_mmproj(&base, &same_dir_mmproj);

        let meta = parse_gguf(&main);
        let lower = format!(
            "{} {} {}",
            file_name,
            meta.name.clone().unwrap_or_default(),
            meta.arch.clone().unwrap_or_default()
        )
        .to_lowercase();
        let id = main
            .strip_prefix(&models_root)
            .unwrap_or(&main)
            .to_string_lossy()
            .replace('\\', "/");
        models.push(ModelInfo {
            // Filename, not GGUF general.name: some converters write junk
            // there (e.g. PrismML's Bonsai files literally say "Hf").
            name: split_base_key(&file_name),
            path: main.to_string_lossy().into_owned(),
            size,
            arch: meta.arch.clone(),
            quant: quant_label(&file_name),
            context: meta.context,
            has_mmproj: mmproj.is_some(),
            mmproj_path: mmproj.map(|p| p.to_string_lossy().into_owned()),
            needs_fork: meta.tensor_types.contains(&142) || meta.tensor_types.contains(&143),
            is_bonsai: lower.contains("bonsai") || meta.hadamard,
            id,
        });
    }
    models.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    models
}

fn common_prefix_len(a: &str, b: &str) -> usize {
    a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count()
}

// ---------------------------------------------------------------------------
// Runtimes: discovery, download, extraction
// ---------------------------------------------------------------------------

fn server_exe_name() -> &'static str {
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

fn scan_runtimes(root: &Path) -> Vec<RuntimeInfo> {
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

/// Capability inference from a runtime folder name. Display/selection
/// always uses the folder name verbatim; this only guides auto-choice.
fn infer_channel(dirname: &str) -> String {
    let lower = dirname.to_lowercase();
    if lower.starts_with("fork") || lower.contains("prism") {
        "fork".to_string()
    } else if lower.starts_with("upstream") {
        "upstream".to_string()
    } else {
        "custom".to_string()
    }
}

fn find_runtime(root: &Path, channel: &str) -> Option<RuntimeInfo> {
    scan_runtimes(root)
        .into_iter()
        .find(|r| r.channel == channel)
}

fn find_runtime_by_name(root: &Path, name: &str) -> Option<RuntimeInfo> {
    scan_runtimes(root).into_iter().find(|r| r.name == name)
}

fn http_agent(timeout_secs: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(timeout_secs)))
        .build()
        .new_agent()
}

fn fetch_json(url: &str) -> Result<serde_json::Value, String> {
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
        // (kept uniform String for all arms)
        _ => return false,
    };
    lower.contains(&want)
}

/// Latest release (which may lag its assets for the fork — scan recent
/// releases and take the first that actually contains our build).
fn latest_release_asset(channel: &str) -> Result<(String, String), String> {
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

fn download_file(app: &AppHandle, url: &str, dest: &Path, channel: &str) -> Result<(), String> {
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
fn chmod_executable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(meta) = fs::metadata(path) {
        let mode = meta.permissions().mode() | 0o755;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(mode));
    }
}
#[cfg(not(unix))]
fn chmod_executable(_path: &Path) {}

/// macOS archives should ship `libX.Y.dylib -> libX.Y.Z.dylib` links, but
/// synthesize any missing ones from each library's install name (@rpath/…)
/// so dyld never fails with "Library not loaded".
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

/// Make a runtime folder executable in place. Manually dropped-in builds
/// (e.g. extracted from a Safari download) carry `com.apple.quarantine`
/// on every file, so Gatekeeper refuses to run them ("cannot be opened
/// because Apple cannot check it for malicious software" / killed on
/// launch). Scoped strictly to this app's own runtime directory: strip
/// quarantine, restore +x on the binaries, and repair macOS lib links.
/// Idempotent — safe to call on every detection.
fn prepare_runtime_dir(runtime_dir: &Path) {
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

fn ensure_runtime(
    app: &AppHandle,
    root: &Path,
    channel: &str,
    runtime_name: Option<&str>,
    inner: &SharedInner,
) -> Result<PathBuf, String> {
    // Explicit user pick (by folder name) wins.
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
    // Auto: preferred channel first, then any manually installed runtime,
    // and only download when nothing usable is present.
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
    // Nothing installed: download the latest build for this channel —
    // unless the background launch download (or a concurrent Start) is
    // already on it, in which case wait for that install to land.
    {
        let mut guard = inner.lock().map_err(|_| "internal state lock poisoned".to_string())?;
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
        fs::rename(&extracted_root, &dest).map_err(|e| format!("failed to install runtime: {e}"))?;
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

// ---------------------------------------------------------------------------
// Server lifecycle
// ---------------------------------------------------------------------------

/// Whether this llama-server build accepts `--system-prompt` (probe via
/// `--help`; builds without it exit 1 immediately on the unknown flag).
fn supports_system_prompt(server_bin: &Path) -> bool {
    let Ok(out) = Command::new(server_bin).arg("--help").output() else {
        return false;
    };
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    text.contains("--system-prompt")
}

/// Wrap a model's Jinja chat template so a system message is prepended
/// when the client didn't send one. Server-side injection that works
/// for every client (WebUI and API alike) on builds lacking
/// `--system-prompt`.
fn wrap_chat_template(template: &str, prompt: &str) -> String {
    let mut out = String::with_capacity(template.len() + 256);
    out.push_str("{%- if not messages or messages[0].get(\"role\") != \"system\" -%}\n");
    out.push_str("{%- set messages = [{\"role\": \"system\", \"content\": ");
    out.push_str(&serde_json::to_string(prompt).unwrap_or_else(|_| "\"\"".to_string()));
    out.push_str("}] + (messages or []) -%}\n{%- endif -%}\n");
    out.push_str(template);
    out
}

fn wrapped_template_path(root: &Path, model: &ModelInfo, prompt: &str) -> Result<String, String> {
    let meta = parse_gguf(Path::new(&model.path));
    let template = meta
        .chat_template
        .ok_or_else(|| "model GGUF has no chat template".to_string())?;
    let wrapped = wrap_chat_template(&template, prompt);
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in wrapped.bytes() {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let dir = root.join("cache").join("chat-templates");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("{}-{:016x}.jinja", sanitize_name(&model.name), hash));
    fs::write(&path, wrapped.as_bytes()).map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().into_owned())
}

fn healthy(port: u16) -> bool {
    let url = format!("http://127.0.0.1:{port}/health");
    http_agent(2)
        .get(&url)
        .call()
        .map(|r| r.status() == 200)
        .unwrap_or(false)
}

fn stop_child(inner: &SharedInner) -> bool {
    let child = inner.lock().ok().and_then(|mut g| g.child.take());
    let had_child = child.is_some();
    if let Some(mut c) = child {
        let _ = c.kill();
        let _ = c.wait();
    }
    had_child
}

fn sanitize_name(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let trimmed = out.trim_matches(['.', '-']).to_string();
    if trimmed.is_empty() {
        "model".to_string()
    } else {
        trimmed
    }
}

fn start_server_blocking(
    app: AppHandle,
    inner: SharedInner,
    model_id: String,
    ctx: u32,
    ngl: u32,
    port: u16,
    effort: String,
    runtime_name: Option<String>,
    system_prompt: String,
) -> Result<String, String> {
    let root = ensure_layout()?;
    let models = scan_models(&root);
    let model = models
        .iter()
        .find(|m| m.id == model_id)
        .ok_or_else(|| {
            "model not found (the library may have changed — refresh and retry)".to_string()
        })?
        .clone();

    stop_child(&inner);
    if healthy(port) {
        inner.lock().map(|mut g| g.port = port).ok();
        return Ok("attached".to_string());
    }

    let channel = if model.needs_fork { "fork" } else { "upstream" };
    let runtime_dir = ensure_runtime(&app, &root, channel, runtime_name.as_deref(), &inner)?;
    let server_bin = runtime_dir.join(server_exe_name());
    chmod_executable(&server_bin);

    let effort = match effort.as_str() {
        "xhigh" | "low" => effort.as_str(),
        _ => "medium",
    };
    let alias = sanitize_name(&model.name);
    let mut args: Vec<String> = vec![
        "--model".into(),
        model.path.clone(),
        "--alias".into(),
        alias,
        "--host".into(),
        "127.0.0.1".into(),
        "--port".into(),
        port.to_string(),
        "-c".into(),
        ctx.to_string(),
        "-ngl".into(),
        ngl.to_string(),
    ];
    if model.is_bonsai {
        args.extend([
            "-fa".into(),
            "on".into(),
            "--temp".into(),
            "1.0".into(),
            "--top-p".into(),
            "0.95".into(),
            "--top-k".into(),
            "20".into(),
            "--jinja".into(),
            "--chat-template-kwargs".into(),
            format!("{{\"reasoning_effort\":\"{effort}\"}}"),
        ]);
    }
    if let Some(mmproj) = &model.mmproj_path {
        args.push("--mmproj".into());
        args.push(mmproj.clone());
    }
    let mut prompt_dropped = false;
    if !system_prompt.is_empty() {
        if supports_system_prompt(&server_bin) {
            args.push("--system-prompt".into());
            args.push(system_prompt.clone());
        } else {
            // Workaround for builds without --system-prompt: serve a
            // wrapped copy of the model's own chat template that
            // prepends our system message (see wrap_chat_template).
            match wrapped_template_path(&root, &model, &system_prompt) {
                Ok(path) => {
                    if !model.is_bonsai {
                        args.push("--jinja".into());
                    }
                    args.push("--chat-template-file".into());
                    args.push(path);
                }
                Err(_) => prompt_dropped = true,
            }
        }
    }

    let log_path = root.join("logs").join("server.log");
    let log_out = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .map_err(|e| e.to_string())?;
    let log_err = log_out.try_clone().map_err(|e| e.to_string())?;
    let mut child = Command::new(&server_bin)
        .args(&args)
        .current_dir(&runtime_dir)
        .stdout(Stdio::from(log_out))
        .stderr(Stdio::from(log_err))
        .spawn()
        .map_err(|e| format!("failed to start llama-server: {e}"))?;

    // Remember settings + last model for next launch.
    {
        let mut cfg = read_config(&root);
        if let Some(obj) = cfg.as_object_mut() {
            obj.insert("last_model_id".into(), serde_json::json!(model.id));
            obj.insert("port".into(), serde_json::json!(port));
            obj.insert("ctx".into(), serde_json::json!(ctx));
            obj.insert("ngl".into(), serde_json::json!(ngl));
            obj.insert("effort".into(), serde_json::json!(effort));
            obj.insert("system_prompt".into(), serde_json::json!(system_prompt));
            match &runtime_name {
                Some(name) => {
                    obj.insert("runtime_name".into(), serde_json::json!(name));
                }
                None => {
                    obj.remove("runtime_name");
                }
            }
        }
        let _ = write_config(&root, &cfg);
    }

    let exited_early = {
        let mut guard = inner
            .lock()
            .map_err(|_| "internal state lock poisoned".to_string())?;
        guard.port = port;
        match child.try_wait() {
            Ok(Some(status)) => Some(status),
            _ => {
                guard.child = Some(child);
                None
            }
        }
    };
    if let Some(status) = exited_early {
        return Err(format!(
            "llama-server exited immediately ({status}); see ~/.blitzlm/logs/server.log"
        ));
    }

    for _ in 0..240 {
        if healthy(port) {
            let _ = app.emit(
                "server-ready",
                serde_json::json!({ "port": port, "model": model.id }),
            );
            return Ok(
                if prompt_dropped {
                    "started-without-system-prompt"
                } else {
                    "started"
                }
                .to_string(),
            );
        }
        {
            let mut guard = inner
                .lock()
                .map_err(|_| "internal state lock poisoned".to_string())?;
            if let Some(c) = guard.child.as_mut() {
                if let Ok(Some(status)) = c.try_wait() {
                    guard.child = None;
                    return Err(format!(
                        "llama-server exited ({status}) before becoming ready; see ~/.blitzlm/logs/server.log"
                    ));
                }
            }
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    Err("timed out waiting for llama-server to become ready; see ~/.blitzlm/logs/server.log".into())
}

// ---------------------------------------------------------------------------
// Import (clone-copy by default; APFS clone on macOS)
// ---------------------------------------------------------------------------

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

fn import_paths_blocking(paths: Vec<PathBuf>, mode: &str) -> Result<Vec<String>, String> {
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

// ---------------------------------------------------------------------------
// Tauri commands
// ---------------------------------------------------------------------------

fn get_state_blocking(port: u16) -> Result<AppInfo, String> {
    let root = ensure_layout()?;
    let cfg = read_config(&root);
    Ok(AppInfo {
        data_dir: root.to_string_lossy().into_owned(),
        models: scan_models(&root),
        runtimes: scan_runtimes(&root),
        server_running: healthy(port),
        port,
        last_model_id: cfg
            .get("last_model_id")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        last_runtime_name: cfg
            .get("runtime_name")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        system_prompt: cfg
            .get("system_prompt")
            .and_then(|v| v.as_str())
            .map(str::to_string),
    })
}

#[tauri::command]
async fn get_state(inner: State<'_, SharedInner>) -> Result<AppInfo, String> {
    let port = inner.lock().map(|g| g.port).unwrap_or(8080);
    tauri::async_runtime::spawn_blocking(move || get_state_blocking(port))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn start_model(
    app: AppHandle,
    inner: State<'_, SharedInner>,
    model_id: String,
    ctx: u32,
    ngl: u32,
    port: u16,
    effort: String,
    runtime_name: Option<String>,
    system_prompt: String,
) -> Result<String, String> {
    let shared = inner.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        start_server_blocking(
            app,
            shared,
            model_id,
            ctx,
            ngl,
            port,
            effort,
            runtime_name,
            system_prompt,
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn stop_server(inner: State<'_, SharedInner>) -> Result<(), String> {
    let had_child = stop_child(inner.inner());
    // If the running server was started elsewhere (not our child), stop
    // the llama-server process listening for a model on Unix.
    #[cfg(unix)]
    if !had_child {
        let port = inner.lock().map(|g| g.port).unwrap_or(8080);
        if healthy(port) {
            if let Ok(out) = Command::new("/usr/bin/pgrep")
                .arg("-f")
                .arg("llama-server --model")
                .output()
            {
                let text = String::from_utf8_lossy(&out.stdout);
                if let Some(pid) = text
                    .lines()
                    .next()
                    .and_then(|l| l.trim().parse::<i32>().ok())
                {
                    let _ = Command::new("/bin/kill").arg(pid.to_string()).status();
                }
            }
        }
    }
    Ok(())
}

#[tauri::command]
fn import_paths(paths: Vec<String>, mode: String) -> Result<Vec<String>, String> {
    let bufs: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    import_paths_blocking(bufs, &mode)
}

#[tauri::command]
async fn pick_and_import(app: AppHandle, mode: String) -> Result<Vec<String>, String> {
    // Use the callback-based picker, NOT blocking_pick_files(): on macOS
    // the blocking variant deadlocks the app when the dialog is cancelled.
    let (tx, rx) = std::sync::mpsc::channel::<Option<Vec<FilePath>>>();
    app.dialog()
        .file()
        .set_title("Import GGUF models")
        .add_filter("GGUF models", &["gguf"])
        .pick_files(move |files| {
            let _ = tx.send(files);
        });
    let files = tauri::async_runtime::spawn_blocking(move || rx.recv())
        .await
        .map_err(|e| e.to_string())?
        .ok()
        .flatten();
    let Some(files) = files else {
        return Ok(Vec::new()); // cancelled
    };
    let paths: Vec<PathBuf> = files
        .into_iter()
        .filter_map(|f| match f {
            FilePath::Path(p) => Some(p),
            FilePath::Url(u) => u.to_file_path().ok(),
        })
        .collect();
    tauri::async_runtime::spawn_blocking(move || import_paths_blocking(paths, &mode))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn open_chat(app: AppHandle, port: u16) -> Result<(), String> {
    if let Some(win) = app.get_webview_window("chat") {
        let _ = win.show();
        let _ = win.set_focus();
        return Ok(());
    }
    let url = format!("http://127.0.0.1:{port}/")
        .parse::<tauri::Url>()
        .map_err(|e| e.to_string())?;
    WebviewWindowBuilder::new(&app, "chat", WebviewUrl::External(url))
        .title("llama.cpp")
        .inner_size(1150.0, 820.0)
        .build()
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
fn open_data_dir() -> Result<(), String> {
    let root = ensure_layout()?;
    let program = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    Command::new(program)
        .arg(&root)
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Library watcher: polls a cheap signature of models/ + runtime/ once a
// second and emits "library-changed" so the UI refreshes instantly when
// files are dropped in (or a manual runtime folder appears).
// ---------------------------------------------------------------------------

fn mtime_nanos(path: &Path) -> u128 {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

fn runtime_signature(root: &Path) -> String {
    scan_runtimes(root)
        .iter()
        .map(|rt| format!("{}:{}", rt.name, mtime_nanos(Path::new(&rt.path))))
        .collect::<Vec<_>>()
        .join("\n")
}

fn append_app_log(root: &Path, msg: &str) {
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
fn default_channel_for_autodownload(root: &Path) -> &'static str {
    let cfg = read_config(root);
    let models = scan_models(root);
    let chosen = models
        .iter()
        .find(|m| {
            cfg.get("last_model_id").and_then(|v| v.as_str()) == Some(m.id.as_str())
        })
        .or_else(|| models.first());
    match chosen {
        Some(m) if m.needs_fork => "fork",
        _ => "upstream",
    }
}

fn library_signature(root: &Path) -> String {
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

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

pub fn run() {
    let shared: SharedInner = Arc::new(Mutex::new(Inner {
        child: None,
        port: 8080,
        downloading: false,
    }));
    // SIGTERM/SIGINT: stop the child server instead of orphaning it
    // (the window-close handler only covers ⌘Q / closing the window).
    #[cfg(unix)]
    if let Ok(mut signals) = signal_hook::iterator::Signals::new([
        signal_hook::consts::SIGTERM,
        signal_hook::consts::SIGINT,
    ]) {
        let shared2 = shared.clone();
        std::thread::spawn(move || {
            for _ in &mut signals {
                stop_child(&shared2);
                std::process::exit(0);
            }
        });
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(shared)
        .setup(|app| {
            let handle = app.handle().clone();
            if let Some(window) = app.get_webview_window("main") {
                window.on_window_event(move |event| {
                    if matches!(event, tauri::WindowEvent::CloseRequested { .. }) {
                        if let Some(inner) = handle.try_state::<SharedInner>() {
                            stop_child(inner.inner());
                        }
                    }
                });
            }
            // No runtime installed yet: download the latest llama.cpp
            // build in the background (channel by last/only model).
            // ensure_runtime's downloading flag prevents a duplicate
            // download if the user hits Start meanwhile.
            {
                let bg_handle = app.handle().clone();
                let bg_inner = app
                    .try_state::<SharedInner>()
                    .map(|s| s.inner().clone());
                if let Some(shared_bg) = bg_inner {
                    std::thread::spawn(move || {
                        let Ok(root) = data_dir() else { return };
                        if ensure_layout().is_err() || !scan_runtimes(&root).is_empty() {
                            return;
                        }
                        let channel = default_channel_for_autodownload(&root);
                        append_app_log(
                            &root,
                            &format!("no runtime found — downloading latest ({channel})"),
                        );
                        match ensure_runtime(&bg_handle, &root, channel, None, &shared_bg) {
                            Ok(p) => append_app_log(
                                &root,
                                &format!("runtime installed: {}", p.display()),
                            ),
                            Err(e) => append_app_log(&root, &format!("runtime download failed: {e}")),
                        }
                    });
                }
            }
            // Instant library detection: watch models/ + runtime/ and
            // tell the frontend to refresh whenever anything appears,
            // disappears, or is replaced.
            let watcher_handle = app.handle().clone();
            std::thread::spawn(move || {
                let mut last = data_dir()
                    .map(|r| library_signature(&r))
                    .unwrap_or_default();
                let mut prepared = String::new();
                loop {
                    std::thread::sleep(Duration::from_secs(1));
                    let Ok(root) = data_dir() else { continue };
                    // Dequarantine + chmod + lib-link repair for any newly
                    // detected runtime (manual drops included), once per
                    // runtime-folder state.
                    let rt_sig = runtime_signature(&root);
                    if rt_sig != prepared {
                        prepared = rt_sig;
                        for rt in scan_runtimes(&root) {
                            prepare_runtime_dir(Path::new(&rt.path));
                        }
                    }
                    let sig = library_signature(&root);
                    if sig != last {
                        last = sig;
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
                            let _ = writeln!(f, "[{secs}] library changed");
                        }
                        let _ = watcher_handle.emit("library-changed", ());
                    }
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_state,
            start_model,
            stop_server,
            import_paths,
            pick_and_import,
            open_chat,
            open_data_dir
        ])
        .run(tauri::generate_context!())
        .expect("error while running BlitzLM");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_prepends_guarded_system_message_and_keeps_template() {
        let template = "{{- bos_token }}{% for m in messages %}{{ m.content }}{% endfor %}";
        let wrapped = wrap_chat_template(template, "Always say \"BANANA\"\nsecond line");
        assert!(wrapped.starts_with("{%- if not messages"));
        assert!(wrapped.contains("messages[0].get(\"role\") != \"system\""));
        // Prompt is JSON-escaped inside the Jinja string literal.
        assert!(wrapped.contains("Always say \\\"BANANA\\\"\\nsecond line"));
        assert!(wrapped.ends_with(template));
    }

    #[test]
    fn parse_captures_chat_template() {
        let path = Path::new(
            "/Users/faisalhendra/.blitzlm/models/Llama-3.2-3B-Instruct-Q3_K_M/Llama-3.2-3B-Instruct-Q3_K_M.gguf",
        );
        if !path.exists() {
            return; // fixture only present on the dev machine
        }
        let meta = parse_gguf(path);
        let tpl = meta.chat_template.expect("chat template missing");
        assert!(tpl.contains("bos_token"));
    }
}
