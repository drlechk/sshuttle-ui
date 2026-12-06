use tauri::AppHandle;
use tauri_plugin_notification::NotificationExt;

use crate::error::AppResult;

#[tauri::command]
#[specta::specta]
pub async fn send_desktop_notification(
    app: AppHandle,
    title: String,
    body: Option<String>,
) -> AppResult<()> {
    #[cfg(target_os = "macos")]
    if macos::is_app_bundle(&app.config().identifier) {
        return macos::send(&title, body.as_deref().unwrap_or("")).await;
    }

    app.notification()
        .builder()
        .title(title)
        .body(body.unwrap_or_default())
        .show()
        .map_err(|e| e.to_string().into())
}

#[cfg(target_os = "macos")]
mod macos {
    use block2::RcBlock;
    use objc2::runtime::Bool;
    use objc2_foundation::{NSBundle, NSError, NSString};
    use objc2_user_notifications::{
        UNAuthorizationOptions, UNMutableNotificationContent, UNNotificationRequest,
        UNUserNotificationCenter,
    };
    use tokio::sync::mpsc;
    use uuid::Uuid;

    use crate::error::AppResult;

    // A bare cargo/tauri dev executable has no notification-center identity.
    pub(super) fn is_app_bundle(identifier: &str) -> bool {
        NSBundle::mainBundle()
            .bundleIdentifier()
            .is_some_and(|id| id.to_string() == identifier)
            && NSBundle::mainBundle()
                .bundleURL()
                .pathExtension()
                .is_some_and(|ext| ext.to_string() == "app")
    }

    fn callback_result(error: *mut NSError) -> Result<(), String> {
        // UserNotifications owns the optional NSError for the duration of its callback.
        match unsafe { error.as_ref() } {
            Some(error) => Err(error.localizedDescription().to_string()),
            None => Ok(()),
        }
    }

    pub(super) async fn send(title: &str, body: &str) -> AppResult<()> {
        let (tx, mut authorization) = mpsc::channel(1);
        UNUserNotificationCenter::currentNotificationCenter()
            .requestAuthorizationWithOptions_completionHandler(
                UNAuthorizationOptions::Alert,
                &RcBlock::new(move |granted: Bool, error: *mut NSError| {
                    let _ = tx.try_send(callback_result(error).map(|()| granted.as_bool()));
                }),
            );
        if !authorization
            .recv()
            .await
            .ok_or("notification authorization interrupted")??
        {
            return Ok(());
        }

        let (tx, mut delivery) = mpsc::channel(1);
        {
            let content = UNMutableNotificationContent::new();
            content.setTitle(&NSString::from_str(title));
            content.setBody(&NSString::from_str(body));
            let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
                &NSString::from_str(&Uuid::new_v4().to_string()),
                &content,
                None,
            );
            UNUserNotificationCenter::currentNotificationCenter()
                .addNotificationRequest_withCompletionHandler(
                    &request,
                    Some(&RcBlock::new(move |error: *mut NSError| {
                        let _ = tx.try_send(callback_result(error));
                    })),
                );
        }
        delivery
            .recv()
            .await
            .ok_or("notification delivery interrupted")??;
        Ok(())
    }
}
