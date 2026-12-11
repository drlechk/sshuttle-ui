use std::collections::HashMap;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tauri::menu::{Menu, MenuItem, MenuItemKind, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};

use crate::error::{AppError, AppResult};
use crate::PRODUCT_NAME;

use super::{icon_overlay, window_guard::open_dashboard};

pub const TRAY_ID: &str = "main";
pub const TRAY_PROFILE_PREFIX: &str = "tray://connect_profile:";

/// Minimal "what does the menu need to know" struct.
#[derive(Debug, Clone, Serialize, Deserialize, Default, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TrayState {
    /// Connection phase string (matches `ConnectionPhase` snake_case).
    #[serde(default)]
    pub phase: String,
    /// Currently active profile id, if any.
    #[serde(default)]
    pub active_profile_id: Option<String>,
    /// Display name of the active profile (saves us a DB lookup in Rust).
    #[serde(default)]
    pub active_profile_name: Option<String>,
    /// Live throughput (B/s) — only shown while connected.
    #[serde(default)]
    pub bytes_in: Option<u64>,
    #[serde(default)]
    pub bytes_out: Option<u64>,
    /// Profile list to render. Frontend filters favorites if it wants;
    /// we cap the count below.
    #[serde(default)]
    pub profiles: Vec<TrayProfile>,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TrayProfile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub favorite: bool,
}

/// Install the tray with an empty state. Frontend pushes a real one as
/// soon as it boots via `update_tray`.
pub fn install_tray(app: &AppHandle) -> AppResult<()> {
    let mut menu = TrayMenu {
        root: Menu::new(app)?,
        items: HashMap::new(),
        visible: Vec::new(),
        connected_icon: false,
    };
    menu.update(app, &TrayState::default())?;

    let _tray = TrayIconBuilder::with_id(TRAY_ID)
        .icon(icon_overlay::default_icon()?)
        .icon_as_template(false)
        .menu(&menu.root)
        .show_menu_on_left_click(cfg!(target_os = "macos"))
        .on_menu_event(|app, event| {
            let id = event.id().as_ref();
            if let Some(profile_id) = id.strip_prefix(TRAY_PROFILE_PREFIX) {
                let h = app.clone();
                let pid = profile_id.to_string();
                tauri::async_runtime::spawn(async move {
                    if let Err(e) = super::tray_actions::connect_specific_profile(&h, &pid).await {
                        tracing::warn!("tray quick-connect failed ({pid}): {e}");
                        notify_error(&h, "Connect failed", &e.to_string());
                    }
                });
                return;
            }
            match id {
                "tray://connect" => {
                    let h = app.clone();
                    tauri::async_runtime::spawn(async move {
                        if let Err(e) = super::tray_actions::autoconnect_default(&h).await {
                            tracing::warn!("tray connect failed: {e}");
                            notify_error(&h, "Connect failed", &e.to_string());
                        }
                    });
                }
                "tray://disconnect" => {
                    emit(app, "tray:disconnect-profile");
                    let h = app.clone();
                    tauri::async_runtime::spawn(async move {
                        if let Err(e) = super::tray_actions::disconnect_current(&h).await {
                            tracing::warn!("tray disconnect failed: {e}");
                            notify_error(&h, "Disconnect failed", &e.to_string());
                        }
                    });
                }
                #[cfg(not(standard_edition))]
                "tray://disconnect_vpn" => {
                    let h = app.clone();
                    tauri::async_runtime::spawn(async move {
                        let runtime = h.state::<crate::commands::openconnect::OpenConnect>();
                        if let Err(e) =
                            crate::commands::openconnect::oc_disconnect(h.clone(), runtime).await
                        {
                            notify_error(&h, "VPN disconnect failed", &e.to_string());
                        }
                    });
                }
                "tray://show" => open_dashboard(app),
                "tray://settings" => {
                    open_dashboard(app);
                    emit(app, "tray:settings");
                }
                "tray://quit" => app.exit(0),
                _ => {}
            }
        })
        .on_tray_icon_event(|tray, event| {
            if cfg!(target_os = "macos") {
                return;
            }
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                open_dashboard(tray.app_handle());
            }
        })
        .build(app)?;
    // Keep this permanent row live even when the main webview is suspended.
    #[cfg(not(standard_edition))]
    let vpn_item = menu.items["tray://vpn_status"]
        .as_menuitem()
        .unwrap()
        .clone();
    #[cfg(not(standard_edition))]
    let disconnect_vpn = menu.items["tray://disconnect_vpn"]
        .as_menuitem()
        .unwrap()
        .clone();
    app.manage(Mutex::new(menu));
    #[cfg(not(standard_edition))]
    if let Some(runtime) = app.try_state::<crate::commands::openconnect::OpenConnect>() {
        let mut status = runtime.subscribe();
        tauri::async_runtime::spawn(async move {
            use crate::sshuttle::event::ConnectionPhase::*;
            let version = crate::commands::openconnect::oc_runtime().await;
            loop {
                let current = status.borrow_and_update().phase;
                let phase = match current {
                    Idle | Disconnected => "disconnected",
                    Starting | Connecting => "connecting",
                    Connected => "connected",
                    Reconnecting => "reconnecting",
                    Stopping => "disconnecting",
                    Failed => "failed",
                };
                if vpn_item
                    .set_text(format!("OpenConnect VPN · {phase} · {version}"))
                    .is_err()
                    || disconnect_vpn.set_enabled(current.is_active()).is_err()
                    || status.changed().await.is_err()
                {
                    break;
                }
            }
        });
    }

    Ok(())
}

