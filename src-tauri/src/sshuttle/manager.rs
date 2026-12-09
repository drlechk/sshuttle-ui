use std::collections::VecDeque;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use parking_lot::RwLock;
use serde::Serialize;
use tauri::{AppHandle, Manager};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{watch, Mutex};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::error::{AppError, AppResult};

use super::command::{SpawnContext, SshAuth, SshuttleConfig};
use super::discovery::NetworkServices;
use super::event::{ConnectionPhase, LogLevel, RuntimeEvent};
use tauri_specta::Event as _;

/// Lightweight, async check: are sudo's cached credentials valid right now?
async fn sudo_creds_cached() -> bool {
    let status = tokio::process::Command::new("sudo")
        .args(["-n", "-v"])
        .env("PATH", super::resolver::extended_path())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await;
    matches!(status, Ok(s) if s.success())
}

/// Ask the same SSH client used by the tunnel to expand Host aliases, ports
/// and Match rules. Only a direct transport can be excluded this way.
pub(crate) async fn effective_ssh_settings(config: &SshuttleConfig) -> Option<String> {
    let binary = super::resolver::find_in_known_dirs("ssh")?;
    let mut cmd = Command::new(binary);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    cmd.arg("-G");
    if let Some(port) = config.port {
        cmd.arg("-p").arg(port.to_string());
    }
    if !config.username.trim().is_empty() {
        cmd.arg("-l").arg(config.username.trim());
    }
    cmd.args(config.ssh_options())
        .arg("--")
        .arg(config.host.trim())
        .env("PATH", super::resolver::extended_path())
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(3), cmd.output())
        .await
        .ok()?
        .ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8(out.stdout).ok()
}

fn direct_transport(settings: &str) -> Option<String> {
    let mut hostname = None;
    let mut port = None;
    for line in settings.lines() {
        let Some((key, value)) = line.split_once(' ') else {
            continue;
        };
        match key {
            "proxycommand" | "proxyjump" if !value.eq_ignore_ascii_case("none") => return None,
            "hostname" => hostname = Some(value),
            "port" => port = value.parse::<u16>().ok().filter(|p| *p > 0),
            _ => {}
        }
    }
    let host = hostname?.trim_start_matches('[').trim_end_matches(']');
    let port = port?;
    if let Ok(ip) = host.parse::<std::net::Ipv6Addr>() {
        return Some(format!("[{ip}]:{port}"));
    }
    if host.is_empty()
        || host.starts_with('-')
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    {
        return None;
    }
    Some(format!("{host}:{port}"))
}

const MAX_LOG_BUFFER: usize = 5_000;

/// Information about the active connection (or last attempted one).
#[derive(Debug, Clone, Serialize, specta::Type)]
pub struct ConnectionState {
    pub phase: ConnectionPhase,
    pub profile_id: Option<String>,
    pub profile_name: Option<String>,
    pub command_preview: Option<String>,
    pub started_at: Option<chrono::DateTime<Utc>>,
    pub message: Option<String>,
    pub history_id: Option<i64>,
}

impl Default for ConnectionState {
    fn default() -> Self {
        Self {
            phase: ConnectionPhase::Idle,
            profile_id: None,
            profile_name: None,
            command_preview: None,
            started_at: None,
            message: None,
            history_id: None,
        }
    }
}

/// Thread-safe handle controlling a running sshuttle process and ferrying
/// events to the Tauri event bus.
#[derive(Clone)]
pub struct SshuttleManager {
    state: Arc<RwLock<ConnectionState>>,
    inner: Arc<Mutex<Option<RunningProcess>>>,
    launch_guard: Arc<Mutex<()>>,
    log_buffer: Arc<RwLock<VecDeque<LogLine>>>,
    app: AppHandle,
}

pub struct LaunchOptions {
    pub prompt_host: crate::commands::openconnect::PromptHost,
    pub sudo: bool,
    pub interactive: bool,
}

