# Distribution

Choose **Standard · SSH** or **OpenConnect · VPN + SSH** in the download table on the [release page](https://github.com/drlechk/sshuttle-ui/releases/latest). In the flat GitHub Assets list, standard installers start with `sshuttle.UI` and VPN-enabled installers start with `OpenConnect-Shuttle-UI_`. Each edition has the following packages.

| System | Architectures | Downloads |
| --- | --- | --- |
| macOS | Intel and Apple Silicon | Universal DMG |
| Linux | x86-64 and ARM64 | DEB, RPM and AppImage per architecture |
| Windows | x64 | Standalone NSIS setup with the x64 WinDivert driver |

## GitHub Actions

- **CI** runs frontend and Rust checks, builds both Windows installers and exercises each installed app. It checks the edition-specific runtime, verifies the driver signature and attempts a live WinDivert check. Hosted Windows runners can disable the driver service. The test reports that specific restriction and continues with the remaining checks.
- **Semantic release** runs after successful push CI on the current tip of `main`. Conventional Commits determine whether to create a new version. It updates the manifests and changelog, creates the Git tag and saves release notes as a draft. It calls the packaging workflow directly using the repository token.
- **Release** builds both editions from the commit referenced by the version tag. It rebuilds missing installers, checks that all 16 files have uploaded with nonzero size and adds direct download links to the release notes before publishing the draft. Reruns preserve the changelog and produce a single download table. Recovery for tags predating the two-edition build checks the original eight installers. The newest stable version is available at `releases/latest`.
- **Dependabot** checks GitHub Actions dependencies weekly.

## Run or recover a release

In **Actions → Release → Run workflow**, select the default branch and enter an existing tag such as `v1.1.0`. The app version in the tagged sources must match the tag. A user-pushed version tag also starts packaging. GitHub Actions needs write access to repository contents for releases and permission to push the version commit to `main`.

To reproduce a package on its native platform, set `VITE_SHUTTLE_EDITION` to `standard` or `openconnect` for both commands. For example, on macOS:

```bash
export VITE_SHUTTLE_EDITION=standard
node scripts/prepare-tauri-ci-config.mjs
npm run app:build -- --config src-tauri/tauri.ci.conf.json --target universal-apple-darwin --bundles dmg
```

## macOS DMG reliability

The release workflow detaches stale `hdiutil` volumes before building. If DMG creation fails locally:

```bash
hdiutil detach "/Volumes/sshuttle UI" || true
npm run app:build
```

---

## Signing secrets (optional)

Installers build and upload **without** any secrets. Configure these only when you want release bundles with detached signatures (`.sig` files):

| Secret | Purpose |
| --- | --- |
| `TAURI_SIGNING_PRIVATE_KEY` | Full multiline private key from `npm run tauri signer generate -w ~/.tauri/sshuttle-ui.key` |
| `TAURI_SIGNING_PUBLIC_KEY` | Full multiline **public** key printed by the same command (required with the private key) |
| `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | Passphrase (use an empty string secret if none) |

When both signing keys are set, CI sets `createUpdaterArtifacts: true` and injects the public key into `tauri.ci.conf.json`. Otherwise the updater plugin block is **omitted** so builds never fail on an empty `pubkey`.

---

## Installing updates

Download the installer for your platform from the project’s release page and install it manually. The desktop app checks the repository’s latest stable release on startup and hourly, and links to the release page when a newer version is available.

---

## `Cargo.lock`

`src-tauri/Cargo.lock` is committed so CI and release builds resolve the same dependency graph.
