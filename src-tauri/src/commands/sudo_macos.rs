//! Relay sudo's actual PAM challenges through its askpass protocol. The
//! helper inherits sudo's stdin and stderr; sudo collects its stdout.
use std::io::{self, Write};
use std::process::Stdio;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

use super::sudo::{authentication_error, SUDO_PASSWORD_KEY};
use crate::error::{AppError, AppResult};
use crate::security::SecretStore;

const HELPER_ENV: &str = "SSHUTTLE_UI_SUDO_ASKPASS";
const PROMPT_PREFIX: &str = "sshuttle-ui-askpass ";

/// Dispatch before initializing Tauri or its single-instance plugin.
pub fn run_helper_if_requested() {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--sshuttle-ui-firewall"))
    {
        let result = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(AppError::Io)
            .and_then(|runtime| runtime.block_on(run_firewall()));
        match result {
            Ok(code) => std::process::exit(code),
            Err(err) => {
                eprintln!("sshuttle firewall: {err}");
                std::process::exit(1);
            }
        }
    }
    if std::env::var_os(HELPER_ENV).as_deref() != Some(std::ffi::OsStr::new("1")) {
        return;
    }
    let result = std::env::args().nth(1).and_then(|prompt| {
        let prompt = serde_json::to_string(&prompt).ok()?;
        writeln!(io::stderr().lock(), "\n{PROMPT_PREFIX}{prompt}").ok()?;
        let mut answer = String::new();
        io::stdin().read_line(&mut answer).ok()?;
        if !answer.ends_with('\n') {
            return None;
        }
        io::stdout().lock().write_all(answer.as_bytes()).ok()
    });
    std::process::exit(if result.is_some() { 0 } else { 1 });
}

/// stdin/stdout are sshuttle's firewall protocol socket. Only the validation
/// subprocess receives a password pipe. Both sudo calls have the same parent,
/// which matters for macOS sudo timestamps when the app has no terminal.
async fn run_firewall() -> AppResult<i32> {
    let dir = crate::sshuttle::resolver::bundled_bin_dir().ok_or(AppError::SshuttleMissing)?;
    let verbosity = std::env::args()
        .nth(2)
        .and_then(|arg| arg.parse::<u8>().ok())
        .filter(|&v| v <= 3)
        .ok_or_else(|| AppError::Invalid("Invalid firewall verbosity.".into()))?;
    if !super::sudo::sudo_cached().await {
        let store = SecretStore::new();
        if std::env::var_os("SSHUTTLE_UI_FIREWALL_INTERACTIVE").is_some() {
            if !authenticate(Mode::Interactive(&store)).await? {
                return Ok(1);
            }
        } else if let Some(password) = store.get(SUDO_PASSWORD_KEY)? {
            authenticate(Mode::PasswordOnly(&password)).await?;
        }
    }

    let mut sudo = Command::new("/usr/bin/sudo");
    sudo.arg("-n").arg("--").arg(dir.join("sshuttle"));
    for _ in 0..verbosity {
        sudo.arg("-v");
    }
    let status = sudo
        .args(["--method", "auto", "--firewall"])
        .env_remove("SSHPASS")
        .env_remove("SSHUTTLE_UI_FIREWALL_HELPER")
        .env_remove("SSHUTTLE_UI_FIREWALL_INTERACTIVE")
        .status()
        .await?;
    Ok(status.code().unwrap_or(1))
}

fn account_password_prompt(prompt: &str) -> bool {
    let prompt = prompt.trim();
    prompt.eq_ignore_ascii_case("password:")
        || std::env::var("USER").is_ok_and(|user| prompt == format!("[sudo] password for {user}:"))
}

// The prompt, button choice mode, and title are arguments. The hidden response
// comes back on a private stdout pipe. Preserve whitespace in passwords.
const DIALOG: &str = r#"on run argv
    set choices to {"Cancel", "Continue"}
    if item 2 of argv is "password" then set choices to {"Cancel", "Remember Password", "Continue"}
    try
        set reply to display dialog (item 1 of argv) with title (item 3 of argv) default answer "" with hidden answer buttons choices default button "Continue" cancel button "Cancel"
        return (button returned of reply) & linefeed & (text returned of reply)
    on error number -128
        return "Cancel"
    end try
end run"#;

struct Reply {
    value: String,
    remember: bool,
}

