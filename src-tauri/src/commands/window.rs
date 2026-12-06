//! Main window commands.

use tauri::AppHandle;

use crate::error::AppResult;
use crate::system::window_guard;

#[tauri::command]
#[specta::specta]
pub async fn hide_main_window(app: AppHandle) -> AppResult<()> {
    window_guard::hide(&app)
}

#[tauri::command]
#[specta::specta]
pub async fn show_main_window(app: AppHandle) -> AppResult<()> {
    window_guard::show(&app)
}

#[tauri::command]
#[specta::specta]
pub async fn quit_app(app: AppHandle) -> AppResult<()> {
    let h = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        h.exit(0);
    });
    Ok(())
}
