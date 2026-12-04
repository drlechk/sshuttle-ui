//! Emits throughput from local interface byte counters while a tunnel is running.

use std::sync::Arc;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager};
use tauri_specta::Event as _;

use crate::sshuttle::event::RuntimeEvent;
use crate::state::AppState;

/// How often we sample net counters.
const TICK: Duration = Duration::from_secs(2);

pub fn spawn(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        run(app).await;
    });
}

async fn run(app: AppHandle) {
    let mut last_total: Option<(u64, u64, Instant)> = None;

    loop {
        tokio::time::sleep(TICK).await;

        let state = match app.try_state::<Arc<AppState>>() {
            Some(s) => s,
            None => continue,
        };

        if !state.sshuttle.is_running() {
            // Reset so we don't bridge a "before/after disconnect" delta.
            last_total = None;
            continue;
        }

        let Some((tot_in, tot_out)) = read_total_bytes() else {
            continue;
        };
        let now = Instant::now();

        let (rate_in, rate_out) = match last_total {
            Some((prev_in, prev_out, prev_t)) => {
                let dt = now.duration_since(prev_t).as_secs_f64().max(0.001);
                let din = tot_in.saturating_sub(prev_in);
                let dout = tot_out.saturating_sub(prev_out);
                (((din as f64) / dt) as u64, ((dout as f64) / dt) as u64)
            }
            None => (0, 0),
        };
        last_total = Some((tot_in, tot_out, now));

        let event = RuntimeEvent::Stats {
            bytes_in: rate_in,
            bytes_out: rate_out,
            timestamp: chrono::Utc::now(),
        };
        if let Err(e) = event.emit(&app) {
            tracing::debug!("stats emit failed: {e}");
        }
    }
}

/// Sum the cumulative byte counters across all "real" interfaces. We
/// ignore loopback and treat the rest as the tunnel's own activity is
/// best approximated by total host network throughput while sshuttle
/// is running.
fn read_total_bytes() -> Option<(u64, u64)> {
    #[cfg(target_os = "linux")]
    {
        return read_linux();
    }
    #[cfg(target_os = "macos")]
    {
        return read_macos();
    }
    #[cfg(target_os = "windows")]
    {
        return read_windows();
    }
    #[allow(unreachable_code)]
    None
}

#[cfg(target_os = "linux")]
fn read_linux() -> Option<(u64, u64)> {
    use std::fs;
    let text = fs::read_to_string("/proc/net/dev").ok()?;
    let mut tot_in: u64 = 0;
    let mut tot_out: u64 = 0;
    // Skip the two-line header.
    for line in text.lines().skip(2) {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 17 {
            continue;
        }
        let name = parts[0].trim_end_matches(':');
        if name == "lo" {
            continue;
        }
        let rx: u64 = parts[1].parse().unwrap_or(0);
        let tx: u64 = parts[9].parse().unwrap_or(0);
        tot_in = tot_in.saturating_add(rx);
        tot_out = tot_out.saturating_add(tx);
    }
    Some((tot_in, tot_out))
}

#[cfg(target_os = "macos")]
fn read_macos() -> Option<(u64, u64)> {
    use std::collections::HashSet;
    use std::process::Command;

    // `netstat -ibn` prints one row per interface with cumulative byte
    // counts in the Ibytes (#7) and Obytes (#10) columns.
    let out = Command::new("netstat").args(["-ibn"]).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut tot_in: u64 = 0;
    let mut tot_out: u64 = 0;
    let mut seen: HashSet<String> = HashSet::new();

    for line in text.lines().skip(1) {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 11 {
            continue;
        }
        let name = parts[0];
        if name.starts_with("lo") {
            continue;
        }
        // `netstat -ibn` repeats interfaces for each address family;
        // dedupe by name so we don't double-count the same counters.
        if !seen.insert(name.to_string()) {
            continue;
        }
        let rx: u64 = parts[6].parse().unwrap_or(0);
        let tx: u64 = parts[9].parse().unwrap_or(0);
        tot_in = tot_in.saturating_add(rx);
        tot_out = tot_out.saturating_add(tx);
    }
    Some((tot_in, tot_out))
}

#[cfg(target_os = "windows")]
fn read_windows() -> Option<(u64, u64)> {
    // Windows is best served by IP Helper APIs; for v1 we report
    // unknown so the UI shows "—".
    None
}