async fn ask_user(prompt: &str, password: bool) -> AppResult<Option<Reply>> {
    let output = Command::new("/usr/bin/osascript")
        .args([
            "-e",
            DIALOG,
            "--",
            prompt,
            if password { "password" } else { "challenge" },
            &format!("{} · Administrator authentication", crate::PRODUCT_NAME),
        ])
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await?;
    if !output.status.success() {
        return Err(AppError::SudoAuthentication(
            "Could not display the macOS authentication dialog.".into(),
        ));
    }
    let result = std::str::from_utf8(&output.stdout)
        .map_err(|_| AppError::SudoAuthentication("Could not read the dialog response.".into()))?;
    let result = result.strip_suffix('\n').unwrap_or(result);
    if result == "Cancel" {
        return Ok(None);
    }
    let (button, value) = result
        .split_once('\n')
        .ok_or_else(|| AppError::SudoAuthentication("Incomplete dialog response.".into()))?;
    if value.contains(['\n', '\r', '\0']) {
        return Err(AppError::Invalid("Enter a single-line response.".into()));
    }
    Ok(Some(Reply {
        value: value.to_owned(),
        remember: password && button == "Remember Password",
    }))
}

pub(super) enum Mode<'a> {
    Interactive(&'a SecretStore),
    PasswordOnly(&'a str),
}

pub(super) async fn authenticate(mode: Mode<'_>) -> AppResult<bool> {
    let mut sudo = Command::new("/usr/bin/sudo");
    sudo.args(["-A", "-v"])
        .env("SUDO_ASKPASS", std::env::current_exe()?)
        .env(HELPER_ENV, "1")
        .env("LC_ALL", "C")
        .env_remove("SUDO_PROMPT");
    tokio::time::timeout(std::time::Duration::from_secs(300), converse(sudo, mode))
        .await
        .map_err(|_| AppError::SudoAuthentication("Authentication timed out.".into()))?
}

async fn converse(mut command: Command, mode: Mode<'_>) -> AppResult<bool> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let mut stdin = child.stdin.take().expect("piped sudo stdin");
    let mut lines = BufReader::new(child.stderr.take().expect("piped sudo stderr")).lines();
    let mut diagnostic = String::new();
    let mut password_attempted = false;
    let mut remember = None;
    while let Some(line) = lines.next_line().await? {
        let Some(encoded) = line.strip_prefix(PROMPT_PREFIX) else {
            diagnostic.push_str(&line);
            diagnostic.push('\n');
            continue;
        };
        let prompt: String = serde_json::from_str(encoded)?;
        let is_password = account_password_prompt(&prompt);
        let reply = match mode {
            Mode::PasswordOnly(value) if is_password && !password_attempted => {
                Reply { value: value.to_owned(), remember: false }
            }
            Mode::PasswordOnly(_) if is_password => return Err(AppError::IncorrectSudoPassword),
            Mode::PasswordOnly(_) => return Err(AppError::SudoAuthentication(
                "sudo requires an interactive response. Connect from the app to answer the system prompt.".into()
            )),
            Mode::Interactive(store) => {
                let saved = if is_password && !password_attempted {
                    store.get(SUDO_PASSWORD_KEY)?
                } else { None };
                if let Some(value) = saved {
                    Reply { value, remember: false }
                } else if let Some(reply) = ask_user(&prompt, is_password).await? {
                    reply
                } else {
                    return Ok(false);
                }
            }
        };
        if reply.value.contains(['\n', '\r', '\0']) || reply.value.is_empty() {
            return Err(AppError::Invalid(
                "Enter a nonempty, single-line response.".into(),
            ));
        }
        stdin.write_all(reply.value.as_bytes()).await?;
        stdin.write_all(b"\n").await?;
        if is_password {
            password_attempted = true;
            remember = reply.remember.then_some(reply.value);
        }
    }
    drop(stdin);
    if !child.wait().await?.success() {
        return Err(authentication_error(&diagnostic));
    }
    if let (Mode::Interactive(store), Some(password)) = (mode, remember) {
        store.set(SUDO_PASSWORD_KEY, &password)?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(script: &str) -> Command {
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", script]);
        cmd
    }

    #[tokio::test]
    async fn password_only_cannot_answer_piv_or_otp_challenges() {
        for prompt in [
            "Enter PIN for 'Yubico PIV Authentication':",
            "One-time password:",
        ] {
            let mut cmd =
                fixture(r#"printf 'sshuttle-ui-askpass %s\n' "$1" >&2; IFS= read -r reply"#);
            cmd.args(["test", &serde_json::to_string(prompt).unwrap()]);
            let err = converse(cmd, Mode::PasswordOnly("dummy"))
                .await
                .unwrap_err();
            assert!(err.to_string().contains("interactive response"));
        }
    }

    #[tokio::test]
    async fn account_password_reaches_only_one_password_prompt() {
        let cmd = fixture(
            r#"echo 'sshuttle-ui-askpass "Password:"' >&2
            IFS= read -r response && [ "$response" = ' test $päss\word ' ] || exit 1
            echo 'sshuttle-ui-askpass "Password:"' >&2
            IFS= read -r response"#,
        );
        let err = converse(cmd, Mode::PasswordOnly(" test $päss\\word "))
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::IncorrectSudoPassword));
    }
}
