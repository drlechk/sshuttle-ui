//! Sudo pre-authentication helpers.
//!
//! sshuttle needs root privileges to install firewall rules. From a GUI
//! `.app` there's no controlling terminal, so a bare `sudo sshuttle …` will
//! fail with "a terminal is required to read the password" or
//! "askpass helper" errors, and sshuttle then dies with `fw: fatal: …`.
//!
//! On macOS, interactive validation uses sudo's askpass protocol so PAM
//! can request the actual credential (for example a smart card PIN).
//! Other platforms with sudo validate the account password over stdin.
//! A successful validation primes sudo's timestamp for the tunnel launch.

use std::process::Stdio;
use std::sync::Arc;

use serde::Serialize;
use tauri::State;
#[cfg(not(target_os = "macos"))]
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
#[cfg(not(target_os = "macos"))]
use tokio::process::Command;

use crate::audit::{log_audit, AuditActor, AuditResult};
use crate::error::{AppError, AppResult};
use crate::sshuttle::extended_path;
use crate::state::AppState;

/// Keychain key used for the optional saved sudo password.
pub const SUDO_PASSWORD_KEY: &str = "sudo-password";

#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SudoStatus {
    /// True if `sudo -n -v` succeeds (cached creds are valid right now).
    pub cached: bool,
    /// True if there is a password saved in the platform keychain.
    pub has_saved_password: bool,
    /// Platforms where `sudo` isn't applicable (e.g. native Windows host).
    pub supported: bool,
    pub native_prompts: bool,
}

/// Quick check: returns the current state of sudo authentication. The
/// frontend uses this to decide whether to open the password dialog.
#[tauri::command]
#[specta::specta]
pub async fn sudo_status(state: State<'_, Arc<AppState>>) -> AppResult<SudoStatus> {
    let supported = sudo_supported();
    let cached = if supported {
        sudo_cached().await
    } else {
        false
    };
    let has_saved_password = state.secrets.presence(SUDO_PASSWORD_KEY).has_value;
    Ok(SudoStatus {
        cached,
        native_prompts: cfg!(target_os = "macos"),
        has_saved_password,
        supported,
    })
}

/// Attempt to pre-authenticate sudo. If `password` is `None`, we try the
/// keychain-saved password first (if any). Returns `true` when sudo's
/// credential cache is now primed.
#[tauri::command]
#[specta::specta]
pub async fn sudo_authenticate(
    password: Option<String>,
    save: bool,
    interactive: Option<bool>,
    state: State<'_, Arc<AppState>>,
) -> AppResult<bool> {
    let audit = &state.audit;
    if !sudo_supported() {
        log_audit(
            audit,
            AuditActor::User,
            "sudo.authenticate",
            AuditResult::Failure,
            serde_json::json!({ "error": "sudo is not used on this platform" }),
        );
        return Err(AppError::Invalid(
            "sudo is not used on this platform".into(),
        ));
    }

    // Already cached → nothing to do.
    if sudo_cached().await {
        log_audit(
            audit,
            AuditActor::User,
            "sudo.authenticate",
            AuditResult::Success,
            serde_json::json!({ "remembered": save, "alreadyCached": true }),
        );
        return Ok(true);
    }

    if interactive == Some(true) {
        #[cfg(target_os = "macos")]
        {
            use super::sudo_macos::{authenticate, Mode};
            let result = authenticate(Mode::Interactive(&state.secrets)).await;
            log_audit(
                audit,
                AuditActor::User,
                "sudo.authenticate",
                if matches!(result, Ok(true)) {
                    AuditResult::Success
                } else {
                    AuditResult::Failure
                },
                serde_json::json!({ "interactive": true }),
            );
            return result;
        }
        #[cfg(not(target_os = "macos"))]
        return Err(AppError::Invalid(
            "System authentication dialogs are unavailable.".into(),
        ));
    }

    // Use the supplied password, otherwise fall back to the keychain.
    let supplied_password = password.filter(|p| !p.is_empty());
    let used_saved_password = supplied_password.is_none();
    let pwd = match supplied_password {
        Some(p) => p,
        _ => match state.secrets.get(SUDO_PASSWORD_KEY)? {
            Some(p) => p,
            None => {
                log_audit(
                    audit,
                    AuditActor::User,
                    "sudo.authenticate",
                    AuditResult::Failure,
                    serde_json::json!({ "error": "no password available" }),
                );
                return Ok(false);
            }
        },
    };

    match validate_password(&pwd).await {
        Ok(()) => {
            if save {
                // User opted in to keychain caching.
                state.secrets.set(SUDO_PASSWORD_KEY, &pwd)?;
            }
            log_audit(
                audit,
                AuditActor::User,
                "sudo.authenticate",
                AuditResult::Success,
                serde_json::json!({ "remembered": save }),
            );
            Ok(true)
        }
        Err(e) => {
            // If a saved password was tried automatically and it's now wrong,
            // remove it so we don't loop forever.
            if used_saved_password && matches!(e, AppError::IncorrectSudoPassword) {
                let _ = state.secrets.delete(SUDO_PASSWORD_KEY);
            }
            log_audit(
                audit,
                AuditActor::User,
                "sudo.authenticate",
                AuditResult::Failure,
                serde_json::json!({ "error": e.to_string() }),
            );
            Err(e)
        }
    }
}

