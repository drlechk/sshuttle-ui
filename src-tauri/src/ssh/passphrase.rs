//! Unlock explicit identities locally, before starting the VPN or SSH transport.
//! Only the per-connection agent receives key material. OpenSSH can still use
//! the user's configured agent for other hops.
use crate::error::{AppError, AppResult};
use crate::sshuttle::{manager::effective_ssh_settings, SshAuth, SshuttleConfig};
use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tempfile::TempDir;
use tokio::io::AsyncWriteExt;
use tokio::process::{Child, Command};

fn local(program: &str) -> Command {
    let mut cmd = Command::new(program);
    cmd.env("LC_ALL", "C")
        .env("SSH_ASKPASS_REQUIRE", "never")
        .env_remove("SSH_ASKPASS")
        .env_remove("DISPLAY")
        .stdin(Stdio::null())
        .kill_on_drop(true);
    cmd
}

fn expand_home(path: &str) -> PathBuf {
    if let (Ok(rest), Some(user)) = (
        Path::new(path).strip_prefix("~"),
        directories::UserDirs::new(),
    ) {
        user.home_dir().join(rest)
    } else {
        PathBuf::from(path)
    }
}

async fn encrypted(path: &Path) -> AppResult<bool> {
    if !path.is_file() {
        return Ok(false);
    }
    let out = local("/usr/bin/ssh-keygen")
        .args(["-y", "-P", "", "-f"])
        .arg(path)
        .output()
        .await?;
    // Public IdentityFiles, security keys and bad permissions should continue
    // through the normal SSH path. Only prompt on a known decryption failure.
    Ok(!out.status.success()
        && String::from_utf8_lossy(&out.stderr)
            .contains("incorrect passphrase supplied to decrypt private key"))
}

async fn already_loaded(path: &Path, config: &SshuttleConfig) -> bool {
    let mut list = local("/usr/bin/ssh-add");
    if let Some(settings) = effective_ssh_settings(config).await {
        if let Some(agent) = settings
            .lines()
            .find_map(|s| s.strip_prefix("identityagent "))
        {
            match agent {
                "none" => return false,
                "SSH_AUTH_SOCK" => {}
                name if name.starts_with('$') => {
                    let Some(sock) = std::env::var_os(name[1..].trim_matches(['{', '}'])) else {
                        return false;
                    };
                    list.env("SSH_AUTH_SOCK", sock);
                }
                path => {
                    list.env("SSH_AUTH_SOCK", expand_home(path));
                }
            }
        }
    }
    let Ok(Ok(keys)) = tokio::time::timeout(
        Duration::from_secs(3),
        list.args(["-l", "-E", "sha256"]).output(),
    )
    .await
    else {
        return false;
    };
    if !keys.status.success() {
        return false;
    }
    let Ok(key) = local("/usr/bin/ssh-keygen")
        .args(["-E", "sha256", "-lf"])
        .arg(path)
        .output()
        .await
    else {
        return false;
    };
    let info = String::from_utf8_lossy(&key.stdout);
    let Some(id) = info
        .split_whitespace()
        .nth(1)
        .filter(|s| s.starts_with("SHA256:"))
    else {
        return false;
    };
    String::from_utf8_lossy(&keys.stdout)
        .lines()
        .any(|line| line.split_whitespace().nth(1) == Some(id))
}

pub(crate) struct SessionAgent {
    // ssh-agent execs cat, and monitors its lifetime. Closing its private
    // stdin on app exit (including a crash) also terminates the agent.
    _owner: Child,
    dir: TempDir,
    socket: PathBuf,
}

