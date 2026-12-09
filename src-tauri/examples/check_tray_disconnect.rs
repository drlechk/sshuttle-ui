// Native macOS regression check. Run with cargo run --example check_tray_disconnect.
// The menu dispatches Disconnect to the real manager of a local sleep process.
#[cfg(target_os = "macos")]
fn main() {
    use std::{fs, os::unix::fs::PermissionsExt, sync::Arc, time::Duration};

    use objc2::MainThreadMarker;
    use objc2_foundation::NSString;
    use sshuttle_ui_lib::{
        audit::AuditLog,
        security::SecretStore,
        sshuttle::{
            find_sshuttle, manager::LaunchOptions, ConnectionPhase, SshuttleConfig, SshuttleManager,
        },
        state::AppState,
        storage::Database,
        system::tray::{apply_state, install_tray, TrayState, TRAY_ID},
    };
    use tauri::Manager;

    let dir = std::env::temp_dir().join(format!("tray-disconnect-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&dir).unwrap();
    let fixture = dir.join("sshuttle");
    fs::write(
        &fixture,
        "#!/bin/sh\necho 'Connected to server.'\nexec /bin/sleep 30\n",
    )
    .unwrap();
    fs::set_permissions(&fixture, fs::Permissions::from_mode(0o700)).unwrap();
    std::env::set_var("PATH", &dir);
    assert_eq!(find_sshuttle().as_ref(), Some(&fixture));

    let mut context = tauri::generate_context!();
    context.config_mut().app.windows.clear();
    let temp = dir.clone();
    let code = tauri::Builder::default().setup(move |app| {
        let handle = app.handle().clone();
        sshuttle_ui_lib::bindings_export::mount(&handle);
        let manager = SshuttleManager::new(handle.clone());
        app.manage(Arc::new(AppState {
            db: Database::open(temp.join("test.sqlite"))?,
            sshuttle: manager.clone(),
            audit: Arc::new(AuditLog::open(&temp)?),
            data_dir: temp,
            secrets: SecretStore::new(),
            policy: Default::default(),
        }));
        app.manage(sshuttle_ui_lib::commands::openconnect::OpenConnect::default());
        install_tray(&handle)?;
        tauri::async_runtime::block_on(manager.start(
            &SshuttleConfig { host: "localhost".into(), ..Default::default() },
            Some("fixture"), Some("Fixture"),
            LaunchOptions { prompt_host: sshuttle_ui_lib::commands::openconnect::PromptHost::Main, sudo: false, interactive: false }, None, None,
        ))?;
        let tray = handle.tray_by_id(TRAY_ID).unwrap();
        let assert_full_color = || tray.with_inner_tray_icon(|icon| {
            let item = icon.ns_status_item().unwrap();
            let button = item.button(MainThreadMarker::new().unwrap()).unwrap();
            assert!(!button.image().unwrap().isTemplate());
        });
        assert_full_color()?;
        let mut state = TrayState {
            phase: "connected".into(),
            active_profile_id: Some("fixture".into()),
            ..Default::default()
        };
        apply_state(&handle, &state)?;
        let item_address = |inner: &tauri::tray::TrayIcon| {
            inner.with_inner_tray_icon(|icon| {
                let menu = icon.ns_status_item().unwrap().menu(MainThreadMarker::new().unwrap()).unwrap();
                let item = menu.itemWithTitle(&NSString::from_str("Disconnect SSH profile")).unwrap();
                objc2::rc::Retained::as_ptr(&item) as usize
            }).unwrap()
        };
        assert_full_color()?;
        let original = item_address(&tray);
        for bytes in 0..20 {
            state.bytes_in = Some(bytes);
            apply_state(&handle, &state)?;
            assert_eq!(item_address(&tray), original);
        }
        tray.with_inner_tray_icon(|icon| {
            let menu = icon.ns_status_item().unwrap().menu(MainThreadMarker::new().unwrap()).unwrap();
            let vpn = menu.itemWithTitle(&NSString::from_str("Disconnect OpenConnect VPN")).unwrap();
            assert!(!vpn.isEnabled(), "idle VPN must not be disconnectable with active SSH");
            let index = menu.indexOfItemWithTitle(&NSString::from_str("Disconnect SSH profile"));
            assert!(index >= 0);
            menu.performActionForItemAtIndex(index);
        })?;

        tauri::async_runtime::spawn(async move {
            let version = sshuttle_ui_lib::commands::openconnect::oc_runtime().await;
            let vpn_title = format!("OpenConnect VPN · disconnected · {version}");
            for _ in 0..100 {
                if manager.state().phase == ConnectionPhase::Disconnected {
                    let title = vpn_title.clone();
                    let visible = tray.with_inner_tray_icon(move |icon| {
                        let menu = icon.ns_status_item().unwrap().menu(MainThreadMarker::new().unwrap()).unwrap();
                        menu.itemWithTitle(&NSString::from_str(&title)).is_some()
                    }).unwrap();
                    assert!(visible, "missing native VPN status/version row");
                    println!("PASS: native VPN status and version visible, Disconnect stopped the child.");
                    handle.exit(0);
                    return;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            eprintln!("FAIL: native Disconnect did not stop the child");
            handle.exit(1);
        });
        Ok(())
    }).build(context).unwrap().run_return(|_, _| {});
    fs::remove_dir_all(dir).unwrap();
    std::process::exit(code);
}

#[cfg(not(target_os = "macos"))]
fn main() {}
