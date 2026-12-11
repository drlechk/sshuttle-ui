pub(super) mod backup;
pub(crate) mod diagnostics;

use std::{path::PathBuf, process::Stdio, sync::Arc, time::Duration};

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use tauri::{
    AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
    WindowEvent,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, Command},
    sync::{oneshot, watch, Mutex},
    task::JoinHandle,
};
use uuid::Uuid;

use crate::{
    error::{AppError, AppResult},
    sshuttle::event::{ConnectionPhase, LogLevel},
    state::AppState,
    storage::{profiles::ProfileRepo, settings::SettingsRepo, Database},
};

const SETTINGS: &str = "openconnect";
const SECRET: &str = "openconnect-login";
#[cfg(unix)]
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

#[derive(Clone, Default, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct OcSettings {
    id: String,
    name: String,
    gateway: OcGateway,
    // Older single-gateway settings offered a second factor without requiring it.
    require_second: Option<bool>,
    remember_password: bool,
    remember_second: bool,
}

impl OcSettings {
    fn prompt(&self, password: bool, second: bool, admin: bool) -> OcPrompt {
        OcPrompt {
            second_required: self.require_second == Some(true),
            request_id: Uuid::new_v4().to_string(),
            name: self.name.clone(),
            gateway: self.gateway.clone(),
            password,
            second,
            admin,
        }
    }

    fn secret_key(&self) -> String {
        if self.id == "legacy" {
            SECRET.into()
        } else {
            format!("openconnect-login-{}", self.id)
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
struct SavedLogin {
    gateway: OcGateway,
    password: String,
    second: String,
}

pub(super) fn load(db: &Database) -> AppResult<Vec<OcSettings>> {
    decode_settings(SettingsRepo::new(db).get_raw(SETTINGS)?.as_deref())
}

fn decode_settings(raw: Option<&str>) -> AppResult<Vec<OcSettings>> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Stored {
        Endpoints(Vec<OcSettings>),
        Legacy {
            gateway: OcGateway,
            remember_password: bool,
            remember_second: bool,
        },
    }
    let Some(raw) = raw else {
        return Ok(vec![]);
    };
    Ok(match serde_json::from_str(raw)? {
        Stored::Endpoints(all) => all,
        Stored::Legacy {
            gateway,
            remember_password,
            remember_second,
        } => vec![OcSettings {
            id: "legacy".into(),
            name: gateway.endpoint.clone(),
            gateway,
            remember_password,
            remember_second,
            require_second: remember_second.then_some(true),
        }],
    })
}

fn lookup<'a>(all: &'a [OcSettings], id: &str) -> AppResult<&'a OcSettings> {
    all.iter().find(|e| e.id == id).ok_or_else(|| {
        AppError::Invalid(
            "VPN endpoint unavailable. Select an endpoint in the profile editor.".into(),
        )
    })
}

fn credentials(state: &AppState, endpoint: &OcSettings) -> AppResult<SavedLogin> {
    if endpoint.remember_password || endpoint.remember_second {
        if let Some(raw) = state.secrets.get(&endpoint.secret_key())? {
            let mut login: SavedLogin = serde_json::from_str(&raw)?;
            if login.gateway == endpoint.gateway {
                if !endpoint.remember_password {
                    login.password.clear();
                }
                if !endpoint.remember_second {
                    login.second.clear();
                }
                return Ok(login);
            }
        }
    }
    Ok(SavedLogin {
        gateway: endpoint.gateway.clone(),
        ..Default::default()
    })
}

#[tauri::command]
#[specta::specta]
pub fn oc_settings(state: State<'_, Arc<AppState>>) -> AppResult<Vec<OcSettings>> {
    load(&state.db)
}

#[derive(Clone, Serialize, specta::Type)]
pub struct OcStatus {
    #[serde(skip)]
    managed_pid: Option<u32>,
    #[serde(skip)]
    transport_peer: Option<std::net::SocketAddr>,
    #[serde(skip)]
    session_id: Uuid,
    endpoint_id: Option<String>,
    pub(crate) phase: ConnectionPhase,
    message: Option<String>,
}

