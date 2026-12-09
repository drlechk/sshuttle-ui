//! Check the configured main window against AppKit without starting a tunnel.
#[cfg(target_os = "macos")]
fn main() {
    use objc2_app_kit::{NSWindow, NSWindowStyleMask};
    use objc2_foundation::NSPoint;
    use tauri::Manager;

    let mut context = tauri::generate_context!();
    let main = context
        .config_mut()
        .app
        .windows
        .iter_mut()
        .find(|w| w.label == "main")
        .unwrap();
    main.visible = false;
    tauri::Builder::default()
        .setup(|app| {
            let main = app.get_webview_window("main").unwrap();
            let window = unsafe { &*main.ns_window()?.cast::<NSWindow>() };
            assert!(window.isMovable());
            let style = window.styleMask();
            assert!(style.contains(NSWindowStyleMask::Titled));
            assert!(!window.titlebarAppearsTransparent());
            let frame = window.frame();
            let title_height = frame.size.height - window.contentLayoutRect().size.height;
            assert!(title_height > 0.0);
            let content = window.contentView().unwrap();
            let frame_view = unsafe { content.superview() }.unwrap();
            let point = NSPoint::new(frame.size.width * 0.4, frame.size.height - title_height / 2.0);
            let hit = frame_view.hitTest(point).unwrap();
            println!("Title bar hit view: {hit:?}");
            assert!(hit.mouseDownCanMoveWindow());
            let to = NSPoint::new(frame.origin.x + 37.0, frame.origin.y - 29.0);
            window.setFrameOrigin(to);
            assert_eq!(window.frame().origin, to);
            println!("AppKit main window has {title_height} points of native title bar and moved by 37 × -29 points.");
            app.handle().exit(0);
            Ok(())
        })
        .run(context)
        .unwrap();
}

#[cfg(not(target_os = "macos"))]
fn main() {}
