// Run with cargo run --example check_tray_login after npm run build on macOS.
// Exercises the native window and bundled frontend with a synthetic VPN profile.
#[cfg(target_os = "macos")]
fn main() {
    use sshuttle_ui_lib::{
        audit::AuditLog,
        commands::openconnect::{self, OpenConnect, PromptHost},
        security::SecretStore,
        sshuttle::SshuttleManager,
        state::AppState,
        storage::{settings::SettingsRepo, Database},
    };
    use std::{sync::Arc, time::Duration};
    use tauri::Manager;

    let dir = std::env::temp_dir().join(format!("tray-login-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    let scratch = dir.clone();
    let mut context = tauri::generate_context!();
    context.config_mut().identifier = "io.sshuttle.test-tray-login".into();
    context.config_mut().app.windows[0].visible = false;
    let code = tauri::Builder::default()
        .plugin(tauri_plugin_os::init())
        .invoke_handler(tauri::generate_handler![openconnect::oc_pending, openconnect::oc_reply])
        .setup(move |app| {
            let handle = app.handle().clone();
            let db = Database::open(":memory:")?;
            SettingsRepo::new(&db).set_raw("openconnect", r#"{"gateway":{"endpoint":"https://vpn.invalid/","username":"fixture","group":""},"remember_password":false,"remember_second":false}"#)?;
            app.manage(OpenConnect::default());
            app.manage(Arc::new(AppState {
                db,
                sshuttle: SshuttleManager::new(handle.clone()),
                audit: Arc::new(AuditLog::open(&scratch)?),
                data_dir: scratch,
                secrets: SecretStore::new(),
                policy: Default::default(),
            }));
            tauri::async_runtime::spawn(async move {
                let main = handle.get_webview_window("main").unwrap();
                let connect = openconnect::ensure_connected(&handle, "legacy", false, PromptHost::Tray);
                let cancel_in_webview = async {
                    loop {
                        assert!(!main.is_visible().unwrap());
                        if let Some((_, window)) = handle.webview_windows().into_iter()
                            .find(|(label, _)| label.starts_with("vpn-login-")) {
                            let state = handle.state::<OpenConnect>();
                            assert!(openconnect::oc_pending(main.clone(), state.clone()).is_none());
                            if openconnect::oc_pending(window.clone(), state).is_some() {
                                // Only activate Cancel when both credentials are shown in the
                                // isolated form. No network request or real login is made.
                                let _ = window.eval(r#"if (!document.querySelector('nav') && document.querySelectorAll('#vpn-login input').length === 2) document.querySelector('#vpn-login button[type=button]')?.click()"#);
                            }
                        } else {
                            tokio::time::sleep(Duration::from_millis(100)).await;
                            continue;
                        }
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                };
                let result = tokio::time::timeout(Duration::from_secs(20), async {
                    tokio::select! { result = connect => result, () = cancel_in_webview => unreachable!() }
                }).await;
                let cancelled = matches!(result, Ok(Err(ref error)) if error.to_string().contains("cancelled"));
                for _ in 0..50 {
                    if handle.webview_windows().len() == 1 { break; }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                let passed = cancelled && !main.is_visible().unwrap() && handle.webview_windows().len() == 1;
                println!("Separate tray login window opened, accepted Cancel and closed with dashboard hidden: {passed}");
                handle.exit(if passed {0} else {1});
            });
            Ok(())
        })
        .build(context).unwrap().run_return(|_, _| {});
    std::fs::remove_dir_all(dir).unwrap();
    std::process::exit(code);
}
#[cfg(not(target_os = "macos"))]
fn main() {}