/// Forget the saved sudo password and (best-effort) drop the in-kernel
/// credential cache so the next attempt re-prompts.
#[tauri::command]
#[specta::specta]
pub async fn sudo_forget(state: State<'_, Arc<AppState>>) -> AppResult<()> {
    let _ = state.secrets.delete(SUDO_PASSWORD_KEY);
    if sudo_supported() {
        // sudo -k clears the timestamp file → next sudo will re-prompt.
        let _ = tokio::process::Command::new("sudo")
            .arg("-k")
            .env("PATH", extended_path())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await;
    }
    log_audit(
        &state.audit,
        AuditActor::User,
        "sudo.forget",
        AuditResult::Success,
        serde_json::json!({}),
    );
    Ok(())
}

fn sudo_supported() -> bool {
    cfg!(any(target_os = "macos", target_os = "linux"))
}

/// Run `sudo -n -v`: returns `true` only if cached credentials are valid
/// (no prompt would be required).
pub(crate) async fn sudo_cached() -> bool {
    let status = tokio::process::Command::new("sudo")
        .args(["-n", "-v"])
        .env("PATH", extended_path())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await;
    matches!(status, Ok(s) if s.success())
}

#[cfg(target_os = "macos")]
pub(crate) async fn validate_password(password: &str) -> AppResult<()> {
    use super::sudo_macos::{authenticate, Mode};
    authenticate(Mode::PasswordOnly(password)).await.map(|_| ())
}

// A newline makes the prompt readable as a complete record even when sudo
// writes it in several chunks. It is never shown in the UI.
#[cfg(not(target_os = "macos"))]
const PASSWORD_PROMPT: &str = "[sshuttle-ui password]\n";

/// Pipe the password to `sudo -S -v`. Success ⇒ creds cached.
#[cfg(not(target_os = "macos"))]
pub(crate) async fn validate_password(password: &str) -> AppResult<()> {
    let mut sudo = Command::new("sudo");
    sudo.args(["-S", "-v", "-p", PASSWORD_PROMPT])
        .env("LC_ALL", "C")
        .env("PATH", extended_path());

    tokio::time::timeout(
        std::time::Duration::from_secs(120),
        answer_password_prompt(sudo, password),
    )
    .await
    .map_err(|_| AppError::SudoAuthentication("Timed out waiting for sudo.".into()))?
}