struct RunningProcess {
    child: Child,
    #[cfg(target_os = "macos")]
    _key_agent: Option<crate::ssh::passphrase::SessionAgent>,
    discovery: Option<Arc<RwLock<NetworkServices>>>,
    linked_vpn: Option<uuid::Uuid>,
    disconnect_vpn_on_stop: bool,
    cancel: CancellationToken,
    _readers: Vec<JoinHandle<()>>,
    /// Whether this session was launched via `sudo`. Drives whether
    /// `stop()` needs to elevate when killing the privileged child.
    #[cfg(unix)]
    sudo: bool,
    /// PID(s) of the actual sshuttle process(es) we observed in the
    /// host process table shortly after spawn — captured so `stop()`
    /// can target them directly instead of relying on signal
    /// propagation through `sudo`. Empty until the post-spawn scan
    /// completes (~500ms after start).
    #[cfg(unix)]
    tracked_pids: Arc<RwLock<Vec<u32>>>,
    /// `connection_history` row id for the current session, populated
    /// from `start()`. Used to call `record_end` when the session ends.
    history_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize, specta::Type)]
pub struct LogLine {
    pub level: LogLevel,
    pub line: String,
    pub timestamp: chrono::DateTime<Utc>,
}

impl SshuttleManager {
    pub fn new(app: AppHandle) -> Self {
        Self {
            state: Arc::new(RwLock::new(ConnectionState::default())),
            inner: Arc::new(Mutex::new(None)),
            launch_guard: Arc::default(),
            log_buffer: Arc::new(RwLock::new(VecDeque::with_capacity(MAX_LOG_BUFFER))),
            app,
        }
    }

    pub fn state(&self) -> ConnectionState {
        self.state.read().clone()
    }

    pub fn logs(&self, limit: usize) -> Vec<LogLine> {
        let buf = self.log_buffer.read();
        let limit = limit.min(buf.len());
        buf.iter().rev().take(limit).rev().cloned().collect()
    }

    pub fn clear_logs(&self) {
        self.log_buffer.write().clear();
    }

    pub fn is_running(&self) -> bool {
        self.state.read().phase.is_active()
    }

