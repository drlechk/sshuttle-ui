## [1.6.1](https://github.com/drlechk/sshuttle-ui/compare/v1.6.0...v1.6.1) (2026-12-10)

* Confirm a new SSH server’s fingerprint when connecting from the dashboard or tray on macOS and Linux. OpenSSH remembers the approved key in its configured known_hosts file. Windows uses its native Yes/No dialog.
* When host verification fails, the connection history shows the SSH error. Password profiles on macOS and Linux now use the same host-key policy as other profiles.

## [1.6.0](https://github.com/drlechk/sshuttle-ui/compare/v1.5.0...v1.6.0) (2026-12-09)

* Discover remote Bonjour services on macOS through a Gatekeeper connection. Open **Network Services** to see names, service types and connection addresses for the active SSH profile.
* Unlock a passphrase-protected SSH key for one connection on macOS, or save the passphrase in Keychain.
* Choose per SSH profile whether disconnecting also closes the linked OpenConnect VPN. The tray menu can disconnect the VPN separately.
* The app checks for new stable releases and links to the release page when an update is available.
* Drag the native macOS title bar to move the main window from any page.

## [1.5.0](https://github.com/drlechk/sshuttle-ui/compare/v1.4.1...v1.5.0) (2026-12-08)

* Disconnecting a linked SSH profile now closes its OpenConnect session after the SSH tunnel stops. Restarting SSH keeps the VPN connected.
* About shows local SHA-256 checksums for OpenConnect, the sshuttle launcher and the bundled Python interpreter. The release includes `runtime-SHA256SUMS.txt` for the bundled macOS and Windows files.

## [1.4.1](https://github.com/drlechk/sshuttle-ui/compare/v1.4.0...v1.4.1) (2026-12-07)

* SSH connection failures now show the original OpenSSH message in error logs and connection history.
* On macOS and Windows, checking whether a password is saved no longer decodes the stored password. macOS status checks avoid Keychain authorization prompts.
* The macOS OpenConnect edition has its own application identity for local network permissions. Both macOS editions are signed as app bundles.

## [1.4.0](https://github.com/drlechk/sshuttle-ui/compare/v1.3.0...v1.4.0) (2026-12-07)

### OpenConnect edition

* Connect to Cisco AnyConnect gateways directly from OC Shuttle UI. Link an endpoint to an SSH profile to connect the VPN before starting SSH.
* Enter a password and optional second factor from the dashboard or a standalone tray login window.
* See the VPN connection state and runtime version in the tray, and review VPN diagnostics and running OpenConnect processes in Logs.
* The macOS and Windows editions include OpenConnect 9.21. The macOS client verifies gateway certificates using the system trust service.

### SSH profiles and downloads

* Preserve editable routes and handle SSH transport exclusions when using a VPN.
* Choose Standard or OpenConnect installers for macOS, Windows x64, Linux x64 and Linux ARM64 in the release downloads.

## [1.3.0](https://github.com/drlechk/sshuttle-ui/compare/v1.2.1...v1.3.0) (2026-12-06)

### Features

* **tray:** ask on every window close and restore Dock visibility ([e7e51d7](https://github.com/drlechk/sshuttle-ui/commit/e7e51d79537919a89abed8df73703a27304574fd))

## [1.2.1](https://github.com/drlechk/sshuttle-ui/compare/v1.2.0...v1.2.1) (2026-12-06)

### Bug Fixes

* **windows:** deliver tunnel replies on the original network adapter ([1e4f75f](https://github.com/drlechk/sshuttle-ui/commit/1e4f75ffa02754af1bb90cbf08b33c70ac1618f3))
* **windows:** use branded tray artwork and verify TCP redirection ([41ccb0d](https://github.com/drlechk/sshuttle-ui/commit/41ccb0d0dc2d1da44c13dbaf7a30b9699608dd79))

## [1.2.0](https://github.com/drlechk/sshuttle-ui/compare/v1.1.2...v1.2.0) (2026-12-06)

### Features

* **profiles:** select private keys and offer to fix their permissions ([4a59754](https://github.com/drlechk/sshuttle-ui/commit/4a59754d8ed33df32be64e68bb8ce861ebdee3b7))

## [1.1.2](https://github.com/drlechk/sshuttle-ui/compare/v1.1.1...v1.1.2) (2026-12-05)

### Bug Fixes

* **macos:** keep the orange app and menu bar icons in dark mode ([003bbca](https://github.com/drlechk/sshuttle-ui/commit/003bbca7ed63ea67b7f77f0d6cade965992144fa))

## [1.1.1](https://github.com/drlechk/sshuttle-ui/compare/v1.1.0...v1.1.1) (2026-12-05)

### Bug Fixes

* **branding:** match app icons to the Shuttle Gatekeeper palette ([2075c3b](https://github.com/drlechk/sshuttle-ui/commit/2075c3bdf613d41d095db4c20a4b8bcd4ec2c719))

# Changelog

All notable changes are documented here. New entries are added automatically by
[semantic-release](https://semantic-release.gitbook.io/) from [Conventional Commits](https://www.conventionalcommits.org/) on `main`.

## 1.1.0 (2026-12-04)

- macOS bundles sshuttle and Python, runs SSH under the signed-in account, and supports smart-card PIN prompts when authorizing the firewall.
- Windows x64 includes the native IPv4 TCP tunnel, portable OpenSSH, WinDivert and the offline WebView2 installer.
- The tray keeps menu actions valid during traffic updates, including Disconnect. About shows the bundled sshuttle version.
- Linux packages use the system sshuttle installation.

## 1.0.0 (2026-06-08)

Initial public release baseline — desktop GUI for sshuttle with profiles, tray
integration, auto-reconnect, audit log, settings, and cross-platform CI builds.