#[cfg(not(target_os = "macos"))]
async fn answer_password_prompt(mut command: Command, password: &str) -> AppResult<()> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| AppError::Other(format!("failed to spawn sudo: {e}")))?;

    let mut stdin = child.stdin.take();
    let mut stderr = BufReader::new(child.stderr.take().expect("piped sudo stderr"));
    let mut line = Vec::new();
    let mut diagnostic = Vec::new();
    let mut answered = false;
    let mut prompted_again = false;
    while stderr.read_until(b'\n', &mut line).await? != 0 {
        if let Some(prefix) = line.strip_suffix(PASSWORD_PROMPT.as_bytes()) {
            diagnostic.extend_from_slice(prefix);
            if answered {
                // One submission per dialog. EOF lets sudo finish a retry
                // without replaying a credential or blocking the UI.
                stdin.take();
                prompted_again = true;
            } else if let Some(pipe) = stdin.as_mut() {
                pipe.write_all(password.as_bytes()).await?;
                pipe.write_all(b"\n").await?;
                answered = true;
            }
        } else {
            diagnostic.extend_from_slice(&line);
        }
        line.clear();
    }

    drop(stdin);
    if child.wait().await?.success() {
        return Ok(());
    }

    let err = authentication_error(&String::from_utf8_lossy(&diagnostic));
    if prompted_again
        && matches!(&err, AppError::SudoAuthentication(msg) if msg.contains("no password was provided"))
    {
        return Err(AppError::SudoAuthentication(
            "sudo requested another response after receiving the password.".into(),
        ));
    }
    Err(err)
}

pub(super) fn authentication_error(stderr: &str) -> AppError {
    let lower = stderr.to_ascii_lowercase();
    if lower.contains("incorrect password") || lower.contains("sorry, try again") {
        return AppError::IncorrectSudoPassword;
    }

    let detail = stderr
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("sudo exited without an error message.");
    AppError::SudoAuthentication(detail.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(all(unix, not(target_os = "macos")))]
    async fn run_prompt_fixture(script: &str) -> AppResult<()> {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script, "sudo-fixture", PASSWORD_PROMPT]);
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            answer_password_prompt(command, " test $päss\\word "),
        )
        .await
        .expect("password exchange stalled")
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[tokio::test]
    async fn delivers_exactly_one_password_when_prompted() {
        run_prompt_fixture(
            r#"printf 'PAM notice\n%s' "$1" >&2
               IFS= read -r line && [ "$line" = ' test $päss\word ' ] || exit 1
               printf '%s' "$1" >&2
               if IFS= read -r line; then exit 1; fi"#,
        )
        .await
        .unwrap();
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[tokio::test]
    async fn handles_sudo_exit_without_a_prompt() {
        run_prompt_fixture("exit 0").await.unwrap();
        let err = run_prompt_fixture("echo 'sudo: account expired' >&2; exit 1")
            .await
            .unwrap_err();
        assert!(err.to_string().contains("account expired"));
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[tokio::test]
    async fn distinguishes_a_second_prompt_from_missing_input() {
        let err = run_prompt_fixture(
            r#"printf '%s' "$1" >&2
               IFS= read -r line || exit 1
               printf '%s' "$1" >&2
               IFS= read -r line
               echo 'sudo: no password was provided' >&2
               exit 1"#,
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("requested another response"));
    }

    #[test]
    fn shows_sudo_diagnostic_after_blank_lines() {
        let err = authentication_error("\n \r\n sudo: account validation failed\nmore details");
        assert_eq!(
            err.to_string(),
            "Administrator authentication failed. sudo: account validation failed"
        );
    }

    #[test]
    fn handles_empty_stderr() {
        assert!(authentication_error(" \r\n")
            .to_string()
            .contains("sudo exited without an error message"));
    }

    #[test]
    fn recognizes_password_rejection_after_other_output() {
        assert!(matches!(
            authentication_error(
                "\nsudo: no password was provided\nsudo: 1 incorrect password attempt"
            ),
            AppError::IncorrectSudoPassword
        ));
    }
}