    /// Start sshuttle with the given configuration. Fails if a tunnel is
    /// already running.
    ///
    /// `saved_password` is consumed (and zeroed-out from the caller's reach
    /// once moved into the child env) when `config.auth == Password`.
    /// `history_id`, when supplied by the caller, is the
    /// `connection_history` row id; the manager uses it to call
    /// `record_end` when the session terminates so the row gets a real
    /// `ended_at` and status instead of being orphaned.
    pub async fn start(
        &self,
        config: &SshuttleConfig,
        profile_id: Option<&str>,
        profile_name: Option<&str>,
        launch: LaunchOptions,
        saved_password: Option<String>,
        history_id: Option<i64>,
    ) -> AppResult<ConnectionState> {
        let _launch = self
            .launch_guard
            .try_lock()
            .map_err(|_| AppError::AlreadyRunning)?;
        let phase = self.state.read().phase;
        if phase.is_active() || phase == ConnectionPhase::Stopping {
            return Err(AppError::AlreadyRunning);
        }
        config.validate()?;

        let bin = super::resolver::find_sshuttle().ok_or(AppError::SshuttleMissing)?;

        // Resolve sshpass when the profile uses password auth.
        let sshpass_bin = if !cfg!(windows) && matches!(config.auth, SshAuth::Password) {
            let p = super::resolver::find_in_known_dirs("sshpass").ok_or_else(|| {
                AppError::Invalid(
                    "sshpass not found. Install it for non-interactive password auth: \
                     `brew install hudochenkov/sshpass/sshpass` (macOS) or \
                     `apt install sshpass` (Debian/Ubuntu). Alternatively, switch the \
                     profile to SSH key or agent auth."
                        .into(),
                )
            })?;
            Some(p)
        } else {
            None
        };

        if matches!(config.auth, SshAuth::Password) && saved_password.is_none() {
            return Err(AppError::Invalid(
                "no saved password for this profile. Save one from the profile editor \
                 (it's stored in the OS keychain) before connecting."
                    .into(),
            ));
        }

        let mut config = std::borrow::Cow::Borrowed(config);
        #[cfg(target_os = "macos")]
        let key_agent = crate::ssh::passphrase::prepare(&config, launch.interactive).await?;

        let linked_vpn = if let Some(id) = &config.vpn_endpoint_id {
            let ssh_sudo = launch.sudo && cfg!(target_os = "linux");
            let vpn = crate::commands::openconnect::ensure_connected(
                &self.app,
                id,
                ssh_sudo,
                launch.prompt_host,
            )
            .await?;
            if let Some(peer) = vpn.transport_peer {
                // Keep the outer VPN transport reachable when sshuttle captures its subnet.
                let exclusion = peer.to_string();
                if !config.exclude_subnets.contains(&exclusion) {
                    config.to_mut().exclude_subnets.push(exclusion);
                }
            }
            Some(vpn.session_id)
        } else {
            None
        };

        // Upstream otherwise exempts the entire SSH host, including its web services.
        // Keep this derived rule out of stored profiles and exports.
        if let Some(rule) = effective_ssh_settings(&config)
            .await
            .as_deref()
            .and_then(direct_transport)
        {
            if !config.exclude_subnets.contains(&rule) {
                config.to_mut().exclude_subnets.push(rule);
            }
        }

        #[cfg(target_os = "macos")]
        if let Some(agent) = &key_agent {
            agent.configure(config.to_mut());
        }

        let ctx = SpawnContext {
            sshpass_bin: sshpass_bin.clone(),
        };

        let sudo = launch.sudo && cfg!(unix) && !cfg!(target_os = "macos");
        let mut cmd: Command;
        if sudo {
            // Pre-flight: refuse to spawn unless sudo creds are cached.
            // Without this, sudo would prompt on a tty we don't have, and
            // sshuttle would die later with the cryptic
            // "fw: fatal: You must have root privileges" message.
            if !sudo_creds_cached().await {
                return Err(AppError::Invalid(
                    "sudo password not cached. Authenticate from the dialog before connecting."
                        .into(),
                ));
            }

            let sudo_path = super::resolver::find_in_known_dirs("sudo")
                .unwrap_or_else(|| std::path::PathBuf::from("sudo"));
            cmd = Command::new(sudo_path);
            // -E preserves SSHPASS and PATH across the privilege boundary;
            // -n makes sudo bail loudly instead of waiting on a phantom tty
            // if the cache somehow expired between the check above and now.
            cmd.arg("-E").arg("-n").arg(&bin);
        } else {
            cmd = Command::new(&bin);
        }
        let bundled_mac = cfg!(target_os = "macos") && super::resolver::bundled_bin_dir().is_some();
        if bundled_mac {
            cmd.env(
                "SSHUTTLE_UI_BONJOUR",
                if config.bonjour { "1" } else { "0" },
            );
            cmd.env("SSHUTTLE_UI_FIREWALL_HELPER", std::env::current_exe()?);
            cmd.env_remove("SSHUTTLE_UI_FIREWALL_INTERACTIVE");
            if launch.interactive {
                cmd.env("SSHUTTLE_UI_FIREWALL_INTERACTIVE", "1");
            }
        }
        #[cfg(windows)]
        {
            cmd.creation_flags(0x08000000) // CREATE_NO_WINDOW
                .env(
                    "SSHUTTLE_UI_INTERACTIVE",
                    if launch.interactive { "1" } else { "0" },
                )
                .env("SSH_ASKPASS", std::env::current_exe()?)
                .env("SSH_ASKPASS_REQUIRE", "force")
                .env("SSHUTTLE_UI_SSH_ASKPASS", "1")
                .env_remove("SSHPASS")
                .env_remove("SSHUTTLE_ARGS");
        }
        cmd.args(super::resolver::engine_prefix())
            .args(config.build_args_with(&ctx))
            // Augment PATH so sshuttle's own child invocations (ssh, python3,
            // sshpass) resolve correctly even when the .app inherits a bare
            // PATH from the macOS Finder / Dock.
            .env("PATH", super::resolver::extended_path())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .stdin(Stdio::null())
            .kill_on_drop(true);

        #[cfg(windows)]
        cmd.stdin(Stdio::piped())
            .env("SSHUTTLE_UI_WATCH_STDIN", "1");

        // Pass the password via env so it never appears in argv or in any
        // log line. `sshpass -e` reads exactly this var.
        if let Some(pwd) = saved_password {
            cmd.env("SSHPASS", pwd);
        }

        // Snapshot existing sshuttle PIDs so we can pick out the new
        // ones we just spawned (and target them on stop()).
        #[cfg(unix)]
        let pre_spawn_pids = sudo.then(|| {
            super::process_scanner::scan_sshuttle_processes()
                .unwrap_or_default()
                .into_iter()
                .map(|p| p.pid)
                .collect::<Vec<_>>()
        });

        // Mark the new state before spawning so the UI updates immediately.
        let started_at = Utc::now();
        {
            let mut s = self.state.write();
            *s = ConnectionState {
                phase: ConnectionPhase::Starting,
                profile_id: profile_id.map(str::to_string),
                profile_name: profile_name.map(str::to_string),
                command_preview: Some(config.preview_command(sudo)),
                started_at: Some(started_at),
                message: None,
                history_id,
            };
        }

        // Persist the active session BEFORE spawning. If we crash
        // between this point and the next start() call, boot recovery
        // can reconcile against the orphan scanner.
        if let Err(e) =
            self.persist_active_session(profile_id, profile_name, started_at, sudo, history_id)
        {
            tracing::warn!("active session persistence failed: {e}");
        }

        self.emit_phase("Starting sshuttle…");

        let mut child = cmd.spawn().map_err(|e| {
            self.set_phase(ConnectionPhase::Failed, Some(format!("spawn failed: {e}")));
            // Roll back the persisted session — we never actually started.
            let _ = self.clear_active_session();
            AppError::Io(e)
        })?;

        let stdout = child.stdout.take().expect("piped stdout");
        let stderr = child.stderr.take().expect("piped stderr");
        let cancel = CancellationToken::new();
        self.set_phase(ConnectionPhase::Connecting, None);

        let (failure_reason, failure_reasons) = watch::channel(None);
        let stdout_error = failure_reason.clone();
        let discovery = (bundled_mac && config.bonjour)
            .then(|| Arc::new(RwLock::new(NetworkServices::Waiting)));
        let stdout_discovery = discovery.clone();
        let mgr_out = self.clone();
        let cancel_out = cancel.clone();
        let h1 = tokio::spawn(async move {
            let reader = BufReader::new(stdout);
            mgr_out
                .read_lines(reader, false, cancel_out, stdout_error, stdout_discovery)
                .await;
        });

        let mgr_err = self.clone();
        let cancel_err = cancel.clone();
        let h2 = tokio::spawn(async move {
            let reader = BufReader::new(stderr);
            mgr_err
                .read_lines(reader, true, cancel_err, failure_reason, None)
                .await;
        });

        let cancel_watch = cancel.clone();

        #[cfg(unix)]
        let tracked_pids = Arc::new(RwLock::new(Vec::<u32>::new()));
        {
            let mut guard = self.inner.lock().await;
            *guard = Some(RunningProcess {
                child,
                #[cfg(target_os = "macos")]
                _key_agent: key_agent,
                linked_vpn,
                discovery,
                disconnect_vpn_on_stop: config.disconnect_vpn_on_stop,
                cancel,
                _readers: vec![h1, h2],
                #[cfg(unix)]
                sudo,
                #[cfg(unix)]
                tracked_pids: tracked_pids.clone(),
                history_id,
            });
        }

        // Post-spawn PID resolution: once the privileged sshuttle child
        // is alive (sudo finishes auth + execs sshuttle), record its
        // PID(s) so `stop()` can target them directly. We poll for up
        // to ~3s, which is generous since spawn is normally <100ms.
        #[cfg(unix)]
        if let Some(pre_spawn_pids) = pre_spawn_pids {
            let pids_slot = tracked_pids.clone();
            tokio::spawn(async move {
                for _ in 0..30 {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    let new = super::process_scanner::newly_spawned_since(&pre_spawn_pids);
                    if !new.is_empty() {
                        let mut slot = pids_slot.write();
                        *slot = new.into_iter().map(|p| p.pid).collect();
                        return;
                    }
                }
                tracing::warn!(
                    "post-spawn pid resolution timed out; stop() will fall back to scan"
                );
            });
        }

        let mgr_watch = self.clone();
        tokio::spawn(async move {
            mgr_watch.wait_for_exit(cancel_watch, failure_reasons).await;
        });
        Ok(self.state())
    }

