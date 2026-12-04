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
