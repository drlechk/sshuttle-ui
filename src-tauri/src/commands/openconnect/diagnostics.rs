use super::OpenConnect;
use crate::{
    error::{AppError, AppResult},
    sshuttle::event::LogLevel,
};
use serde::Serialize;
use tauri::State;
use tokio::process::Command;

// Gateway banners, authentication forms, cookies and URLs can all contain secrets.
// Only local, fixed descriptions enter the shared log/event/export pipeline.
pub(super) fn classify(line: &str) -> Option<(LogLevel, &'static str)> {
    use LogLevel::{Error, Info, Warn};
    let text = line.to_ascii_lowercase();
    let message = if text.contains("certificate verify failed")
        || text.contains("certificate verification failed")
    {
        if text.contains("issuer") {
            (
                Error,
                "TLS certificate rejected: unable to verify the issuing CA.",
            )
        } else if text.contains("expired") {
            (Error, "TLS certificate rejected: certificate has expired.")
        } else if text.contains("does not match") {
            (
                Error,
                "TLS certificate rejected: gateway hostname mismatch.",
            )
        } else {
            (
                Error,
                "TLS certificate validation failed for the VPN gateway.",
            )
        }
    } else if text.contains("ssl connection failure") || text.contains("tls connection failed") {
        (Error, "Could not establish a TLS connection.")
    } else if text.contains("getaddrinfo") || text.contains("failed to resolve") {
        (Error, "DNS lookup for the VPN gateway failed.")
    } else if text.contains("failed to connect to") || text.contains("connection refused") {
        (Error, "Could not reach the VPN gateway.")
    } else if text.starts_with("sudo:") || text.starts_with("uac:") {
        (
            Error,
            "Could not start the privileged VPN session. Check administrator authorization.",
        )
    } else if text.contains("login failed")
        || text.contains("authentication failed")
        || text.contains("401 unauthorized")
    {
        (
            Error,
            "The gateway rejected the VPN login. Check the credentials and authentication group.",
        )
    } else if text.contains("user input required") || text.contains("no more passwords") {
        (Error, "The gateway requested additional login input.")
    } else if text.contains("failed to obtain webvpn cookie") {
        (Error, "VPN authentication ended without a session cookie.")
    } else if (text.contains("tun") || text.contains("vpnc-script"))
        && [
            "failed",
            "cannot",
            "could not",
            "error",
            "not found",
            "denied",
        ]
        .iter()
        .any(|s| text.contains(s))
    {
        (
            Error,
            "Could not configure the tunnel interface or VPN routes.",
        )
    } else if text.starts_with("connected to https") {
        (Info, "Gateway TLS connection established.")
    } else if text.starts_with("connected to ") {
        (Info, "Connected to the VPN gateway.")
    } else if text.starts_with("post https://") || text.starts_with("get https://") {
        (Info, "Contacting the VPN gateway over HTTPS.")
    } else if text.starts_with("configured as ") && text.contains(", with ssl") {
        (Info, "VPN tunnel configured.")
    } else if text.starts_with("established dtls connection") {
        (Info, "DTLS transport established.")
    } else if text.contains("dtls handshake failed") {
        (
            Warn,
            "DTLS handshake failed. OpenConnect can continue over TLS.",
        )
    } else {
        return None;
    };
    Some(message)
}

#[derive(Serialize, specta::Type)]
pub struct OcProcess {
    pid: u32,
    managed: bool,
}

#[cfg(unix)]
fn process_pid(line: &str) -> Option<u32> {
    let (pid, image) = line.trim().split_once(char::is_whitespace)?;
    (std::path::Path::new(image.trim()).file_name()? == "openconnect")
        .then(|| pid.parse().ok())
        .flatten()
}

#[cfg(windows)]
fn process_pid(line: &str) -> Option<u32> {
    let mut fields = line.trim().trim_matches('"').split("\",\"");
    if !fields.next()?.eq_ignore_ascii_case("openconnect.exe") {
        return None;
    }
    fields.next()?.parse().ok()
}

#[tauri::command]
#[specta::specta]
pub async fn oc_processes(runtime: State<'_, OpenConnect>) -> AppResult<Vec<OcProcess>> {
    // Query only image names/PIDs. Arguments of an external client can contain cookies.
    #[cfg(unix)]
    let mut cmd = {
        let mut cmd = Command::new("ps");
        cmd.args(["-axww", "-o", "pid=,comm="]);
        cmd
    };
    #[cfg(windows)]
    let mut cmd = {
        let mut cmd = Command::new("tasklist.exe");
        cmd.creation_flags(0x08000000).args([
            "/FI",
            "IMAGENAME eq openconnect.exe",
            "/FO",
            "CSV",
            "/NH",
        ]);
        cmd
    };
    let output = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        cmd.kill_on_drop(true).output(),
    )
    .await
    .map_err(|_| AppError::Other("VPN process scan timed out.".into()))??;
    if !output.status.success() {
        return Err(AppError::Other("Could not read the process list.".into()));
    }
    let managed = runtime.status.borrow().managed_pid;
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(process_pid)
        .map(|pid| OcProcess {
            pid,
            managed: managed == Some(pid),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keeps_certificate_reason_and_never_echoes_gateway_text() {
        for line in [
            "Server certificate verify failed: unable to get local issuer certificate",
            "Server certificate verify failed: fixture-secret",
        ] {
            let (level, message) = classify(line).unwrap();
            assert_eq!(level, LogLevel::Error);
            assert!(!message.contains("fixture-secret"));
        }
        assert!(classify("Set-Cookie: webvpn=fixture-secret").is_none());
        assert_eq!(
            classify("GET https://example.test/?token=fixture-secret")
                .unwrap()
                .1,
            "Contacting the VPN gateway over HTTPS."
        );
    }
    #[cfg(unix)]
    #[test]
    fn scans_exact_image_name_with_spaces() {
        assert_eq!(
            process_pid(" 412 /Applications/OC sshuttle UI.app/bin/openconnect"),
            Some(412)
        );
        assert_eq!(process_pid(" 414 openconnect"), Some(414));
        assert_eq!(process_pid(" 413 /usr/bin/openconnect-helper"), None);
    }
}