    pub async fn stop(&self, keep_vpn: bool) -> AppResult<()> {
        let mut guard = self.inner.lock().await;
        let Some(running) = guard.as_mut() else {
            return Err(AppError::NotRunning);
        };

        self.set_phase(ConnectionPhase::Stopping, Some("Disconnecting…".into()));

        // Snapshot what we need BEFORE giving up the mutex. We can't
        // hold it across the kill chain because `wait_for_exit` may
        // need to re-acquire to clean up after the child exits.
        #[cfg(unix)]
        let used_sudo = running.sudo;
        let linked_vpn = running.linked_vpn.filter(|_| {
            if keep_vpn {
                return false;
            }
            // Respect edits saved while connected. Ad-hoc or deleted profiles
            // use their launch setting. The UUID still targets the original VPN.
            let state = self.app.state::<Arc<crate::state::AppState>>();
            self.state()
                .profile_id
                .and_then(|id| {
                    crate::storage::profiles::ProfileRepo::new(&state.db)
                        .find(&id)
                        .ok()
                        .flatten()
                })
                .map_or(running.disconnect_vpn_on_stop, |profile| {
                    profile.config.disconnect_vpn_on_stop
                })
        });
        let history_id = running.history_id;
        #[cfg(unix)]
        let tracked_pids: Vec<u32> = running.tracked_pids.read().clone();
        running.cancel.cancel();
        // Send SIGKILL to our direct child. When `sudo` was used this
        // is the sudo wrapper, and SIGKILL won't reach the privileged
        // child — the explicit kill chain below handles that case.
        // When `sudo` wasn't used, this *is* sshuttle and we're done.
        #[cfg(unix)]
        if !used_sudo {
            if let Some(pid) = running.child.id() {
                let _ = Command::new("/bin/kill")
                    .arg("-INT")
                    .arg(pid.to_string())
                    .status()
                    .await;
                let _ = tokio::time::timeout(Duration::from_secs(3), running.child.wait()).await;
            }
        }
        #[cfg(windows)]
        {
            drop(running.child.stdin.take());
            let _ = tokio::time::timeout(Duration::from_secs(4), running.child.wait()).await;
        }
        let _ = running.child.start_kill();
        let _ = running.child.wait().await;
        *guard = None;
        drop(guard);

        // Privileged-child cleanup. SIGKILL on the sudo parent doesn't
        // propagate to its privileged child on Unix (sudo can't catch
        // SIGKILL to forward it). When we used sudo we MUST elevate
        // the kill ourselves, with the saved sudo password where
        // available so it works even after the cache TTL expires.
        #[cfg(unix)]
        if used_sudo {
            let saved_sudo_password = self
                .app
                .try_state::<std::sync::Arc<crate::state::AppState>>()
                .and_then(|s| {
                    s.secrets
                        .get(crate::commands::sudo::SUDO_PASSWORD_KEY)
                        .ok()
                        .flatten()
                });

            // Step 1: target the PIDs we observed at spawn time, with
            // SIGTERM first (so sshuttle can run its own cleanup of
            // routes / firewall rules).
            for pid in &tracked_pids {
                super::process_scanner::signal_pid(
                    *pid,
                    "TERM",
                    used_sudo,
                    saved_sudo_password.as_deref(),
                )
                .await;
            }
            // Step 2: bounded wait for those PIDs to actually exit.
            let targets: Vec<super::process_scanner::SshuttleProcess> = tracked_pids
                .iter()
                .map(|pid| super::process_scanner::SshuttleProcess {
                    pid: *pid,
                    command: String::new(),
                    elevated: used_sudo,
                })
                .collect();
            let term_clean =
                super::process_scanner::wait_until_gone(&targets, Duration::from_millis(2_500))
                    .await;

            // Step 3: SIGKILL anyone who survived the polite request.
            if !term_clean {
                for pid in &tracked_pids {
                    super::process_scanner::signal_pid(
                        *pid,
                        "KILL",
                        used_sudo,
                        saved_sudo_password.as_deref(),
                    )
                    .await;
                }
                super::process_scanner::wait_until_gone(&targets, Duration::from_millis(1_500))
                    .await;
            }

            // Step 4: belt-and-braces sweep — if the post-spawn PID
            // resolution missed anything, pick up any other sshuttle
            // process now and reap it the same way.
            let leftovers = super::process_scanner::scan_sshuttle_processes().unwrap_or_default();
            if !leftovers.is_empty() {
                tracing::warn!(
                    "stop(): {} sshuttle child(ren) survived targeted kill, force-killing",
                    leftovers.len()
                );
                let _ =
                    super::process_scanner::force_kill_all(saved_sudo_password.as_deref()).await;
            }
        }

        // Persist session end: close the history row and clear the
        // active_session marker. If anything fails we log but keep
        // going so the UI still flips to Disconnected.
        let stats_snapshot = self.last_stats();
        if let Some(id) = history_id {
            if let Err(e) = self.record_history_end(
                id,
                "disconnected",
                stats_snapshot.0,
                stats_snapshot.1,
                None,
            ) {
                tracing::warn!("history record_end failed: {e}");
            }
        }
        if let Err(e) = self.clear_active_session() {
            tracing::warn!("active session clear failed: {e}");
        }

        let vpn_result = match linked_vpn {
            Some(id) => {
                self.app
                    .state::<crate::commands::openconnect::OpenConnect>()
                    .stop(&self.app, Some(id))
                    .await
            }
            _ => Ok(()),
        };
        self.set_phase(ConnectionPhase::Disconnected, None);
        vpn_result
    }

