use std::sync::{Arc, Mutex};

use tauri::tray::TrayIcon;
use tauri::Wry;

// ---------------------------------------------------------------------------
// Constants shared across modules
// ---------------------------------------------------------------------------
pub const USER_AGENT: &str = "BlitzLM/0.1";
pub const LLAMACPP_REPO: &str = "https://api.github.com/repos/ggml-org/llama.cpp/releases/latest";
pub const PRISMML_REPO: &str =
    "https://api.github.com/repos/PrismML-Eng/llama.cpp/releases?per_page=30";

// ---------------------------------------------------------------------------
// Types shared with the frontend
// ---------------------------------------------------------------------------
#[derive(Debug, Clone, serde::Serialize)]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
    pub path: String,
    pub size: u64,
    pub arch: Option<String>,
    pub quant: String,
    pub context: Option<u64>,
    pub has_mmproj: bool,
    pub mmproj_path: Option<String>,
    pub needs_fork: bool,
    pub is_bonsai: bool,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct RuntimeInfo {
    /// Folder name verbatim — this is the runtime's display/selection name.
    pub name: String,
    /// Inferred capability channel: "fork", "upstream", or "custom".
    pub channel: String,
    pub tag: String,
    pub path: String,
    pub server: String,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct AppInfo {
    pub data_dir: String,
    pub models: Vec<ModelInfo>,
    pub runtimes: Vec<RuntimeInfo>,
    pub server_running: bool,
    pub port: u16,
    pub last_model_id: Option<String>,
    pub last_runtime_name: Option<String>,
    pub system_prompt: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DownloadProgress {
    pub channel: String,
    pub downloaded: u64,
    pub total: u64,
}

// ---------------------------------------------------------------------------
// Internal app state
// ---------------------------------------------------------------------------
#[derive(Default)]
pub struct Inner {
    pub child: Option<std::process::Child>,
    pub port: u16,
    pub downloading: bool,
    pub effort: Option<String>,
    pub tray: Option<TrayIcon<Wry>>,
}

pub type SharedInner = Arc<Mutex<Inner>>;
