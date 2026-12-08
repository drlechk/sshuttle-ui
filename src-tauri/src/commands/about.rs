use std::{
    fs::File,
    io,
    path::{Path, PathBuf},
};

use serde::Serialize;
use sha2::{Digest, Sha256};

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

#[derive(Debug, Serialize, specta::Type)]
pub struct RuntimeChecksum {
    name: &'static str,
    path: Option<String>,
    sha256: Option<String>,
}

fn file_sha256(path: &Path) -> io::Result<String> {
    let mut digest = Sha256::new();
    io::copy(&mut File::open(path)?, &mut digest)?;
    Ok(format!("{:x}", digest.finalize()))
}

impl RuntimeChecksum {
    fn read(name: &'static str, path: Option<PathBuf>) -> Self {
        Self {
            name,
            sha256: path.as_deref().and_then(|path| file_sha256(path).ok()),
            path: path.map(|p| p.to_string_lossy().into_owned()),
        }
    }
}

#[tauri::command]
#[specta::specta]
pub async fn runtime_checksums() -> AppResult<Vec<RuntimeChecksum>> {
    tokio::task::spawn_blocking(|| {
        use crate::sshuttle::resolver::{bundled_bin_dir, find_sshuttle};

        let mut files = Vec::new();
        if cfg!(windows) {
            files.push(RuntimeChecksum::read(
                "sshuttle interpreter",
                find_sshuttle(),
            ));
            files.push(RuntimeChecksum::read(
                "sshuttle launcher",
                bundled_bin_dir().map(|d| d.join("tunnel.py")),
            ));
        } else {
            files.push(RuntimeChecksum::read("sshuttle launcher", find_sshuttle()));
            if let Some(dir) = bundled_bin_dir() {
                files.push(RuntimeChecksum::read(
                    "sshuttle interpreter",
                    Some(dir.join("python3.13")),
                ));
            }
        }
        if !cfg!(standard_edition) {
            files.push(RuntimeChecksum::read(
                "OpenConnect",
                super::openconnect::executable().ok(),
            ));
        }
        files
    })
    .await
    .map_err(|e| crate::error::AppError::Other(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksum_uses_the_installed_file_bytes() {
        let path = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::write(&path, b"abc").unwrap();
        assert_eq!(
            file_sha256(&path).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        std::fs::remove_file(&path).unwrap();
        assert!(RuntimeChecksum::read("Missing", Some(path))
            .sha256
            .is_none());
    }
}