/// Keep the same native menu attached while AppKit is tracking a selection.
pub fn apply_state(app: &AppHandle, state: &TrayState) -> AppResult<()> {
    let menu = app
        .try_state::<Mutex<TrayMenu>>()
        .ok_or_else(|| AppError::Other("tray not installed".into()))?;
    let mut menu = menu.lock();
    menu.update(app, state)?;
    let tray = app
        .tray_by_id(TRAY_ID)
        .ok_or_else(|| AppError::Other("tray not installed".into()))?;
    tray.set_tooltip(Some(&format_tooltip(state)))?;
    let connected = state.phase == "connected";
    if menu.connected_icon != connected {
        icon_overlay::set_connected(&tray, connected)?;
        menu.connected_icon = connected;
    }
    Ok(())
}

#[derive(PartialEq, Eq)]
struct Row {
    id: String,
    // Separators have no label or enabled state.
    label: Option<(String, bool)>,
}

impl Row {
    fn item(id: impl Into<String>, text: impl Into<String>, enabled: bool) -> Self {
        Self {
            id: id.into(),
            label: Some((text.into(), enabled)),
        }
    }

    fn separator(id: &str) -> Self {
        Self {
            id: id.into(),
            label: None,
        }
    }
}

struct TrayMenu {
    root: Menu<tauri::Wry>,
    // AppKit can dispatch a click after a row disappears. muda's native
    // action points back to its Rust item, so keep one owner per distinct ID.
    items: HashMap<String, MenuItemKind<tauri::Wry>>,
    visible: Vec<Row>,
    connected_icon: bool,
}

impl TrayMenu {
    fn update(&mut self, app: &AppHandle, state: &TrayState) -> AppResult<()> {
        let rows = menu_rows(state);
        for i in (0..self.visible.len()).rev() {
            if !rows.iter().any(|r| r.id == self.visible[i].id) {
                self.root.remove_at(i)?;
                self.visible.remove(i);
            }
        }
        for (i, row) in rows.into_iter().enumerate() {
            let item = match self.items.entry(row.id.clone()) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => {
                    let item = match &row.label {
                        Some((text, enabled)) => MenuItemKind::MenuItem(MenuItem::with_id(
                            app,
                            &row.id,
                            text,
                            *enabled,
                            None::<&str>,
                        )?),
                        None => MenuItemKind::Predefined(PredefinedMenuItem::separator(app)?),
                    };
                    e.insert(item)
                }
            };
            let old = self.visible.iter().position(|r| r.id == row.id);
            if let (Some((text, enabled)), Some(native)) = (&row.label, item.as_menuitem()) {
                let prior = old.and_then(|idx| self.visible[idx].label.as_ref());
                if prior.map(|p| &p.0) != Some(text) {
                    native.set_text(text)?;
                }
                if prior.map(|p| p.1) != Some(*enabled) {
                    native.set_enabled(*enabled)?;
                }
            }
            if old == Some(i) {
                self.visible[i] = row;
            } else {
                if let Some(idx) = old {
                    self.root.remove_at(idx)?;
                    self.visible.remove(idx);
                }
                self.root.insert(item, i)?;
                self.visible.insert(i, row);
            }
        }
        Ok(())
    }
}

