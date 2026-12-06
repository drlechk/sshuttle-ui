use crate::error::AppResult;
use crate::ssh::{discover_keys, parse_ssh_config, SshHostEntry, SshKeyInfo};

#[tauri::command]
#[specta::specta]
pub fn list_ssh_keys() -> AppResult<Vec<SshKeyInfo>> {
    discover_keys()
}

#[tauri::command]
#[specta::specta]
pub fn list_ssh_hosts() -> AppResult<Vec<SshHostEntry>> {
    let path = directories::UserDirs::new().map(|u| u.home_dir().join(".ssh").join("config"));
    match path {
        Some(p) => parse_ssh_config(p),
        None => Ok(vec![]),
    }
}

#[tauri::command]
#[specta::specta]
pub async fn review_key_permissions(app: tauri::AppHandle, path: String) -> AppResult<bool> {
    use tauri::Manager;
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

    tauri::async_runtime::spawn_blocking(move || {
        crate::ssh::permissions::review(&path, |question| {
            let mut dialog = app
                .dialog()
                .message(question)
                .title("Private key permissions")
                .kind(MessageDialogKind::Warning)
                .buttons(MessageDialogButtons::OkCancelCustom(
                    "Fix permissions".into(),
                    "Keep permissions".into(),
                ));
            if let Some(window) = app.get_webview_window("main") {
                dialog = dialog.parent(&window);
            }
            dialog.blocking_show()
        })
    })
    .await?
}
