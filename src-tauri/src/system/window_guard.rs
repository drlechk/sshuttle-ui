//! Main-window close confirmation and tray visibility.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use tauri::{AppHandle, Manager, WebviewWindow, WindowEvent};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogResult};

use crate::error::{AppError, AppResult};
use crate::PRODUCT_NAME;

const KEEP_RUNNING: &str = "Keep running in tray";
const QUIT: &str = "Quit and disconnect";
const CANCEL: &str = "Cancel";

fn main_window(app: &AppHandle) -> AppResult<WebviewWindow> {
    app.get_webview_window("main")
        .ok_or_else(|| AppError::Other("Main window is unavailable".into()))
}

fn set_listed(window: &WebviewWindow, listed: bool) -> tauri::Result<()> {
    #[cfg(target_os = "macos")]
    {
        use tauri::ActivationPolicy::{Accessory, Regular};
        window
            .app_handle()
            .set_activation_policy(if listed { Regular } else { Accessory })
    }
    #[cfg(not(target_os = "macos"))]
    {
        window.set_skip_taskbar(!listed)
    }
}

pub fn hide(app: &AppHandle) -> AppResult<()> {
    if app.tray_by_id(super::tray::TRAY_ID).is_none() {
        return Err(AppError::Other("The system tray is unavailable".into()));
    }
    let window = main_window(app)?;
    set_listed(&window, false)?;
    if let Err(e) = window.hide() {
        set_listed(&window, true)?;
        return Err(e.into());
    }
    Ok(())
}

pub fn show(app: &AppHandle) -> AppResult<()> {
    let window = main_window(app)?;
    set_listed(&window, true)?;
    window.show()?;
    window.unminimize()?;
    window.set_focus()?;
    Ok(())
}

pub fn open_dashboard(app: &AppHandle) {
    if let Err(e) = show(app) {
        tracing::warn!("Failed to open main window: {e}");
    }
}

pub fn install(app: &AppHandle) -> AppResult<()> {
    let window = main_window(app)?;
    let parent = window.clone();
    let app = app.clone();
    let dialog_open = Arc::new(AtomicBool::new(false));
    window.on_window_event(move |event| {
        let WindowEvent::CloseRequested { api, .. } = event else {
            return;
        };
        api.prevent_close();
        if dialog_open.swap(true, Ordering::SeqCst) {
            return;
        }

        let (message, buttons) = if app.tray_by_id(super::tray::TRAY_ID).is_some() {
            (
                format!("Keep {PRODUCT_NAME} and any active tunnel running in the background, or disconnect and quit?"),
                MessageDialogButtons::YesNoCancelCustom(
                    KEEP_RUNNING.into(),
                    QUIT.into(),
                    CANCEL.into(),
                ),
            )
        } else {
            (
                format!("The system tray is unavailable. Disconnect any active tunnel and quit {PRODUCT_NAME}?"),
                MessageDialogButtons::OkCancelCustom(QUIT.into(), CANCEL.into()),
            )
        };
        let handle = app.clone();
        let dialog_open = dialog_open.clone();
        app.dialog()
            .message(message)
            .title(format!("Close {PRODUCT_NAME}?"))
            .parent(&parent)
            .buttons(buttons)
            .show_with_result(move |result| {
                if let MessageDialogResult::Custom(choice) = result {
                    match choice.as_str() {
                        KEEP_RUNNING => {
                            if let Err(e) = hide(&handle) {
                                handle.dialog()
                                    .message(e.to_string())
                                    .title("Could not hide window")
                                    .show(|_| {});
                            }
                        }
                        QUIT => handle.exit(0),
                        _ => {}
                    }
                }
                dialog_open.store(false, Ordering::SeqCst);
            });
    });
    Ok(())
}