impl SessionAgent {
    async fn start() -> AppResult<Self> {
        // Keep the socket below Darwin's Unix socket path limit.
        let dir = tempfile::Builder::new()
            .prefix("shuttle-key-")
            .permissions(Permissions::from_mode(0o700))
            .tempdir_in("/tmp")?;
        let socket = dir.path().join("agent");
        let mut owner = local("/usr/bin/ssh-agent")
            .arg("-a")
            .arg(&socket)
            .arg("/bin/cat")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        for _ in 0..100 {
            if owner.try_wait()?.is_some() {
                break;
            }
            if socket.exists() {
                return Ok(Self {
                    _owner: owner,
                    dir,
                    socket,
                });
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        Err("Could not start the SSH agent for this connection.".into())
    }

    async fn add(&self, path: &Path, value: &str, keychain: bool) -> AppResult<bool> {
        let mut cmd = local("/usr/bin/ssh-add");
        cmd.env("SSH_AUTH_SOCK", &self.socket);
        if keychain {
            // -K is the Keychain option on macOS 10.15 as well as current
            // Apple OpenSSH when explicitly selecting Apple's behavior.
            cmd.arg("-K")
                .env("APPLE_SSH_ADD_BEHAVIOR", "macos")
                .env_remove("SSH_SK_PROVIDER");
        }
        // ssh-add's RP_ALLOW_STDIN can prefer /dev/tty during app:dev.
        // Detach from any terminal so only our private pipe can answer.
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() == -1 {
                    Err(std::io::Error::last_os_error())
                } else {
                    Ok(())
                }
            });
        }
        let mut child = cmd
            .arg("--")
            .arg(path)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()?;
        if !value.is_empty() {
            let mut input = child.stdin.take().expect("piped ssh-add stdin");
            input.write_all(value.as_bytes()).await?;
            input.write_all(b"\n").await?;
        }
        let out = child.wait_with_output().await?;
        if out.status.success() {
            return Ok(true);
        }
        let diagnostic = String::from_utf8_lossy(&out.stderr);
        if diagnostic.contains("Bad passphrase")
            || (value.is_empty() && diagnostic.contains("Enter passphrase"))
        {
            return Ok(false);
        }
        Err(AppError::Other(
            "OpenSSH could not load the selected key into the connection’s agent.".into(),
        ))
    }

    async fn write_public_identity(&self) -> AppResult<()> {
        // Older PEM keys can lack a companion .pub. OpenSSH needs a public
        // IdentityFile to select the unlocked agent key with IdentitiesOnly.
        let keys = local("/usr/bin/ssh-add")
            .arg("-L")
            .env("SSH_AUTH_SOCK", &self.socket)
            .output()
            .await?;
        let first = keys
            .stdout
            .split(|&b| b == b'\n')
            .next()
            .filter(|s| !s.is_empty());
        match first {
            Some(key) if keys.status.success() => {
                std::fs::write(self.dir.path().join("identity.pub"), key)?
            }
            _ => return Err("The connection’s SSH agent has no public identity.".into()),
        }
        Ok(())
    }

    pub(crate) fn configure(&self, config: &mut SshuttleConfig) {
        config.extra_ssh_options.splice(
            0..0,
            [
                format!("IdentityAgent={}", self.socket.display()),
                format!(
                    "IdentityFile={}",
                    self.dir.path().join("identity.pub").display()
                ),
            ],
        );
    }
}

const DIALOG: &str = r#"on run argv
    activate
    try
        set reply to display dialog (item 1 of argv) with title "SSH-Schlüssel entsperren" default answer "" with hidden answer buttons {"Abbrechen", "Im Schlüsselbund sichern", "Einmal entsperren"} default button "Einmal entsperren" cancel button "Abbrechen"
        return (button returned of reply) & linefeed & (text returned of reply)
    on error number -128
        return "Abbrechen"
    end try
end run"#;

fn reply(text: &str) -> AppResult<(&str, bool)> {
    let text = text.strip_suffix('\n').unwrap_or(text);
    if text == "Abbrechen" {
        return Err("SSH key unlock cancelled.".into());
    }
    let (choice, value) = text
        .split_once('\n')
        .ok_or("Incomplete passphrase dialog response.")?;
    if value.contains(['\n', '\r', '\0']) {
        return Err("Enter a single-line SSH key passphrase.".into());
    }
    match choice {
        "Einmal entsperren" => Ok((value, false)),
        "Im Schlüsselbund sichern" => Ok((value, true)),
        _ => Err("Unknown passphrase dialog response.".into()),
    }
}

