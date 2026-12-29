use std::fs;
use std::path::PathBuf;
use std::process::Command;

use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_dialog::{DialogExt, FilePath};

use crate::import::import_paths_blocking;
use crate::models::scan_models;
use crate::paths::{ensure_layout, read_config};
use crate::runtimes::scan_runtimes;
use crate::server::{healthy, start_server_blocking, stop_child};
use crate::types::{AppInfo, SharedInner};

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
pub async fn get_state(inner: State<'_, SharedInner>) -> Result<AppInfo, String> {
    let port = inner.lock().map(|g| g.port).unwrap_or(8080);
    tauri::async_runtime::spawn_blocking(move || get_state_blocking(port))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn start_model(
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

pub fn stop_inner(inner: &SharedInner) -> Result<(), String> {
    let had_child = stop_child(inner);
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
pub fn stop_server(inner: State<'_, SharedInner>) -> Result<(), String> {
    stop_inner(inner.inner())
}

/// Starts the last-used model (from config) with its saved settings,
/// mirroring what the frontend does when the user clicks Start.
/// Returns the model id that was started.
pub fn start_from_tray(app: &AppHandle, inner: &SharedInner) -> Result<String, String> {
    let root = ensure_layout()?;
    let cfg = read_config(&root);
    let obj = cfg.as_object().ok_or("config is not an object")?;
    let model_id = obj
        .get("last_model_id")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .ok_or("no last model in config")?;
    let port = obj.get("port").and_then(|v| v.as_u64()).unwrap_or(8080) as u16;
    let ctx = obj.get("ctx").and_then(|v| v.as_u64()).unwrap_or(65536) as u32;
    let ngl = obj.get("ngl").and_then(|v| v.as_u64()).unwrap_or(99) as u32;
    let effort = obj
        .get("effort")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| "medium".to_string());
    let models = scan_models(&root);
    let model = models
        .iter()
        .find(|m| m.id == model_id)
        .ok_or_else(|| format!("last model '{model_id}' not found in library"))?;
    let _ = start_server_blocking(
        app.clone(),
        inner.clone(),
        model.id.clone(),
        ctx,
        ngl,
        port,
        effort,
        None,
        String::new(),
    )?;
    Ok(model_id)
}
/// Delete a model from the library. Removes the main GGUF file, any split
/// parts, and the associated mmproj (if one was detected). Emits
/// `library-changed` so the frontend refreshes its model list.
///
/// Refuses to delete a model that is currently being served by llama-server.
#[tauri::command]
pub async fn delete_model(
    app: AppHandle,
    inner: State<'_, SharedInner>,
    model_id: String,
) -> Result<(), String> {
    let root = ensure_layout()?;
    let models_root = root.join("models");

    let port = inner.lock().map(|g| g.port).unwrap_or(8080);
    let model_id_check = model_id.clone();
    let root_for_check = root.clone();

    // Simple if/else: block deletion if this model is the one currently running.
    let is_currently_running = tauri::async_runtime::spawn_blocking(move || {
        let cfg = read_config(&root_for_check);
        let last_model_id = cfg
            .get("last_model_id")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        let healthy = healthy(port);
        healthy && last_model_id.as_deref() == Some(&model_id_check)
    })
    .await
    .map_err(|e| e.to_string())?;

    if is_currently_running {
        return Err(format!(
            "cannot delete '{model_id}' — it is currently running. Stop the server first."
        ));
    }

    let root_scan = root.clone();
    let model_id_for_scan = model_id.clone();
    let files = tauri::async_runtime::spawn_blocking(move || {
        crate::models::model_files(&root_scan, &model_id_for_scan)
    })
    .await
    .map_err(|e| e.to_string())?;

    let Some(files) = files else {
        return Err(format!("model '{model_id}' not found in library"));
    };

    for f in &files {
        if !f.starts_with(&models_root) {
            return Err(format!(
                "refusing to delete file outside models dir: {}",
                f.display()
            ));
        }
        fs::remove_file(f).map_err(|e| format!("failed to delete {}: {}", f.display(), e))?;
    }

    let _ = app.emit("library-changed", ());
    Ok(())
}

#[tauri::command]
pub fn import_paths(paths: Vec<String>, mode: String) -> Result<Vec<String>, String> {
    let bufs: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    import_paths_blocking(bufs, &mode)
}

#[tauri::command]
pub async fn pick_and_import(app: AppHandle, mode: String) -> Result<Vec<String>, String> {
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

fn normalize_gui_effort(raw: &str) -> Option<&'static str> {
    match raw {
        "off" => Some("off"),
        "low" | "minimal" => Some("low"),
        "medium" => Some("medium"),
        "high" => Some("high"),
        "max" | "xhigh" => Some("max"),
        _ => None,
    }
}

/// The launcher's chosen effort for seeding the chat GUI: this
/// session's start choice first, then the saved config, else "medium".
fn gui_effort_choice(inner: &SharedInner) -> String {
    if let Ok(g) = inner.lock() {
        if let Some(e) = &g.effort {
            if let Some(v) = normalize_gui_effort(e) {
                return v.to_string();
            }
        }
    }
    if let Ok(root) = ensure_layout() {
        let cfg = read_config(&root);
        if let Some(e) = cfg.get("effort").and_then(|v| v.as_str()) {
            if let Some(v) = normalize_gui_effort(e) {
                return v.to_string();
            }
        }
    }
    "medium".to_string()
}

/// Seed the llama.cpp WebUI's persisted default effort
/// (`localStorage["LlamaUi.reasoningEffortDefault"]`, read at store
/// init for new conversations) from the launcher choice, reloading
/// once if it changed. Per-conversation GUI picks still win inside
/// existing chats. No-op when the key already matches (no reload loop).
fn seed_gui_effort(win: &tauri::WebviewWindow, effort: &str) {
    let js = format!(
        "try{{var k='LlamaUi.reasoningEffortDefault';\
         if(localStorage.getItem(k)!=='{effort}')\
         {{localStorage.setItem(k,'{effort}');location.reload();}}}}catch(e){{}}"
    );
    let _ = win.eval(&js);
}

#[tauri::command]
pub fn open_chat(app: AppHandle, inner: State<'_, SharedInner>, port: u16) -> Result<(), String> {
    open_chat_window(&app, inner.inner(), port)
}

pub fn open_chat_window(app: &AppHandle, inner: &SharedInner, port: u16) -> Result<(), String> {
    let effort = gui_effort_choice(inner);
    if let Some(win) = app.get_webview_window("chat") {
        let _ = win.show();
        let _ = win.set_focus();
        seed_gui_effort(&win, &effort);
        return Ok(());
    }
    let url = format!("http://127.0.0.1:{port}/")
        .parse::<tauri::Url>()
        .map_err(|e| e.to_string())?;
    WebviewWindowBuilder::new(app, "chat", WebviewUrl::External(url))
        .title("llama.cpp")
        .inner_size(1150.0, 820.0)
        .on_page_load(move |window, payload| {
            if matches!(payload.event(), tauri::webview::PageLoadEvent::Finished) {
                seed_gui_effort(&window, &effort);
            }
        })
        .build()
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub fn open_data_dir() -> Result<(), String> {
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
