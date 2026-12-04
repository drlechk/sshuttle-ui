//! Dedicated menu bar artwork. The transparent badge shares the portal's canvas.
use tauri::{image::Image, tray::TrayIcon};

use crate::error::AppResult;

const PORTAL: &[u8] = include_bytes!("../../icons/tray/portal.png");
const BADGE: &[u8] = include_bytes!("../../icons/tray/badge.png");

pub fn default_icon() -> tauri::Result<Image<'static>> {
    Image::from_bytes(PORTAL)
}

pub fn set_connected(tray: &TrayIcon, connected: bool) -> AppResult<()> {
    if !connected {
        tray.set_icon_with_as_template(Some(default_icon()?), true)?;
        return Ok(());
    }

    #[cfg(target_os = "macos")]
    return macos::set_connected(tray);

    #[cfg(not(target_os = "macos"))]
    {
        tray.set_icon(Some(connected_icon()?))?;
        Ok(())
    }
}

#[cfg(any(not(target_os = "macos"), test))]
fn connected_icon() -> AppResult<Image<'static>> {
    let mut portal = image::load_from_memory(PORTAL)
        .map_err(anyhow::Error::from)?
        .to_rgba8();
    let badge = image::load_from_memory(BADGE)
        .map_err(anyhow::Error::from)?
        .to_rgba8();
    image::imageops::overlay(&mut portal, &badge, 0, 0);
    let (width, height) = portal.dimensions();
    Ok(Image::new_owned(portal.into_raw(), width, height))
}

#[cfg(target_os = "macos")]
mod macos {
    use block2::RcBlock;
    use objc2::{rc::Retained, runtime::Bool, AnyThread, MainThreadMarker};
    use objc2_app_kit::{NSColor, NSCompositingOperation, NSImage, NSRectFillUsingOperation};
    use objc2_foundation::{NSData, NSRect, NSSize};
    use tauri::tray::TrayIcon;

    use super::{BADGE, PORTAL};
    use crate::error::{AppError, AppResult};

    fn image(bytes: &[u8]) -> AppResult<Retained<NSImage>> {
        NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(bytes))
            .ok_or_else(|| AppError::Other("Invalid menu bar artwork".into()))
    }

    pub(super) fn set_connected(tray: &TrayIcon) -> AppResult<()> {
        tray.with_inner_tray_icon(|inner| -> AppResult<()> {
            let mtm =
                MainThreadMarker::new().expect("Tauri runs tray callbacks on the main thread");
            let button = inner
                .ns_status_item()
                .and_then(|item| item.button(mtm))
                .ok_or_else(|| AppError::Other("Menu bar button unavailable".into()))?;
            // Stats refresh the menu frequently. AppKit already has the dynamic
            // connected image when the button is no longer showing a template.
            if button.image().is_some_and(|image| !image.isTemplate()) {
                return Ok(());
            }
            let portal = image(PORTAL)?;
            let badge = image(BADGE)?;
            // AppKit runs this drawing handler for the destination appearance
            // and backing scale. Only the portal takes the system label color.
            let draw = RcBlock::new(move |rect: NSRect| {
                portal.drawInRect(rect);
                NSColor::labelColor().setFill();
                NSRectFillUsingOperation(rect, NSCompositingOperation::SourceIn);
                badge.drawInRect(rect);
                Bool::YES
            });
            let icon = NSImage::imageWithSize_flipped_drawingHandler(
                NSSize::new(18.0, 18.0),
                false,
                &draw,
            );
            button.setImage(Some(&icon));
            Ok(())
        })?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_bar_art_has_a_transparent_retina_canvas() {
        let portal = default_icon().unwrap();
        assert_eq!((portal.width(), portal.height()), (72, 72));
        assert_eq!(portal.rgba()[3], 0);
        // Keep the tunnel mouth open even at menu bar size.
        assert_eq!(portal.rgba()[(36 * 72 + 36) * 4 + 3], 0);
        let badge = image::load_from_memory(BADGE).unwrap().to_rgba8();
        assert_eq!(badge.dimensions(), (72, 72));
        assert!(badge.rows().take(35).flatten().all(|pixel| pixel[3] == 0));
    }

    #[test]
    fn only_the_connected_symbol_has_a_green_badge() {
        let has_green = |img: &Image<'_>| {
            img.rgba().chunks_exact(4).any(|p| {
                p[3] > 200 && p[1].saturating_sub(p[0]) > 75 && p[1].saturating_sub(p[2]) > 50
            })
        };
        assert!(!has_green(&default_icon().unwrap()));
        assert!(has_green(&connected_icon().unwrap()));
    }
}
