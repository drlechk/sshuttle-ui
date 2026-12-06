//! Review one local identity file while retaining the file handle across confirmation.
use crate::error::{AppError, AppResult};
use std::path::Path;

pub fn review(path: &str, confirm: impl FnOnce(String) -> bool) -> AppResult<bool> {
    let path = Path::new(path);
    let resolved = match path.strip_prefix("~") {
        Ok(suffix) => directories::UserDirs::new()
            .ok_or("Cannot locate your home directory")?
            .home_dir()
            .join(suffix),
        Err(_) => path.to_path_buf(),
    };
    let path = resolved.canonicalize().map_err(|e| {
        AppError::Invalid(format!(
            "Cannot access SSH key {}. Check the path and read permissions. {e}",
            resolved.display()
        ))
    })?;
    review_file(&path, confirm)
}

#[cfg(unix)]
fn review_file(path: &Path, confirm: impl FnOnce(String) -> bool) -> AppResult<bool> {
    use std::fs::{OpenOptions, Permissions};
    use std::io::Read;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};

    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)
        .map_err(|e| {
            AppError::Invalid(format!(
                "Cannot read SSH key {}. Check its read permissions. {e}",
                path.display()
            ))
        })?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(AppError::Invalid(format!(
            "{} is not a regular file.",
            path.display()
        )));
    }
    let mode = metadata.mode() & 0o7777;
    // OpenSSH checks the group/other bits of keys owned by the invoking user.
    if mode & 0o077 == 0 || metadata.uid() != unsafe { libc::getuid() } {
        return Ok(false);
    }
    // A public IdentityFile can legitimately select a private key held by an agent.
    let mut header = Vec::new();
    (&file).take(80).read_to_end(&mut header)?;
    let first = header
        .split(|b| *b == b'\n' || *b == b'\r')
        .next()
        .unwrap_or_default();
    if !(first.starts_with(b"-----BEGIN ") && first.ends_with(b"PRIVATE KEY-----")) {
        return Ok(false);
    }
    if metadata.nlink() != 1 || mode & 0o400 == 0 {
        return Err(AppError::Invalid(format!(
            "SSH key {} has permissions {mode:04o}. Check its links and set owner-only read access manually.", path.display())));
    }
    let target = mode & 0o600;
    if !confirm(format!("{}\n\nThis private key has permissions {mode:04o}. OpenSSH may refuse it because other users have access. Change this file to {target:04o}?", path.display())) {
        return Ok(false);
    }
    let current = file.metadata()?;
    let selected = std::fs::metadata(path)?;
    if selected.dev() != current.dev()
        || selected.ino() != current.ino()
        || current.mode() != metadata.mode()
        || current.uid() != metadata.uid()
        || current.nlink() != 1
    {
        return Err("File permissions or links changed. Select the key again.".into());
    }
    file.set_permissions(Permissions::from_mode(target))?;
    if file.metadata()?.mode() & 0o7777 != target {
        return Err("This filesystem did not apply owner-only permissions. Move the key to your local .ssh folder.".into());
    }
    Ok(true)
}

#[cfg(windows)]
fn review_file(path: &Path, confirm: impl FnOnce(String) -> bool) -> AppResult<bool> {
    use std::io::{BufRead, BufReader, Write};
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};

    let shell =
        std::path::PathBuf::from(std::env::var_os("SystemRoot").ok_or("Missing SystemRoot")?)
            .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let mut child = Command::new(shell)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            include_str!("key-permissions.ps1"),
        ])
        .env("SSHUTTLE_UI_KEY_PATH", path)
        .creation_flags(0x08000000)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    output.read_line(&mut line)?;
    let mut input = child.stdin.take().unwrap();
    let approved = line.trim() == "review" && confirm(format!(
        "{}\n\nOther accounts have access to this private key. Restrict its permissions to your account and trusted Windows system accounts? This disables inherited permissions on this file.", path.display()));
    if line.trim() == "review" {
        writeln!(input, "{}", if approved { "yes" } else { "no" })?;
    }
    drop(input);
    let result = child.wait_with_output()?;
    if !result.status.success() {
        return Err(AppError::Invalid(format!(
            "SSH key {}: {}",
            path.display(),
            String::from_utf8_lossy(&result.stderr).trim()
        )));
    }
    Ok(approved)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};

    #[test]
    fn repair_requires_consent_and_preserves_read_only_keys() {
        let path = std::env::temp_dir().join(format!("key with spaces {}", uuid::Uuid::new_v4()));
        fs::write(&path, "-----BEGIN OPENSSH PRIVATE KEY-----\nfixture").unwrap();
        for (mode, expected) in [(0o644, 0o600), (0o444, 0o400)] {
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
            assert!(!review_file(&path, |_| false).unwrap());
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o7777,
                mode
            );
            assert!(review_file(&path, |prompt| prompt.contains(path.to_str().unwrap())).unwrap());
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o7777,
                expected
            );
            assert!(!review_file(&path, |_| panic!("already private")).unwrap());
        }
        fs::write(path.with_extension("pub"), "ssh-ed25519 fixture").unwrap();
        assert!(!review_file(&path.with_extension("pub"), |_| panic!("public key")).unwrap());
        fs::remove_file(path.with_extension("pub")).unwrap();
        fs::remove_file(path).unwrap();
    }
}

#[cfg(all(test, windows))]
#[test]
fn windows_key_acl_repair_requires_consent() {
    use std::{fs, process::Command};
    let path = std::env::temp_dir().join(format!("key with spaces {}", uuid::Uuid::new_v4()));
    fs::write(&path, "-----BEGIN OPENSSH PRIVATE KEY-----\nfixture").unwrap();

    // A CI runner can create files owned by its Administrators group.
    let who = Command::new("whoami")
        .args(["/user", "/fo", "csv", "/nh"])
        .output()
        .unwrap();
    assert!(who.status.success());
    let csv = String::from_utf8_lossy(&who.stdout);
    let sid = csv.trim().rsplit(',').next().unwrap().trim_matches('"');
    assert!(sid.starts_with("S-1-"));
    for args in [
        ["/setowner", &format!("*{sid}")],
        ["/grant", "*S-1-1-0:(R)"],
    ] {
        assert!(Command::new("icacls")
            .arg(&path)
            .args(args)
            .status()
            .unwrap()
            .success());
    }
    assert!(!review(path.to_str().unwrap(), |_| false).unwrap());
    assert!(review(path.to_str().unwrap(), |_| true).unwrap());
    assert!(!review(path.to_str().unwrap(), |_| panic!("already private")).unwrap());
    fs::remove_file(path).unwrap();
}
