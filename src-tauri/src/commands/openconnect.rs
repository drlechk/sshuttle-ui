use std::{path::Path, process::Stdio, sync::Arc, time::Duration};

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, State};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, Command},
    sync::Mutex,
    task::JoinHandle,
};

use crate::{
    error::{AppError, AppResult},
    sshuttle::event::ConnectionPhase,
    state::AppState,
    storage::settings::SettingsRepo,
};

const SETTINGS: &str = "openconnect";
const SECRET: &str = "openconnect-login";
const SUPERVISOR: &str = include_str!("openconnect-session.sh");

#[derive(Clone, Default, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct OcGateway {
    endpoint: String,
    username: String,
    group: String,
}

impl OcGateway {
    fn validate(mut self) -> AppResult<Self> {
        self.endpoint = self.endpoint.trim().to_owned();
        self.username = self.username.trim().to_owned();
        self.group = self.group.trim().to_owned();
        if self.endpoint.is_empty() || self.username.is_empty() {
            return Err(AppError::Invalid(
                "Enter a VPN endpoint and username.".into(),
            ));
        }
        if self
            .endpoint
            .contains(|c: char| c.is_whitespace() || c.is_control())
            || self.endpoint.contains(['\\', '?', '#', '@'])
            || self.endpoint.starts_with(['-', '/'])
        {
            return Err(AppError::Invalid("Enter an HTTPS gateway address.".into()));
        }
        if !self.endpoint.contains("://") {
            self.endpoint = format!("https://{}", self.endpoint);
        }
        let url = tauri::Url::parse(&self.endpoint)
            .map_err(|_| AppError::Invalid("Invalid VPN endpoint.".into()))?;
        if url.scheme() != "https" || url.host().is_none() {
            return Err(AppError::Invalid("The VPN endpoint must use HTTPS.".into()));
        }
        self.endpoint = url.to_string();
        if self.username.contains(char::is_control) || self.group.contains(char::is_control) {
            return Err(AppError::Invalid(
                "Enter a single-line username and group.".into(),
            ));
        }
        Ok(self)
    }
}

#[derive(Default, Serialize, Deserialize, specta::Type)]
pub struct OcSettings {
    gateway: OcGateway,
    remember_password: bool,
    remember_second: bool,
}

// Check the identity inside the keychain entry as settings can be imported.
#[derive(Serialize, Deserialize)]
struct SavedLogin {
    gateway: OcGateway,
    password: String,
    second: String,
}

fn load(state: &AppState) -> AppResult<OcSettings> {
    Ok(SettingsRepo::new(&state.db)
        .get_raw(SETTINGS)?
        .map(|s| serde_json::from_str(&s))
        .transpose()?
        .unwrap_or_default())
}

#[tauri::command]
#[specta::specta]
pub fn oc_settings(state: State<'_, Arc<AppState>>) -> AppResult<OcSettings> {
    load(&state)
}

#[derive(Clone, Serialize, specta::Type)]
pub struct OcStatus {
    phase: ConnectionPhase,
    message: Option<String>,
}

impl Default for OcStatus {
    fn default() -> Self {
        Self {
            phase: ConnectionPhase::Idle,
            message: None,
        }
    }
}

#[derive(Default)]
struct Session {
    control: Option<ChildStdin>,
    worker: Option<JoinHandle<()>>,
}

#[derive(Default)]
pub struct OpenConnect {
    session: Mutex<Session>,
    status: Arc<RwLock<OcStatus>>,
}

impl OpenConnect {
    pub async fn stop(&self, app: &AppHandle) -> AppResult<()> {
        let mut session = self.session.lock().await;
        if let Some(worker) = &session.worker {
            if !worker.is_finished() {
                let mut status = self.status.write();
                if status.phase.is_active() {
                    status.phase = ConnectionPhase::Stopping;
                    let _ = app.emit("openconnect-changed", ());
                }
            }
        }
        session.control.take();
        if let Some(worker) = session.worker.as_mut() {
            tokio::time::timeout(Duration::from_secs(8), worker)
                .await
                .map_err(|_| AppError::Other("Waiting for OpenConnect to disconnect.".into()))?
                .map_err(|e| AppError::Other(e.to_string()))?;
        }
        session.worker = None;
        Ok(())
    }
}

