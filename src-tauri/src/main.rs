#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

fn main() {
    #[cfg(windows)]
    if std::env::var_os("SSHUTTLE_UI_SSH_ASKPASS").as_deref() == Some(std::ffi::OsStr::new("1")) {
        use std::os::windows::process::CommandExt;
        // OpenSSH inherits the two standard pipes. Keep this helper out of
        // the Tauri single-instance and window initialization paths.
        let result = sshuttle_ui_lib::sshuttle::resolver::bundled_bin_dir().and_then(|dir| {
            let prompt = std::env::args_os().nth(1)?;
            std::process::Command::new(dir.join("python.exe"))
                .args(["-IB"])
                .arg(dir.join("askpass.py"))
                .arg(sshuttle_ui_lib::PRODUCT_NAME)
                .arg(prompt)
                .creation_flags(0x08000000)
                .status()
                .ok()
        });
        std::process::exit(result.and_then(|s| s.code()).unwrap_or(1));
    }
    #[cfg(target_os = "macos")]
    sshuttle_ui_lib::commands::sudo_macos::run_helper_if_requested();
    #[cfg(unix)]
    sshuttle_ui_lib::ssh::askpass::run_if_requested();
    sshuttle_ui_lib::run();
}
