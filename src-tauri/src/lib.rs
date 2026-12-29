//! BlitzLM backend: model library management, llama.cpp runtime
//! auto-download (upstream + PrismML fork channels), llama-server
//! lifecycle, and opening the server's web UI in a native window.
//! All user data lives in `~/.blitzlm/` (see DESIGN.md).

mod commands;
mod gguf;
mod import;
mod models;
mod paths;
mod runtimes;
mod server;
mod tray;
mod types;
mod watcher;

use std::fs;
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use tauri::image::Image;
use tauri::tray::TrayIconBuilder;
use tauri::{Emitter, Manager};

use commands::{
    delete_model, get_state, import_paths, open_chat, open_chat_window, open_data_dir,
    pick_and_import, start_from_tray, start_model, stop_inner, stop_server,
};
use paths::{data_dir, ensure_layout, read_config};
use runtimes::{ensure_runtime, prepare_runtime_dir, scan_runtimes};
use server::{healthy, stop_child};
use tray::build_tray_menu;
use types::{Inner, SharedInner};
use watcher::{
    append_app_log, default_channel_for_autodownload, library_signature, runtime_signature,
};

pub fn run() {
    let shared: SharedInner = Arc::new(Mutex::new(Inner {
        child: None,
        port: 8080,
        downloading: false,
        effort: None,
        tray: None,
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
                let bg_inner = app.try_state::<SharedInner>().map(|s| s.inner().clone());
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
                            Err(e) => {
                                append_app_log(&root, &format!("runtime download failed: {e}"))
                            }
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
            // Menubar tray: icon + status/start-stop/open-chat/quit menu.
            let app_handle = app.handle().clone();
            let icon_bytes = include_bytes!("../icons/tray-icon@18ppi.png");
            let icon = Image::from_bytes(icon_bytes).map_err(|e| e.to_string())?;
            let root = ensure_layout()?;
            let cfg = read_config(&root);
            let running = cfg
                .get("port")
                .and_then(|v| v.as_u64())
                .map(|p| healthy(p as u16))
                .unwrap_or(false);
            let model = cfg.get("last_model_id").and_then(|v| v.as_str());
            let menu = build_tray_menu(&app_handle, running, model)?;
            let tray = TrayIconBuilder::new()
                .menu(&menu)
                .icon(icon)
                .on_menu_event(move |app, event| {
                    let app = app.clone();
                    match event.id().0.as_str() {
                        "quit" => {
                            std::process::exit(0);
                        }
                        "chat" => {
                            let port = ensure_layout()
                                .ok()
                                .and_then(|r| read_config(&r).get("port").and_then(|v| v.as_u64()))
                                .unwrap_or(8080) as u16;
                            if let Some(inner_arc) =
                                app.try_state::<SharedInner>().map(|s| s.inner().clone())
                            {
                                let _ = open_chat_window(&app, &inner_arc, port);
                            }
                        }
                        "startstop" => {
                            let app_owned = app.clone();
                            let inner = app.try_state::<SharedInner>().map(|s| s.inner().clone());
                            if let Some(inner) = inner {
                                let tray = {
                                    let g = inner.lock().map_err(|_| "poisoned").ok();
                                    g.and_then(|g| g.tray.clone())
                                };
                                let app2 = app_owned.clone();
                                std::thread::spawn(move || {
                                    let is_running = ensure_layout()
                                        .ok()
                                        .and_then(|r| {
                                            read_config(&r).get("port").and_then(|v| v.as_u64())
                                        })
                                        .map(|p| healthy(p as u16))
                                        .unwrap_or(false);
                                    let result = if is_running {
                                        stop_inner(&inner)
                                    } else {
                                        start_from_tray(&app_owned, &inner).map(|_| ())
                                    };
                                    let _ = result;
                                    let running_after = ensure_layout()
                                        .ok()
                                        .and_then(|r| {
                                            read_config(&r).get("port").and_then(|v| v.as_u64())
                                        })
                                        .map(|p| healthy(p as u16))
                                        .unwrap_or(false);
                                    let model_after = ensure_layout().ok().and_then(|r| {
                                        read_config(&r)
                                            .get("last_model_id")
                                            .and_then(|v| v.as_str())
                                            .map(|s| s.to_string())
                                    });
                                    if let Some(tray) = tray {
                                        if let Ok(menu) = build_tray_menu(
                                            &app2,
                                            running_after,
                                            model_after.as_deref(),
                                        ) {
                                            let _ = tray.set_menu(Some(menu));
                                        }
                                    }
                                });
                            }
                        }
                        _ => {}
                    }
                })
                .build(&app_handle)
                .map_err(|e| e.to_string())?;
            {
                let shared = app_handle
                    .try_state::<SharedInner>()
                    .map(|s| s.inner().clone())
                    .ok_or("state unavailable")?;
                let mut guard = shared
                    .lock()
                    .map_err(|_| "internal state lock poisoned".to_string())?;
                guard.tray = Some(tray);
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_state,
            start_model,
            stop_server,
            delete_model,
            import_paths,
            pick_and_import,
            open_chat,
            open_data_dir
        ])
        .run(tauri::generate_context!())
        .expect("error while running BlitzLM");
}