    /// Drain the in-memory log ring buffer.
    pub async fn fetch_logs(&self, limit: usize) -> Vec<LogLine> {
        self.logs(limit)
    }

    pub async fn network_services(&self) -> NetworkServices {
        let guard = self.inner.lock().await;
        match guard.as_ref() {
            None => NetworkServices::Idle,
            Some(process) => process
                .discovery
                .as_ref()
                .map_or(NetworkServices::Disabled, |snapshot| {
                    snapshot.read().clone()
                }),
        }
    }

    async fn read_lines<R>(
        &self,
        reader: BufReader<R>,
        is_stderr: bool,
        cancel: CancellationToken,
        failure_reason: watch::Sender<Option<String>>,
        discovery: Option<Arc<RwLock<NetworkServices>>>,
    ) where
        R: tokio::io::AsyncRead + Unpin,
    {
        let mut lines = reader.lines();
        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                line = lines.next_line() => {
                    match line {
                        Ok(Some(text)) => {
                            if !is_stderr {
                                if let Some(json) = text.strip_prefix("SSHUTTLE_UI_BONJOUR ") {
                                    if let Some(snapshot) = &discovery {
                                        *snapshot.write() = serde_json::from_str(json)
                                            .unwrap_or(NetworkServices::Unavailable);
                                    }
                                    continue;
                                }
                            }
                            let level = if let Some(hint) = ssh_failure_reason(&text) {
                                failure_reason.send_replace(Some(hint));
                                LogLevel::Error
                            } else {
                                classify(&text, is_stderr)
                            };
                            self.record_log(level, text.clone());
                            if signals_connected(&text, is_stderr) {
                                let cur = self.state.read().phase;
                                if matches!(
                                    cur,
                                    ConnectionPhase::Starting
                                    | ConnectionPhase::Connecting
                                    | ConnectionPhase::Reconnecting
                                ) {
                                    self.set_phase(ConnectionPhase::Connected, None);
                                }
                            }
                        }
                        _ => break,
                    }
                }
            }
        }
    }

    async fn wait_for_exit(
        &self,
        cancel: CancellationToken,
        mut failure_reasons: watch::Receiver<Option<String>>,
    ) {
        let mut interval = tokio::time::interval(Duration::from_millis(250));
        loop {
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = interval.tick() => {}
            }
            let mut guard = self.inner.lock().await;
            let Some(running) = guard.as_mut() else {
                return;
            };
            match running.child.try_wait() {
                Ok(Some(status)) => {
                    let msg = if status.success() {
                        "sshuttle exited cleanly".to_string()
                    } else {
                        // The process may exit before its last stderr lines have been read.
                        let _ = tokio::time::timeout(Duration::from_millis(300), async {
                            while failure_reasons.changed().await.is_ok() {}
                        })
                        .await;
                        failure_reasons
                            .borrow()
                            .clone()
                            .unwrap_or_else(|| format!("sshuttle exited with status {status}"))
                    };
                    let next_phase = if status.success() {
                        ConnectionPhase::Disconnected
                    } else {
                        ConnectionPhase::Failed
                    };
                    let history_id = running.history_id;
                    *guard = None;
                    drop(guard);

                    // Persist the row close-out for history tracking.
                    let (bytes_in, bytes_out) = self.last_stats();
                    if let Some(id) = history_id {
                        let status_label = if status.success() {
                            "disconnected"
                        } else {
                            "failed"
                        };
                        let error = if status.success() {
                            None
                        } else {
                            Some(msg.as_str())
                        };
                        if let Err(e) =
                            self.record_history_end(id, status_label, bytes_in, bytes_out, error)
                        {
                            tracing::warn!("history record_end (natural exit) failed: {e}");
                        }
                    }
                    if let Err(e) = self.clear_active_session() {
                        tracing::warn!("active session clear (natural exit) failed: {e}");
                    }

                    self.set_phase(next_phase, Some(msg));
                    return;
                }
                Ok(None) => continue,
                Err(e) => {
                    let history_id = running.history_id;
                    *guard = None;
                    drop(guard);
                    let err_msg = format!("failed to wait on child: {e}");
                    if let Some(id) = history_id {
                        let _ = self.record_history_end(id, "failed", 0, 0, Some(&err_msg));
                    }
                    let _ = self.clear_active_session();
                    self.set_phase(ConnectionPhase::Failed, Some(err_msg));
                    return;
                }
            }
        }
    }

    /// Last live stats sample (bytes/sec) — best-effort accumulator
    /// used when closing a history row. Returns 0,0 if the sampler
    /// hasn't published anything for this session yet.
    fn last_stats(&self) -> (i64, i64) {
        // Currently the manager doesn't aggregate cumulative bytes;
        // the sampler emits per-interval rates only. Until we wire a
        // cumulative counter we record 0/0 to indicate "no data" —
        // history.bytes_in/out can be revisited when the sampler is
        // refactored to expose totals.
        (0, 0)
    }

    fn record_history_end(
        &self,
        id: i64,
        status: &str,
        bytes_in: i64,
        bytes_out: i64,
        error: Option<&str>,
    ) -> AppResult<()> {
        let Some(state) = self
            .app
            .try_state::<std::sync::Arc<crate::state::AppState>>()
        else {
            return Ok(());
        };
        crate::storage::history::HistoryRepo::new(&state.db)
            .record_end(id, status, bytes_in, bytes_out, error)
    }

    fn persist_active_session(
        &self,
        profile_id: Option<&str>,
        profile_name: Option<&str>,
        started_at: chrono::DateTime<Utc>,
        sudo: bool,
        history_id: Option<i64>,
    ) -> AppResult<()> {
        let Some(state) = self
            .app
            .try_state::<std::sync::Arc<crate::state::AppState>>()
        else {
            return Ok(());
        };
        let session = crate::storage::active_session::ActiveSession {
            profile_id: profile_id.map(str::to_string),
            profile_name: profile_name.map(str::to_string),
            started_at,
            sudo,
            history_id,
        };
        crate::storage::active_session::ActiveSessionRepo::new(&state.db).save(&session)
    }

    fn clear_active_session(&self) -> AppResult<()> {
        let Some(state) = self
            .app
            .try_state::<std::sync::Arc<crate::state::AppState>>()
        else {
            return Ok(());
        };
        crate::storage::active_session::ActiveSessionRepo::new(&state.db).clear()
    }

    pub(crate) fn record_log(&self, level: LogLevel, line: String) {
        let timestamp = Utc::now();
        self.push_log(LogLine {
            level,
            timestamp,
            line: line.clone(),
        });
        self.emit_event(RuntimeEvent::Log {
            level,
            timestamp,
            line,
        });
    }

    fn push_log(&self, log: LogLine) {
        let mut buf = self.log_buffer.write();
        if buf.len() >= MAX_LOG_BUFFER {
            buf.pop_front();
        }
        buf.push_back(log);
    }

    fn set_phase(&self, phase: ConnectionPhase, message: Option<String>) {
        let snapshot = {
            let mut s = self.state.write();
            s.phase = phase;
            if let Some(m) = message.clone() {
                s.message = Some(m);
            }
            s.clone()
        };
        self.emit_event(RuntimeEvent::Phase {
            phase,
            profile_id: snapshot.profile_id.clone(),
            profile_name: snapshot.profile_name.clone(),
            message,
            timestamp: Utc::now(),
        });
    }

    fn emit_phase(&self, message: &str) {
        let snapshot = self.state.read().clone();
        self.emit_event(RuntimeEvent::Phase {
            phase: snapshot.phase,
            profile_id: snapshot.profile_id.clone(),
            profile_name: snapshot.profile_name.clone(),
            message: Some(message.to_string()),
            timestamp: Utc::now(),
        });
    }

    fn emit_event(&self, event: RuntimeEvent) {
        if let Err(e) = event.emit(&self.app) {
            log::warn!("failed to emit runtime event: {e}");
        }
    }
}

