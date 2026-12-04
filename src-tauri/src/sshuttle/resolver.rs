use std::path::{Path, PathBuf};

/// Common locations where `sshuttle` may live on macOS / Linux when the
/// process `PATH` is sanitized (e.g. when the `.app` is launched from
/// Finder/Dock and inherits only `/usr/bin:/bin:/usr/sbin:/sbin`).
const FALLBACK_DIRS: &[&str] = &[
    "/opt/homebrew/bin",
    "/opt/homebrew/sbin",
    "/usr/local/bin",
    "/usr/local/sbin",
    "/usr/bin",
    "/usr/sbin",
    "/bin",
    "/sbin",
    "/opt/local/bin",
    "/snap/bin",
];

/// Paths inside the installed .app depend on its current location, including
/// when Finder runs it from a disk image. Dev binaries use system tools.
pub fn bundled_bin_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        return Some(
            std::env::current_exe()
                .ok()?
                .parent()?
                .join("windows-runtime"),
        );
    }
    if !cfg!(target_os = "macos") {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    let macos = exe.parent()?;
    if macos.file_name()? != "MacOS" || macos.parent()?.file_name()? != "Contents" {
        return None;
    }
    Some(
        macos
            .parent()?
            .join("Resources/engine")
            .join(std::env::consts::ARCH)
            .join("bin"),
    )
}

pub fn find_sshuttle() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let path = bundled_bin_dir()?.join("python.exe");
        path.is_file().then_some(path)
    }
    #[cfg(not(windows))]
    find_in_known_dirs("sshuttle")
}

/// Same idea but for any binary name (used when spawning sshuttle so its
/// child processes — ssh, python — also resolve reliably).
pub fn find_in_known_dirs(name: &str) -> Option<PathBuf> {
    #[cfg(windows)]
    if name == "ssh" {
        let path = bundled_bin_dir()?.join("ssh.exe");
        return path.is_file().then_some(path);
    }
    if matches!(name, "sshuttle" | "sshpass") {
        if let Some(dir) = bundled_bin_dir() {
            let path = dir.join(name);
            return path.is_file().then_some(path);
        }
    }
    if let Ok(p) = which::which(name) {
        return Some(p);
    }
    for d in FALLBACK_DIRS {
        let candidate = Path::new(d).join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if let Some(home) = directories::UserDirs::new() {
        for sub in [".local/bin", "bin"] {
            let candidate = home.home_dir().join(sub).join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Build an extended `PATH` value that always includes the well-known
/// install directories, regardless of how the GUI was launched.
/// Returns `current PATH:fallbacks…` with the current PATH first so the
/// user's shell setup wins.
#[cfg(windows)]
pub fn extended_path() -> String {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let dirs = bundled_bin_dir()
        .into_iter()
        .chain(std::env::split_paths(&path));
    std::env::join_paths(dirs)
        .unwrap_or(path)
        .to_string_lossy()
        .into_owned()
}

/// Arguments before the regular sshuttle options. Windows uses the isolated
/// interpreter directly so disconnect controls the actual tunnel process.
pub fn engine_prefix() -> Vec<String> {
    #[cfg(windows)]
    if let Some(dir) = bundled_bin_dir() {
        return vec![
            "-IB".into(),
            dir.join("tunnel.py").to_string_lossy().into_owned(),
        ];
    }
    Vec::new()
}

#[cfg(not(windows))]
pub fn extended_path() -> String {
    let mut parts: Vec<String> = std::env::var("PATH")
        .ok()
        .map(|s| s.split(':').map(str::to_string).collect())
        .unwrap_or_default();
    for d in FALLBACK_DIRS {
        if !parts.iter().any(|p| p == d) {
            parts.push((*d).to_string());
        }
    }
    if let Some(home) = directories::UserDirs::new() {
        for sub in [".local/bin", "bin"] {
            let dir = home.home_dir().join(sub);
            let s = dir.to_string_lossy().to_string();
            if !parts.iter().any(|p| p == &s) {
                parts.push(s);
            }
        }
    }
    parts.join(":")
}