pub(crate) async fn prepare(
    config: &SshuttleConfig,
    interactive: bool,
) -> AppResult<Option<SessionAgent>> {
    let Some(identity) = config
        .identity_file
        .as_deref()
        .filter(|_| matches!(config.auth, SshAuth::Key))
    else {
        return Ok(None);
    };
    let path = expand_home(identity);
    if !encrypted(&path).await? || already_loaded(&path, config).await {
        return Ok(None);
    }
    let agent = SessionAgent::start().await?;
    if !agent.add(&path, "", true).await? {
        if !interactive {
            return Err(
                "SSH key is locked. Connect from the app or the menu bar to unlock it.".into(),
            );
        }
        let mut message = format!(
            "Passphrase für den SSH-Schlüssel eingeben:\n{}",
            path.display()
        );
        loop {
            let out = local("/usr/bin/osascript")
                .args(["-e", DIALOG, "--", &message])
                .output()
                .await?;
            if !out.status.success() {
                return Err("Could not display the SSH key passphrase dialog.".into());
            }
            let (value, remember) = reply(
                std::str::from_utf8(&out.stdout)
                    .map_err(|_| "Invalid passphrase dialog response.")?,
            )?;
            if !value.is_empty() && agent.add(&path, value, remember).await? {
                if remember && !agent.add(&path, "", true).await? {
                    return Err("The key was unlocked, but its passphrase could not be saved in macOS Keychain.".into());
                }
                break;
            }
            message = format!("Der Schlüssel konnte mit dieser Passphrase nicht entsperrt werden. Bitte erneut eingeben:\n{}", path.display());
        }
    }
    agent.write_public_identity().await?;
    Ok(Some(agent))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dialog_choice_and_spaces() {
        assert_eq!(
            reply("Einmal entsperren\n pä$$ ' \n").unwrap(),
            (" pä$$ ' ", false)
        );
        assert_eq!(reply("Im Schlüsselbund sichern\nx\n").unwrap(), ("x", true));
        assert!(reply("Abbrechen\n").is_err());
        assert!(reply("Einmal entsperren\nx\ny\n").is_err());
    }

    async fn test_key(dir: &TempDir) -> PathBuf {
        let path = dir.path().join("test key");
        assert!(local("/usr/bin/ssh-keygen")
            .args(["-qt", "ed25519", "-N", " test passphrase ", "-f"])
            .arg(&path)
            .status()
            .await
            .unwrap()
            .success());
        path
    }

    #[tokio::test]
    async fn isolated_agent_unlocks_signs_and_is_reused() {
        let dir = tempfile::tempdir().unwrap();
        let path = test_key(&dir).await;
        assert!(encrypted(&path).await.unwrap());
        assert!(!encrypted(&path.with_extension("pub")).await.unwrap());
        let agent = SessionAgent::start().await.unwrap();
        assert!(!agent.add(&path, "incorrect", false).await.unwrap());
        assert!(agent.add(&path, " test passphrase ", false).await.unwrap());
        agent.write_public_identity().await.unwrap();
        let mut cfg = SshuttleConfig {
            host: "localhost".into(),
            auth: SshAuth::Key,
            identity_file: Some(path.to_str().unwrap().into()),
            ..Default::default()
        };
        agent.configure(&mut cfg);
        let socket = agent.socket.clone();
        let status = local("/usr/bin/ssh-add")
            .arg("-T")
            .arg(agent.dir.path().join("identity.pub"))
            .env("SSH_AUTH_SOCK", &socket)
            .status()
            .await
            .unwrap();
        assert!(status.success());
        assert!(prepare(&cfg, false).await.unwrap().is_none());
        drop(agent);
        assert!(!socket.exists());
    }

    #[tokio::test]
    #[ignore = "writes and removes a unique test identity's Apple OpenSSH Keychain entry"]
    async fn remembered_identity_unlocks_a_new_connection() {
        let dir = tempfile::tempdir().unwrap();
        let path = test_key(&dir).await;
        let agent = SessionAgent::start().await.unwrap();
        // Keep cleanup targeted to this generated key, including on panic.
        struct Cleanup<'a>(&'a Path, &'a Path);
        impl Drop for Cleanup<'_> {
            fn drop(&mut self) {
                let _ = std::process::Command::new("/usr/bin/ssh-add")
                    .args(["-d", "-K", "--"])
                    .arg(self.0)
                    .env("SSH_AUTH_SOCK", self.1)
                    .env("APPLE_SSH_ADD_BEHAVIOR", "macos")
                    .env_remove("SSH_SK_PROVIDER")
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
        }
        let _cleanup = Cleanup(&path, &agent.socket);
        assert!(!agent.add(&path, "", true).await.unwrap());
        assert!(agent.add(&path, " test passphrase ", false).await.unwrap());
        assert!(
            !agent.add(&path, "", true).await.unwrap(),
            "one-time unlock persisted"
        );
        assert!(agent.add(&path, " test passphrase ", true).await.unwrap());
        let config = SshuttleConfig {
            host: "localhost".into(),
            auth: SshAuth::Key,
            identity_file: Some(path.to_str().unwrap().into()),
            extra_ssh_options: vec!["IdentityAgent=none".into()],
            ..Default::default()
        };
        assert!(prepare(&config, false).await.unwrap().is_some());
    }
}
