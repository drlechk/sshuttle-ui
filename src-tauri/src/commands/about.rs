use serde::Serialize;

use crate::error::AppResult;

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct AppVersionInfo {
    pub version: String,
    pub tauri_version: String,
    pub build_profile: &'static str,
    pub commit_hash: Option<String>,
}

pub(crate) fn build_app_version_info(app: &tauri::AppHandle) -> AppResult<AppVersionInfo> {
    Ok(AppVersionInfo {
        version: app.package_info().version.to_string(),
        tauri_version: "2.1".to_string(),
        build_profile: if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        },
        commit_hash: option_env!("GIT_COMMIT_HASH").map(str::to_string),
    })
}

#[tauri::command]
#[specta::specta]
pub fn app_version_info(app: tauri::AppHandle) -> AppResult<AppVersionInfo> {
    build_app_version_info(&app)
}