fn signals_connected(line: &str, is_stderr: bool) -> bool {
    if cfg!(windows) {
        return !is_stderr && line == "Windows tunnel ready (WinDivert filters active).";
    }
    line.contains("Connected") || line.contains("connected")
}

fn key_permission_hint(line: &str) -> Option<String> {
    let lower = line.to_ascii_lowercase();
    let rejected = lower.contains("unprotected private key file")
        || (lower.contains("permissions ") && lower.contains(" are too open"))
        || (lower.contains("load key ")
            && (lower.ends_with("bad permissions") || lower.ends_with("permission denied")))
        || (lower.contains("identity file ")
            && lower.contains("not accessible: permission denied"))
        || lower.contains("bad permissions. try removing permissions for user");
    rejected.then(|| format!("SSH could not use a private key because of its file permissions. Open the profile to review the key and its permissions.\n{line}"))
}

fn ssh_failure_reason(line: &str) -> Option<String> {
    if line.starts_with("ssh: connect to host ") || line.starts_with("ssh.exe: connect to host ") {
        return Some(line.to_owned());
    }
    key_permission_hint(line)
}

fn classify(line: &str, is_stderr: bool) -> LogLevel {
    let lower = line.to_ascii_lowercase();
    if lower.contains("error") || lower.contains("fatal") {
        LogLevel::Error
    } else if lower.contains("warn") {
        LogLevel::Warn
    } else if is_stderr {
        // sshuttle writes most operational messages to stderr; treat them as info.
        LogLevel::Info
    } else {
        LogLevel::Info
    }
}

