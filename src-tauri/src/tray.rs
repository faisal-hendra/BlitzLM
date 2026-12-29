use tauri::menu::{Menu, MenuBuilder, MenuId, MenuItemBuilder, PredefinedMenuItem};
use tauri::AppHandle;
use tauri::Wry;

/// Builds the tray menu reflecting the current server state.
pub fn build_tray_menu(
    app: &AppHandle,
    running: bool,
    model: Option<&str>,
) -> Result<Menu<Wry>, String> {
    let status_text = if running {
        "🟢 Server: running "
    } else {
        "🔴 Server: stopped"
    };

    let model_shortened = model.unwrap_or("-").splitn(2, "/").next().unwrap();
    let model_noextension = &model_shortened[0..model_shortened
        .find("-gguf")
        .unwrap_or(model_shortened.len())];

    let model_text = format!("️️{}", model_noextension);
    let separator = PredefinedMenuItem::separator(app).map_err(|e| e.to_string())?;
    let start_stop_text = if running {
        "⏹️ Stop Server"
    } else {
        "▶️ Start Server"
    };

    let status = MenuItemBuilder::with_id(MenuId("status".to_string()), status_text)
        .enabled(false)
        .build(app)
        .map_err(|e| e.to_string())?;
    let model_item = MenuItemBuilder::with_id(MenuId("model".to_string()), model_text)
        .enabled(false)
        .build(app)
        .map_err(|e| e.to_string())?;
    let start_stop = MenuItemBuilder::with_id(MenuId("startstop".to_string()), start_stop_text)
        .build(app)
        .map_err(|e| e.to_string())?;
    let chat = MenuItemBuilder::with_id(MenuId("chat".to_string()), "💬 Open Chat")
        .build(app)
        .map_err(|e| e.to_string())?;
    let quit = MenuItemBuilder::with_id(MenuId("quit".to_string()), "Quit")
        .build(app)
        .map_err(|e| e.to_string())?;

    MenuBuilder::new(app)
        .items(&[&status, &model_item, &separator, &start_stop, &chat, &quit])
        .build()
        .map_err(|e| e.to_string())
}
