//! Answer the actual OpenSSH prompt. The tunnel's askpass child can run under
//! sudo on Linux, so the confirmation dialog belongs to the desktop process.
use std::io::{Read, Write};
use std::net::Shutdown;
use std::os::unix::{fs::PermissionsExt, net::UnixStream, process::CommandExt};
use std::path::Path;
use std::time::Duration;

use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixListener;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use crate::error::AppResult;

const SOCKET: &str = "SSHUTTLE_UI_HOST_DIALOG";
const ORIGINAL: &str = "SSHUTTLE_UI_ORIGINAL_ASKPASS";
const PASSWORD_PROMPT: &str = "SSHUTTLE_UI_PASSWORD_PROMPT";
const TRUST: &str = "Trust and connect";
const MAX_PROMPT: usize = 32768;

fn is_host_question(prompt: &str) -> bool {
    let question = prompt.trim_end();
    question.starts_with("The authenticity of host '")
        && (question
            .ends_with("Are you sure you want to continue connecting (yes/no/[fingerprint])?")
            || question.ends_with("Are you sure you want to continue connecting (yes/no)?"))
}

pub(crate) struct HostDialog {
    task: JoinHandle<()>,
    _directory: tempfile::TempDir,
}

impl Drop for HostDialog {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub(crate) fn configure(
    cmd: &mut tokio::process::Command,
    app: &AppHandle,
    interactive: bool,
    settings: Option<&str>,
    password: bool,
) -> AppResult<Option<HostDialog>> {
    let exe = std::env::current_exe()?;
    cmd.env_remove(SOCKET)
        .env_remove(ORIGINAL)
        .env_remove(PASSWORD_PROMPT)
        .env("SSHUTTLE_UI_SSH_ASKPASS", "1")
        .env("SSH_ASKPASS", &exe)
        .env("SSH_ASKPASS_REQUIRE", "force");
    if let Some(original) = std::env::var_os("SSH_ASKPASS").filter(|p| Path::new(p) != exe) {
        cmd.env(ORIGINAL, original);
    }
    if let (true, Some(settings)) = (password, settings) {
        let field = |key| settings.lines().find_map(|line| line.strip_prefix(key));
        if let (Some(user), Some(host)) = (
            field("user "),
            field("hostkeyalias ").or_else(|| field("hostname ")),
        ) {
            cmd.env(PASSWORD_PROMPT, format!("{user}@{host}'s password:"));
        }
    }
    if !interactive {
        return Ok(None);
    }
    let directory = tempfile::Builder::new()
        .prefix("shuttle-host-")
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir_in("/tmp")?;
    let socket = directory.path().join("confirm");
    let listener = UnixListener::bind(&socket)?;
    cmd.env(SOCKET, socket);
    let app = app.clone();
    let task = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut question = String::new();
            if !matches!(
                tokio::time::timeout(
                    Duration::from_secs(5),
                    (&mut stream)
                        .take(MAX_PROMPT as u64 + 1)
                        .read_to_string(&mut question)
                )
                .await,
                Ok(Ok(_))
            ) || question.len() > MAX_PROMPT
                || !is_host_question(&question)
            {
                continue;
            }
            let (send, receive) = oneshot::channel();
            let Ok(()) = crate::system::window_guard::show(&app) else {
                continue;
            };
            let Some(main) = app.get_webview_window("main") else {
                continue;
            };
            app.dialog()
                .message(format!("{question}\n\nCompare this fingerprint with the one provided by your administrator."))
                .title("Verify SSH host key")
                .parent(&main)
                .kind(MessageDialogKind::Warning)
                .buttons(MessageDialogButtons::OkCancelCustom(TRUST.into(), "Cancel".into()))
                .show(move |trusted| { let _ = send.send(trusted); });
            let yes = receive.await.unwrap_or(false);
            let _ = stream.write_all(if yes { b"Y" } else { b"N" }).await;
        }
    });
    Ok(Some(HostDialog {
        task,
        _directory: directory,
    }))
}

fn confirmed(prompt: &str) -> Option<bool> {
    let mut stream = UnixStream::connect(std::env::var_os(SOCKET)?).ok()?;
    stream.write_all(prompt.as_bytes()).ok()?;
    stream.shutdown(Shutdown::Write).ok()?;
    let mut reply = [0];
    stream.read_exact(&mut reply).ok()?;
    Some(reply == *b"Y")
}

/// Run before Tauri's single-instance initialization. The macOS firewall and
/// sudo helpers are dispatched separately before this function.
pub fn run_if_requested() {
    if std::env::var_os("SSHUTTLE_UI_SSH_ASKPASS").as_deref() != Some("1".as_ref()) {
        return;
    }
    let Some(prompt) = std::env::args_os()
        .nth(1)
        .and_then(|p| p.into_string().ok())
    else {
        std::process::exit(1)
    };
    if is_host_question(&prompt) {
        println!(
            "{}",
            if confirmed(&prompt) == Some(true) {
                "yes"
            } else {
                "no"
            }
        );
        std::process::exit(0);
    }
    if std::env::var(PASSWORD_PROMPT).is_ok_and(|expected| expected == prompt.trim_end()) {
        if let Ok(value) = std::env::var("SSHPASS") {
            if !value.contains(['\n', '\r']) {
                println!("{value}");
                std::process::exit(0);
            }
        }
    }
    // Preserve user-configured passphrase/PIN helpers for other SSH prompts.
    if std::env::var_os(SOCKET).is_some() && unsafe { libc::geteuid() } != 0 {
        let fallback = std::env::var_os(ORIGINAL).or_else(|| {
            [
                "/usr/bin/ssh-askpass",
                "/usr/lib/ssh/ssh-askpass",
                "/usr/libexec/openssh/ssh-askpass",
                "/usr/X11R6/bin/ssh-askpass",
            ]
            .iter()
            .find(|p| Path::new(p).is_file())
            .map(Into::into)
        });
        if let Some(path) = fallback {
            let _ = std::process::Command::new(&path)
                .arg(prompt)
                .env("SSH_ASKPASS", &path)
                .env_remove("SSHUTTLE_UI_SSH_ASKPASS")
                .env_remove("SSHPASS")
                .exec();
        }
    }
    std::process::exit(1);
}

#[cfg(test)]
mod tests {
    use super::is_host_question;

    #[test]
    fn distinguishes_server_trust_from_user_authentication_and_changed_keys() {
        let header = "The authenticity of host '[gatekeeper]:2222' can't be established.\nED25519 key fingerprint is SHA256:abc.";
        for choices in ["yes/no", "yes/no/[fingerprint]"] {
            let question =
                format!("{header}\nAre you sure you want to continue connecting ({choices})? ");
            assert!(is_host_question(&question));
        }
        for prompt in [
            "Enter passphrase for key '/test/key': ",
            "user@gatekeeper's password: ",
            "Are you sure you want to continue connecting (yes/no)?",
            "WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!",
        ] {
            assert!(!is_host_question(prompt));
        }
    }
}