#[tauri::command]
#[specta::specta]
pub fn oc_status(runtime: State<'_, OpenConnect>) -> OcStatus {
    runtime.status.read().clone()
}

#[tauri::command]
#[specta::specta]
pub async fn oc_disconnect(app: AppHandle, runtime: State<'_, OpenConnect>) -> AppResult<()> {
    runtime.stop(&app).await
}

fn executable() -> AppResult<&'static Path> {
    // This executable runs with administrator privileges. Avoid resolving it
    // through the working directory or a user-supplied PATH.
    [
        "/opt/homebrew/bin/openconnect",
        "/usr/local/bin/openconnect",
        "/usr/sbin/openconnect",
        "/usr/bin/openconnect",
        "/usr/local/sbin/openconnect",
        "/opt/local/sbin/openconnect",
        "/opt/local/bin/openconnect",
    ]
    .into_iter()
    .map(Path::new)
    .find(|p| p.is_file())
    .ok_or_else(|| {
        AppError::Other(
            "Install OpenConnect and vpnc-script. On macOS use brew install openconnect.".into(),
        )
    })
}

async fn launch(
    gateway: &OcGateway,
    password: &str,
    second: &str,
) -> AppResult<(Child, ChildStdin)> {
    let mut cmd = Command::new("/usr/bin/sudo");
    cmd.args(["-n", "--", "/bin/sh", "-c", SUPERVISOR, "oc-session"])
        .arg(executable()?)
        .args([
            "--protocol=anyconnect",
            "--non-inter",
            "--passwd-on-stdin",
            "--user",
        ])
        .arg(&gateway.username);
    if !gateway.group.is_empty() {
        cmd.arg("--authgroup").arg(&gateway.group);
    }
    let mut child = cmd
        .arg("--")
        .arg(&gateway.endpoint)
        .env("LC_ALL", "C")
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()?;
    let mut input = child.stdin.take().expect("piped stdin");
    for line in [password, second] {
        input.write_all(line.as_bytes()).await?;
        input.write_all(b"\n").await?;
    }
    Ok((child, input))
}

async fn monitor(app: AppHandle, mut child: Child, status: Arc<RwLock<OcStatus>>) {
    let mut lines = BufReader::new(child.stderr.take().expect("piped stderr")).split(b'\n');
    let mut failure =
        "Connection failed. Check the VPN endpoint, credentials and authentication group.";
    // Gateway messages may contain credentials. Only expose fixed messages.
    while let Ok(Some(bytes)) = lines.next_segment().await {
        let line = String::from_utf8_lossy(&bytes);
        if line.starts_with("Configured as ") {
            let mut s = status.write();
            if s.phase == ConnectionPhase::Connecting {
                s.phase = ConnectionPhase::Connected;
                let _ = app.emit("openconnect-changed", ());
            }
        } else if line.contains("certificate verification failed")
            || line.contains("Certificate verify failed")
        {
            failure = "The VPN gateway certificate could not be verified.";
        } else if line.contains("Failed to resolve") || line.contains("Failed to connect to") {
            failure = "The VPN gateway could not be reached.";
        } else if line.starts_with("sudo:") {
            failure = "Administrator authentication failed. Connect again to retry.";
        } else if line.contains("TUN") || line.contains("vpnc-script") {
            failure = "Could not configure the tunnel. Check OpenConnect and vpnc-script.";
        }
    }
    let result = child.wait().await;
    let mut s = status.write();
    if s.phase == ConnectionPhase::Stopping || result.is_ok_and(|r| r.success()) {
        s.phase = ConnectionPhase::Disconnected;
    } else {
        s.phase = ConnectionPhase::Failed;
        s.message = Some(failure.into());
    }
    let _ = app.emit("openconnect-changed", ());
}