fn menu_rows(state: &TrayState) -> Vec<Row> {
    let mut rows = vec![Row::item("tray://header", format_header(state), false)];
    if state.phase == "connected" {
        rows.push(Row::item("tray://stats", format_stats(state), false));
    }
    // The OpenConnect status receiver updates this item's native title.
    #[cfg(not(standard_edition))]
    rows.push(Row::item(
        "tray://vpn_status",
        "OpenConnect VPN · disconnected",
        false,
    ));
    rows.push(Row::separator("actions-separator"));
    let stopping = state.phase == "stopping";
    let active = matches!(
        state.phase.as_str(),
        "starting" | "connecting" | "connected" | "reconnecting"
    ) || stopping;
    rows.push(Row::item(
        "tray://connect",
        "Connect default profile",
        !active,
    ));
    if active {
        rows.push(Row::item(
            "tray://disconnect",
            "Disconnect SSH profile",
            !stopping,
        ));
    }
    #[cfg(not(standard_edition))]
    rows.push(Row::item(
        "tray://disconnect_vpn",
        "Disconnect OpenConnect VPN",
        false,
    ));
    let mut profiles: Vec<_> = state.profiles.iter().collect();
    profiles.sort_by_key(|p| !p.favorite);
    if !profiles.is_empty() {
        rows.push(Row::separator("profiles-separator"));
        rows.push(Row::item("tray://profiles_header", "SSH Profiles", false));
        let mut seen = std::collections::HashSet::new();
        for p in profiles.into_iter().filter(|p| seen.insert(&p.id)).take(10) {
            let is_active = active && state.active_profile_id.as_ref() == Some(&p.id);
            let name = if is_active {
                format!("● {}  (connected)", p.name)
            } else if p.favorite {
                format!("★ {}", p.name)
            } else {
                format!("  {}", p.name)
            };
            rows.push(Row::item(
                format!("{TRAY_PROFILE_PREFIX}{}", p.id),
                name,
                !is_active,
            ));
        }
    }
    rows.push(Row::separator("navigation-separator"));
    rows.push(Row::item("tray://show", "Open dashboard", true));
    rows.push(Row::item("tray://settings", "Open settings", true));
    rows.push(Row::separator("quit-separator"));
    rows.push(Row::item(
        "tray://quit",
        format!("Quit {PRODUCT_NAME}"),
        true,
    ));
    rows
}

fn format_header(state: &TrayState) -> String {
    let phase = if state.phase.is_empty() {
        "idle"
    } else {
        state.phase.as_str()
    };
    let name = state.active_profile_name.as_deref().unwrap_or("");
    let dot = match phase {
        "connected" => "✓",
        "connecting" | "starting" | "reconnecting" => "…",
        "failed" => "✕",
        _ => "○",
    };
    if name.is_empty() {
        format!("{dot}  SSH · {phase}")
    } else {
        format!("{dot}  SSH · {name} · {phase}")
    }
}

fn format_stats(state: &TrayState) -> String {
    let down = state
        .bytes_in
        .map(format_rate)
        .unwrap_or_else(|| "—".into());
    let up = state
        .bytes_out
        .map(format_rate)
        .unwrap_or_else(|| "—".into());
    format!("   ↓ {down}    ↑ {up}")
}

fn format_tooltip(state: &TrayState) -> String {
    if state.phase == "connected" {
        format!(
            "{PRODUCT_NAME} · {}\n↓ {}  ↑ {}",
            state.active_profile_name.as_deref().unwrap_or("connected"),
            state
                .bytes_in
                .map(format_rate)
                .unwrap_or_else(|| "—".into()),
            state
                .bytes_out
                .map(format_rate)
                .unwrap_or_else(|| "—".into()),
        )
    } else {
        format!(
            "{PRODUCT_NAME} · {}",
            if state.phase.is_empty() {
                "idle"
            } else {
                state.phase.as_str()
            }
        )
    }
}

fn format_rate(bps: u64) -> String {
    let bps = bps as f64;
    let units = ["B/s", "KB/s", "MB/s", "GB/s"];
    let mut value = bps;
    let mut idx = 0;
    while value >= 1024.0 && idx < units.len() - 1 {
        value /= 1024.0;
        idx += 1;
    }
    let digits = if value < 10.0 {
        2
    } else if value < 100.0 {
        1
    } else {
        0
    };
    format!("{:.*} {}", digits, value, units[idx])
}

fn emit(app: &AppHandle, name: &str) {
    use tauri::Emitter;
    let _ = app.emit(name, ());
}

fn notify_error(app: &AppHandle, title: &str, message: &str) {
    use tauri::Emitter;
    // Best-effort: surface in the app via a runtime event the frontend
    // already listens to via the toaster system. Falls back silently if
    // the webview isn't open.
    #[derive(serde::Serialize, Clone)]
    struct TrayError {
        title: String,
        message: String,
    }
    let _ = app.emit(
        "tray:error",
        TrayError {
            title: title.to_string(),
            message: message.to_string(),
        },
    );
    // Also log so users running with --verbose see the detail.
    tracing::warn!("tray error: {title}: {message}");
}