impl Default for OcStatus {
    fn default() -> Self {
        Self {
            managed_pid: None,
            transport_peer: None,
            session_id: Uuid::nil(),
            endpoint_id: None,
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

#[derive(Clone, Serialize, specta::Type)]
pub struct OcPrompt {
    second_required: bool,
    request_id: String,
    name: String,
    gateway: OcGateway,
    password: bool,
    second: bool,
    admin: bool,
}

type Reply = Option<(String, String)>;
#[derive(Clone, Copy)]
pub enum PromptHost {
    Main,
    Tray,
}

struct Pending {
    window_label: String,
    prompt: OcPrompt,
    reply: oneshot::Sender<Reply>,
}

pub struct OpenConnect {
    session: Mutex<Session>,
    operation: Mutex<()>,
    pending: RwLock<Option<Pending>>,
    status: watch::Sender<OcStatus>,
}

impl Default for OpenConnect {
    fn default() -> Self {
        Self {
            session: Mutex::default(),
            operation: Mutex::default(),
            pending: RwLock::default(),
            status: watch::channel(OcStatus::default()).0,
        }
    }
}

impl OpenConnect {
    #[cfg(not(standard_edition))]
    pub(crate) fn subscribe(&self) -> watch::Receiver<OcStatus> {
        self.status.subscribe()
    }

    /// A profile disconnect targets the session it joined, even if the same
    /// endpoint has since been reconnected manually.
    pub async fn stop(&self, app: &AppHandle, linked: Option<Uuid>) -> AppResult<()> {
        self.stop_matching(linked, || {
            let _ = app.emit("openconnect-changed", ());
        })
        .await
    }

    async fn stop_matching(&self, linked: Option<Uuid>, notify: impl FnOnce()) -> AppResult<()> {
        if linked.is_none() {
            self.pending.write().take();
        }
        let mut session = self.session.lock().await;
        if linked.is_some_and(|id| id != self.status.borrow().session_id) {
            return Ok(());
        }
        if let Some(worker) = &session.worker {
            if !worker.is_finished() {
                self.status.send_modify(|s| {
                    if s.phase.is_active() {
                        s.phase = ConnectionPhase::Stopping;
                    }
                });
                notify();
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
    runtime.status.borrow().clone()
}

#[tauri::command]
#[specta::specta]
pub async fn oc_disconnect(app: AppHandle, runtime: State<'_, OpenConnect>) -> AppResult<()> {
    if let Some(id) = runtime.status.borrow().endpoint_id.as_ref() {
        let _ = app.emit("vpn:manual-disconnect", id);
    }
    runtime.stop(&app, None).await
}

fn bundled_executable() -> Option<PathBuf> {
    let dir = crate::sshuttle::resolver::bundled_bin_dir()?;
    Some(if cfg!(windows) {
        dir.join("openconnect/openconnect.exe")
    } else {
        dir.join("openconnect")
    })
}

pub(super) fn executable() -> AppResult<PathBuf> {
    if let Some(path) = bundled_executable() {
        if path.is_file() {
            return Ok(path);
        }
        return Err(AppError::Other(
            "The bundled OpenConnect runtime is missing. Reinstall OC sshuttle UI.".into(),
        ));
    }
    // Never use PATH or the working directory to select a privileged executable.
    [
        "/usr/sbin/openconnect",
        "/usr/bin/openconnect",
        "/opt/homebrew/bin/openconnect",
        "/usr/local/bin/openconnect",
        "/usr/local/sbin/openconnect",
        "/opt/local/sbin/openconnect",
        "/opt/local/bin/openconnect",
    ]
    .into_iter()
    .map(PathBuf::from)
    .find(|p| p.is_file())
    .ok_or_else(|| AppError::Other("Install OpenConnect and vpnc-script.".into()))
}

#[tauri::command]
#[specta::specta]
pub async fn oc_runtime() -> String {
    let Ok(path) = executable() else {
        return "Not installed".into();
    };
    let source = if bundled_executable().as_ref() == Some(&path) {
        "bundled"
    } else {
        "system"
    };
    let mut cmd = Command::new(&path);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    let probe = cmd
        .arg("--version")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output();
    if let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(3), probe).await {
        let stdout = String::from_utf8_lossy(&out.stdout);
        if let Some(v) = stdout
            .lines()
            .find_map(|line| line.strip_prefix("OpenConnect version "))
        {
            if out.status.success() && !v.trim().is_empty() {
                return format!("{} ({source})", v.trim());
            }
        }
    }
    format!("Version unavailable ({source})")
}

async fn launch(
    gateway: &OcGateway,
    password: &str,
    second: &str,
) -> AppResult<(Child, ChildStdin)> {
    #[cfg(unix)]
    let mut cmd = {
        let path = executable()?;
        let mut cmd = Command::new("/usr/bin/sudo");
        cmd.args(["-n", "--", "/bin/sh", "-c", SUPERVISOR, "oc-session"])
            .arg(&path);
        if bundled_executable().as_ref() == Some(&path) {
            // OpenConnect invokes this option through /bin/sh.
            let script = path.with_file_name("vpnc-script");
            cmd.arg("--script")
                .arg(shell_escape::unix::escape(script.to_string_lossy()).as_ref());
        }
        cmd
    };
    #[cfg(windows)]
    let mut cmd = {
        let dir = crate::sshuttle::resolver::bundled_bin_dir()
            .ok_or_else(|| AppError::Other("Missing Windows runtime.".into()))?;
        let mut cmd = Command::new(dir.join("python.exe"));
        cmd.creation_flags(0x08000000)
            .arg("-IB")
            .arg(dir.join("openconnect_session.py"));
        cmd
    };
    cmd.args([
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
        .stdout(Stdio::piped())
        .spawn()?;
    let mut input = child.stdin.take().expect("piped stdin");
    for line in [password, second] {
        input.write_all(line.as_bytes()).await?;
        input.write_all(b"\n").await?;
    }
    Ok((child, input))
}

async fn monitor(app: AppHandle, mut child: Child, status: watch::Sender<OcStatus>) {
    let mut pid_line = String::new();
    if BufReader::new(child.stdout.take().expect("piped supervisor PID"))
        .read_line(&mut pid_line)
        .await
        .is_ok()
    {
        if let Ok(pid) = pid_line.trim().parse::<u32>() {
            status.send_modify(|s| s.managed_pid = Some(pid));
            vpn_log(
                &app,
                LogLevel::Info,
                &format!("Started VPN process (PID {pid})."),
            );
        }
    }
    let mut lines = BufReader::new(child.stderr.take().expect("piped stderr")).split(b'\n');
    let mut failure = None;
    while let Ok(Some(bytes)) = lines.next_segment().await {
        let line = String::from_utf8_lossy(&bytes);
        let line = line.trim();
        if let Some(peer) = line
            .strip_prefix("Connected to ")
            .and_then(|s| s.parse().ok())
        {
            status.send_modify(|s| s.transport_peer = Some(peer));
        }
        if line.starts_with("Configured as ") && line.contains(", with SSL") {
            status.send_modify(|s| {
                if s.phase == ConnectionPhase::Connecting {
                    s.phase = ConnectionPhase::Connected;
                }
            });
            let _ = app.emit("openconnect-changed", ());
        }
        if let Some((level, message)) = diagnostics::classify(line) {
            vpn_log(&app, level, message);
            if level == LogLevel::Error && failure.is_none() {
                failure = Some(message);
            }
        }
    }
    let result = child.wait().await;
    status.send_modify(|s| {
        s.managed_pid = None;
        if s.phase == ConnectionPhase::Stopping || result.as_ref().is_ok_and(|r| r.success()) {
            s.phase = ConnectionPhase::Disconnected;
            vpn_log(&app, LogLevel::Info, "VPN process disconnected.");
        } else {
            s.phase = ConnectionPhase::Failed;
            let reason = failure.unwrap_or("OpenConnect exited before completing the VPN session.");
            let message = match result {
                Ok(exit) => format!("{reason} ({exit})"),
                Err(_) => format!("{reason} Could not read the process exit status."),
            };
            vpn_log(&app, LogLevel::Error, &message);
            s.message = Some(message);
        }
    });
    let _ = app.emit("openconnect-changed", ());
}

fn vpn_log(app: &AppHandle, level: LogLevel, message: &str) {
    app.state::<Arc<AppState>>()
        .sshuttle
        .record_log(level, format!("[OpenConnect] {message}"));
}

fn validate_passwords(password: &str, second: &str) -> AppResult<()> {
    for value in [password, second] {
        if value.contains(['\n', '\r', '\0']) || value.len() > 1023 {
            return Err(AppError::Invalid(
                "Passwords must fit on one line (maximum 1023 bytes).".into(),
            ));
        }
    }
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn oc_save(
    mut settings: OcSettings,
    password: String,
    second: String,
    state: State<'_, Arc<AppState>>,
    runtime: State<'_, OpenConnect>,
) -> AppResult<OcSettings> {
    let _guard = runtime
        .operation
        .try_lock()
        .map_err(|_| AppError::Invalid("A VPN connection is in progress.".into()))?;
    settings.gateway = settings.gateway.validate()?;
    settings.name = settings.name.trim().to_owned();
    if settings.name.is_empty() {
        return Err(AppError::Invalid("Enter an endpoint name.".into()));
    }
    if settings.require_second == Some(false) {
        settings.remember_second = false;
    }
    validate_passwords(&password, &second)?;
    let mut all = load(&state.db)?;
    let mut login = SavedLogin {
        gateway: settings.gateway.clone(),
        ..Default::default()
    };
    let mut had_secret = false;
    if settings.id.is_empty() {
        settings.id = Uuid::new_v4().to_string();
    } else {
        runtime.require_editable(&settings.id)?;
        let old = lookup(&all, &settings.id)?;
        had_secret = old.remember_password || old.remember_second;
        if old.gateway == settings.gateway
            && (settings.remember_password || settings.remember_second)
        {
            login = credentials(&state, old)?;
        }
    }
    if !password.is_empty() {
        login.password = password;
    }
    if !second.is_empty() {
        login.second = second;
    }
    if !settings.remember_password {
        login.password.clear();
    }
    if !settings.remember_second {
        login.second.clear();
    }
    if (settings.remember_password && login.password.is_empty())
        || (settings.remember_second && login.second.is_empty())
    {
        return Err(AppError::Invalid(
            "Enter each password you want to remember.".into(),
        ));
    }
    if settings.remember_password || settings.remember_second {
        state
            .secrets
            .set(&settings.secret_key(), &serde_json::to_string(&login)?)?;
    } else if had_secret {
        state.secrets.delete(&settings.secret_key())?;
    }
    if let Some(entry) = all.iter_mut().find(|e| e.id == settings.id) {
        *entry = settings.clone();
    } else {
        all.push(settings.clone());
    }
    SettingsRepo::new(&state.db).set_raw(SETTINGS, &serde_json::to_string(&all)?)?;
    Ok(settings)
}

impl OpenConnect {
    fn require_editable(&self, id: &str) -> AppResult<()> {
        let s = self.status.borrow();
        if s.endpoint_id.as_deref() == Some(id)
            && (s.phase.is_active() || s.phase == ConnectionPhase::Stopping)
        {
            return Err(AppError::Invalid(
                "Disconnect this VPN endpoint first.".into(),
            ));
        }
        Ok(())
    }
}

#[tauri::command]
#[specta::specta]
pub async fn oc_delete(
    id: String,
    state: State<'_, Arc<AppState>>,
    runtime: State<'_, OpenConnect>,
) -> AppResult<()> {
    let _guard = runtime
        .operation
        .try_lock()
        .map_err(|_| AppError::Invalid("A VPN connection is in progress.".into()))?;
    runtime.require_editable(&id)?;
    let mut all = load(&state.db)?;
    let endpoint = lookup(&all, &id)?;
    if let Some(profile) = ProfileRepo::new(&state.db)
        .list()?
        .iter()
        .find(|p| p.config.vpn_endpoint_id.as_ref() == Some(&id))
    {
        return Err(AppError::Invalid(format!(
            "Unlink this endpoint from profile “{}” first.",
            profile.name
        )));
    }
    if endpoint.remember_password || endpoint.remember_second {
        state.secrets.delete(&endpoint.secret_key())?;
    }
    all.retain(|e| e.id != id);
    SettingsRepo::new(&state.db).set_raw(SETTINGS, &serde_json::to_string(&all)?)
}

#[tauri::command]
#[specta::specta]
pub fn oc_pending(window: WebviewWindow, runtime: State<'_, OpenConnect>) -> Option<OcPrompt> {
    runtime
        .pending
        .read()
        .as_ref()
        .filter(|p| p.window_label == window.label())
        .map(|p| p.prompt.clone())
}

#[tauri::command]
#[specta::specta]
pub fn oc_reply(
    window: WebviewWindow,
    id: String,
    cancelled: bool,
    password: String,
    second: String,
    runtime: State<'_, OpenConnect>,
) -> AppResult<()> {
    let mut pending = runtime.pending.write();
    if pending
        .as_ref()
        .is_some_and(|p| p.prompt.request_id == id && p.window_label == window.label())
    {
        let p = pending.take().unwrap();
        let _ = p.reply.send((!cancelled).then_some((password, second)));
    }
    Ok(())
}

fn open_tray_login(app: &AppHandle, label: &str) -> AppResult<()> {
    let window = WebviewWindowBuilder::new(app, label, WebviewUrl::App("index.html".into()))
        .title("OC sshuttle UI · VPN login")
        .inner_size(460.0, 440.0)
        .center()
        .visible(false)
        .resizable(false)
        .skip_taskbar(true)
        .build()?;
    let handle = app.clone();
    let owner = label.to_owned();
    window.on_window_event(move |event| {
        if matches!(event, WindowEvent::Destroyed) {
            let runtime = handle.state::<OpenConnect>();
            let mut pending = runtime.pending.write();
            if pending.as_ref().is_some_and(|p| p.window_label == owner) {
                pending.take();
            }
        }
    });
    window.show()?;
    window.set_focus()?;
    Ok(())
}

async fn ask(
    app: &AppHandle,
    runtime: &OpenConnect,
    prompt: OcPrompt,
    host: PromptHost,
) -> AppResult<(String, String)> {
    let label = match host {
        PromptHost::Main => "main".to_owned(),
        PromptHost::Tray => format!("vpn-login-{}", prompt.request_id),
    };
    let (send, receive) = oneshot::channel();
    *runtime.pending.write() = Some(Pending {
        window_label: label.clone(),
        prompt,
        reply: send,
    });
    let opened = match host {
        PromptHost::Main => crate::system::window_guard::show(app),
        PromptHost::Tray => open_tray_login(app, &label),
    };
    let result = match opened {
        Ok(()) => {
            let _ = app.emit_to(label.as_str(), "openconnect-prompt", ());
            match tokio::time::timeout(Duration::from_secs(300), receive).await {
                Ok(Ok(Some(values))) => Ok(values),
                Err(_) => Err(AppError::Invalid("VPN login timed out.".into())),
                _ => Err(AppError::Invalid("VPN login cancelled.".into())),
            }
        }
        Err(error) => Err(error),
    };
    runtime.pending.write().take();
    match host {
        PromptHost::Main => {
            let _ = app.emit_to("main", "openconnect-prompt", ());
        }
        PromptHost::Tray => {
            if let Some(window) = app.get_webview_window(&label) {
                let _ = window.destroy();
            }
        }
    }
    result
}

#[derive(Debug)]
pub struct ConnectedVpn {
    pub session_id: Uuid,
    pub transport_peer: Option<std::net::SocketAddr>,
}

impl OcStatus {
    fn connected_vpn(&self) -> ConnectedVpn {
        ConnectedVpn {
            session_id: self.session_id,
            transport_peer: self.transport_peer,
        }
    }
}

async fn wait_ready(mut rx: watch::Receiver<OcStatus>, id: &str) -> AppResult<ConnectedVpn> {
    let final_state = rx
        .wait_for(|s| {
            s.endpoint_id.as_deref() != Some(id) || s.phase != ConnectionPhase::Connecting
        })
        .await
        .map_err(|_| AppError::Other("VPN session ended.".into()))?;
    if final_state.endpoint_id.as_deref() == Some(id)
        && final_state.phase == ConnectionPhase::Connected
    {
        Ok(final_state.connected_vpn())
    } else {
        Err(AppError::Other(final_state.message.clone().unwrap_or_else(
            || "VPN connection was interrupted.".into(),
        )))
    }
}

pub async fn ensure_connected(
    app: &AppHandle,
    id: &str,
    ssh_sudo: bool,
    host: PromptHost,
) -> AppResult<ConnectedVpn> {
    let runtime = app.state::<OpenConnect>();
    if cfg!(standard_edition) {
        return Err(AppError::Invalid(
            "This profile requires OC sshuttle UI to connect its VPN.".into(),
        ));
    }
    let observed = runtime.status.subscribe();
    let joining = {
        let s = observed.borrow();
        s.phase == ConnectionPhase::Connecting && s.endpoint_id.as_deref() == Some(id)
    };
    if joining {
        // The original launch owns its timeout and cancellation. Share the result.
        return wait_ready(observed, id).await;
    }
    let _guard = runtime
        .operation
        .try_lock()
        .map_err(|_| AppError::Invalid("A VPN connection is already in progress.".into()))?;
    let status = runtime.status.borrow().clone();
    if status.phase == ConnectionPhase::Connected && status.endpoint_id.as_deref() == Some(id) {
        if ssh_sudo && !super::sudo::sudo_cached().await {
            let state = app.state::<Arc<AppState>>();
            let endpoints = load(&state.db)?;
            let endpoint = lookup(&endpoints, id)?;
            ask(app, &runtime, endpoint.prompt(false, false, true), host).await?;
        }
        let current = runtime.status.borrow();
        if current.phase == ConnectionPhase::Connected && current.endpoint_id.as_deref() == Some(id)
        {
            return Ok(current.connected_vpn());
        }
        return Err(AppError::Other(
            "The VPN disconnected before SSH could start.".into(),
        ));
    }
    if status.phase.is_active() || status.phase == ConnectionPhase::Stopping {
        return Err(AppError::Invalid(
            "Disconnect the active VPN endpoint before connecting to another.".into(),
        ));
    }
    vpn_log(app, LogLevel::Info, "Preparing VPN connection.");
    executable()
        .inspect_err(|_| vpn_log(app, LogLevel::Error, "OpenConnect executable unavailable."))?;
    let state = app.state::<Arc<AppState>>();
    let all = load(&state.db)?;
    let endpoint = lookup(&all, id)?;
    let mut login = credentials(&state, endpoint)?;
    let retry =
        status.endpoint_id.as_deref() == Some(id) && status.phase == ConnectionPhase::Failed;
    let password = login.password.is_empty() || retry;
    let second = endpoint.require_second != Some(false) && (login.second.is_empty() || retry);
    let admin = cfg!(unix) && !super::sudo::sudo_cached().await;
    if password || second || admin {
        vpn_log(
            app,
            LogLevel::Info,
            "Waiting for VPN login or administrator approval.",
        );
        let answer = ask(
            app,
            &runtime,
            endpoint.prompt(password, second, admin),
            host,
        )
        .await?;
        if password {
            login.password = answer.0;
        }
        if second {
            login.second = answer.1;
        }
    }
    validate_passwords(&login.password, &login.second)?;
    if login.password.is_empty()
        || (endpoint.require_second == Some(true) && login.second.is_empty())
    {
        return Err(AppError::Invalid(
            "Enter the credentials required by this VPN endpoint.".into(),
        ));
    }
    let rx = runtime.status.subscribe();
    {
        let mut session = runtime.session.lock().await;
        let (child, input) = launch(&endpoint.gateway, &login.password, &login.second)
            .await
            .inspect_err(|_| {
                vpn_log(
                    app,
                    LogLevel::Error,
                    "Could not start the VPN supervisor or send its login input.",
                );
            })?;
        runtime.status.send_replace(OcStatus {
            managed_pid: None,
            transport_peer: None,
            session_id: Uuid::new_v4(),
            endpoint_id: Some(id.to_owned()),
            phase: ConnectionPhase::Connecting,
            message: None,
        });
        session.control = Some(input);
        session.worker = Some(tokio::spawn(monitor(
            app.clone(),
            child,
            runtime.status.clone(),
        )));
        let _ = app.emit("openconnect-changed", ());
    }
    match tokio::time::timeout(Duration::from_secs(120), wait_ready(rx, id)).await {
        Ok(result) => result,
        Err(_) => {
            vpn_log(app, LogLevel::Error, "VPN connection timed out.");
            runtime.stop(app, None).await?;
            Err(AppError::Other("VPN connection timed out.".into()))
        }
    }
}

#[tauri::command]
#[specta::specta]
pub async fn oc_connect(app: AppHandle, id: String) -> AppResult<()> {
    ensure_connected(&app, &id, false, PromptHost::Main)
        .await
        .map(|_| ())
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

    #[test]
    fn legacy_gateway_keeps_its_identity_and_keychain_on_upgrade() -> AppResult<()> {
        let db = Database::open(":memory:")?;
        SettingsRepo::new(&db).set_raw(SETTINGS, r#"{"gateway":{"endpoint":"https://vpn.test/","username":"user","group":"work"},"remember_password":true,"remember_second":false}"#)?;
        let mut endpoints = load(&db)?;
        assert_eq!(endpoints[0].secret_key(), SECRET);
        assert!(endpoints[0].remember_password);
        assert_eq!(endpoints[0].require_second, None);
        let mut other = endpoints[0].clone();
        other.id = Uuid::new_v4().to_string();
        other.name = "Other".into();
        assert_ne!(other.secret_key(), SECRET);
        endpoints.push(other);
        SettingsRepo::new(&db).set_raw(SETTINGS, &serde_json::to_string(&endpoints)?)?;
        let restored = load(&db)?;
        assert!(restored == endpoints);
        Ok(())
    }

    #[tokio::test]
    async fn linked_profile_waits_for_the_selected_vpn() {
        let status = OcStatus {
            endpoint_id: Some("campus".into()),
            phase: ConnectionPhase::Connecting,
            ..Default::default()
        };
        let (tx, rx) = watch::channel(status);
        let waiting = wait_ready(rx, "campus");
        tokio::pin!(waiting);
        assert!(
            tokio::time::timeout(Duration::from_millis(10), &mut waiting)
                .await
                .is_err()
        );
        assert!(wait_ready(tx.subscribe(), "other").await.is_err());
        tx.send_modify(|s| {
            s.phase = ConnectionPhase::Connected;
            s.transport_peer = Some("192.0.2.1:443".parse().unwrap());
        });
        assert_eq!(
            waiting.await.unwrap().transport_peer,
            Some("192.0.2.1:443".parse().unwrap())
        );
        for phase in [
            ConnectionPhase::Failed,
            ConnectionPhase::Stopping,
            ConnectionPhase::Disconnected,
        ] {
            tx.send_modify(|s| s.phase = phase);
            assert!(wait_ready(tx.subscribe(), "campus").await.is_err());
        }
    }

    #[tokio::test]
    async fn linked_disconnect_only_stops_the_original_session() {
        let runtime = OpenConnect::default();
        let session_id = Uuid::new_v4();
        runtime.status.send_replace(OcStatus {
            session_id,
            endpoint_id: Some("campus".into()),
            phase: ConnectionPhase::Connected,
            ..Default::default()
        });
        let (stop, stopped) = oneshot::channel::<()>();
        runtime.session.lock().await.worker = Some(tokio::spawn(async move {
            stopped.await.unwrap();
        }));

        runtime
            .stop_matching(Some(Uuid::new_v4()), || panic!("stopped replacement VPN"))
            .await
            .unwrap();
        assert_eq!(runtime.status.borrow().phase, ConnectionPhase::Connected);
        assert!(runtime.session.lock().await.worker.is_some());

        let linked = wait_ready(runtime.status.subscribe(), "campus")
            .await
            .unwrap();
        runtime
            .stop_matching(Some(linked.session_id), || stop.send(()).unwrap())
            .await
            .unwrap();
        assert_eq!(runtime.status.borrow().phase, ConnectionPhase::Stopping);
        assert!(runtime.session.lock().await.worker.is_none());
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
               echo "$$" >&2
               while :; do sleep 0.1; done"#,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut pipe = child.stdin.take().unwrap();
        pipe.write_all(b" pa$\\ss \n012345\n").await.unwrap();
        let mut logs = BufReader::new(child.stderr.take().unwrap()).lines();
        let deadline = Duration::from_secs(5);
        let mut pid_output = BufReader::new(child.stdout.take().unwrap()).lines();
        let reported = tokio::time::timeout(deadline, pid_output.next_line())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(reported.parse::<u32>().unwrap() > 0);
        // The helper reports the actual VPN child, not sudo or the watcher.
        assert_eq!(
            tokio::time::timeout(deadline, logs.next_line())
                .await
                .unwrap()
                .unwrap()
                .as_deref(),
            Some(reported.as_str())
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