#[cfg(test)]
mod tests {
    use super::key_permission_hint;

    #[test]
    fn keeps_ssh_connection_failure_when_sshuttle_reports_broken_pipe() {
        let cause = "ssh: connect to host 192.0.2.1 port 22: No route to host";
        assert_eq!(super::ssh_failure_reason(cause).as_deref(), Some(cause));
        let cause = "ssh.exe: connect to host 192.0.2.1 port 22: Connection refused";
        assert_eq!(super::ssh_failure_reason(cause).as_deref(), Some(cause));
        assert!(super::ssh_failure_reason(
            "c : fatal: SSH connection lost: broken pipe (server may have terminated unexpectedly)"
        )
        .is_none());
    }

    #[cfg(windows)]
    #[test]
    fn windows_connected_requires_local_firewall_acknowledgement() {
        use super::signals_connected;
        let ready = "Windows tunnel ready (WinDivert filters active).";
        assert!(signals_connected(ready, false));
        assert!(!signals_connected(ready, true));
        assert!(!signals_connected("c : Connected to server.", true));
        assert!(!signals_connected("Disconnected", false));
    }

    #[test]
    fn distinguishes_local_key_permission_errors_from_ssh_authentication_failures() {
        for line in [
            "Permissions 0644 for '/tmp/my key' are too open.",
            "Load key \"/tmp/my key\": bad permissions",
            "Warning: Identity file /private/key not accessible: Permission denied.",
            "Bad permissions. Try removing permissions for user: Everyone on file C:/my key.",
        ] {
            assert!(key_permission_hint(line).unwrap().contains(line));
        }
        assert!(key_permission_hint("user@host: Permission denied (publickey).").is_none());
        assert!(key_permission_hint("Host key verification failed.").is_none());
    }
}

#[cfg(test)]
mod transport_tests {
    use super::*;
    #[test]
    fn only_direct_ssh_ports_bypass_the_tunnel() {
        assert_eq!(
            direct_transport("hostname ssh.example.org\nport 2222\n").as_deref(),
            Some("ssh.example.org:2222")
        );
        assert_eq!(
            direct_transport("port 22\nhostname ::1\n").as_deref(),
            Some("[::1]:22")
        );
        assert_eq!(
            direct_transport("hostname alias\nport 22\nproxyjump bastion\n"),
            None
        );
        assert_eq!(
            direct_transport("proxycommand ssh -W %h:%p jump\nhostname alias\nport 22"),
            None
        );
    }
}