#[tauri::command]
#[specta::specta]
pub async fn oc_apply(
    app: AppHandle,
    settings: OcSettings,
    mut password: String,
    mut second: String,
    connect: bool,
    state: State<'_, Arc<AppState>>,
    runtime: State<'_, OpenConnect>,
) -> AppResult<OcSettings> {
    if !cfg!(any(target_os = "linux", target_os = "macos")) {
        return Err(AppError::Invalid(
            "OpenConnect is supported on macOS and Linux.".into(),
        ));
    }
    let mut session = runtime.session.lock().await;
    if session.worker.as_ref().is_some_and(|w| !w.is_finished()) {
        return Err(AppError::Invalid(
            "Disconnect OpenConnect before changing the gateway.".into(),
        ));
    }
    let settings = OcSettings {
        gateway: settings.gateway.validate()?,
        ..settings
    };
    let previous = load(&state)?;
    let had_saved = previous.remember_password || previous.remember_second;
    if had_saved
        && previous.gateway == settings.gateway
        && ((settings.remember_password && password.is_empty())
            || (settings.remember_second && second.is_empty()))
    {
        if let Some(raw) = state.secrets.get(SECRET)? {
            let saved: SavedLogin = serde_json::from_str(&raw)?;
            if saved.gateway == settings.gateway {
                if settings.remember_password && password.is_empty() {
                    password = saved.password;
                }
                if settings.remember_second && second.is_empty() {
                    second = saved.second;
                }
            }
        }
    }
    for value in [&password, &second] {
        if value.contains(['\n', '\r', '\0']) || value.len() > 1023 {
            return Err(AppError::Invalid(
                "Passwords must fit on one line (maximum 1023 bytes).".into(),
            ));
        }
    }
    if (connect || settings.remember_password) && password.is_empty() {
        return Err(AppError::Invalid("Enter the VPN password.".into()));
    }
    if settings.remember_second && second.is_empty() {
        return Err(AppError::Invalid(
            "Enter the second password to remember.".into(),
        ));
    }
    if settings.remember_password || settings.remember_second {
        let login = SavedLogin {
            gateway: settings.gateway.clone(),
            password: if settings.remember_password {
                password.clone()
            } else {
                String::new()
            },
            second: if settings.remember_second {
                second.clone()
            } else {
                String::new()
            },
        };
        state.secrets.set(SECRET, &serde_json::to_string(&login)?)?;
    } else if had_saved {
        state.secrets.delete(SECRET)?;
    }
    SettingsRepo::new(&state.db).set_raw(SETTINGS, &serde_json::to_string(&settings)?)?;
    if connect {
        let (child, input) = launch(&settings.gateway, &password, &second).await?;
        *runtime.status.write() = OcStatus {
            phase: ConnectionPhase::Connecting,
            message: None,
        };
        let _ = app.emit("openconnect-changed", ());
        session.control = Some(input);
        session.worker = Some(tokio::spawn(monitor(app, child, runtime.status.clone())));
    }
    Ok(settings)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gateway(endpoint: &str) -> OcGateway {
        OcGateway {
            endpoint: endpoint.into(),
            username: "test".into(),
            group: String::new(),
        }
    }

    #[test]
    fn validates_gateway_before_selecting_credentials() {
        assert_eq!(
            gateway(" vpn.example.org:8443/group ")
                .validate()
                .unwrap()
                .endpoint,
            "https://vpn.example.org:8443/group"
        );
        for bad in [
            "http://vpn.test",
            "https://user:pw@vpn.test",
            "vpn.test?secret=1",
            "--config=other",
            "vpn.test\n--insecure",
            "",
        ] {
            assert!(gateway(bad).validate().is_err());
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn supervisor_preserves_both_passwords_and_stops_on_pipe_close() {
        let mut child = Command::new("/bin/sh")
            .args([
                "-c",
                SUPERVISOR,
                "fixture",
                "/bin/sh",
                "-c",
                r#"IFS= read -r first && IFS= read -r second || exit 1
               [ "$first" = ' pa$\ss ' ] && [ "$second" = '012345' ] || exit 2
               if IFS= read -r extra; then exit 3; fi
               trap 'exit 42' TERM
               echo ready >&2
               while :; do sleep 0.1; done"#,
            ])
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut pipe = child.stdin.take().unwrap();
        pipe.write_all(b" pa$\\ss \n012345\n").await.unwrap();
        let mut logs = BufReader::new(child.stderr.take().unwrap()).lines();
        let deadline = Duration::from_secs(5);
        assert_eq!(
            tokio::time::timeout(deadline, logs.next_line())
                .await
                .unwrap()
                .unwrap()
                .as_deref(),
            Some("ready")
        );
        drop(pipe);
        assert_eq!(
            tokio::time::timeout(deadline, child.wait())
                .await
                .unwrap()
                .unwrap()
                .code(),
            Some(42)
        );
    }
}
