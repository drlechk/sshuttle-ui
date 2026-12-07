//! Dedicated menu bar artwork. The transparent badge shares the portal's canvas.
use tauri::{image::Image, tray::TrayIcon};

use crate::error::AppResult;

#[cfg(any(target_os = "macos", windows))]
const PORTAL: &[u8] = if cfg!(standard_edition) {
    include_bytes!("../../icons/standard/tray/portal-color.png")
} else {
    include_bytes!("../../icons/tray/portal-color.png")
};
#[cfg(not(any(target_os = "macos", windows)))]
const PORTAL: &[u8] = if cfg!(standard_edition) {
    include_bytes!("../../icons/standard/tray/portal.png")
} else {
    include_bytes!("../../icons/tray/portal.png")
};
const BADGE: &[u8] = include_bytes!("../../icons/tray/badge.png");

pub fn default_icon() -> tauri::Result<Image<'static>> {
    Image::from_bytes(PORTAL)
}

pub fn set_connected(tray: &TrayIcon, connected: bool) -> AppResult<()> {
    let icon = if connected {
        connected_icon()?
    } else {
        default_icon()?
    };
    tray.set_icon_with_as_template(Some(icon), false)?;
    Ok(())
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_bar_art_has_a_transparent_retina_canvas() {
        let portal = default_icon().unwrap();
        assert_eq!((portal.width(), portal.height()), (72, 72));
        assert_eq!(portal.rgba()[3], 0);
        #[cfg(not(any(target_os = "macos", windows)))]
        // The unfilled silhouette leaves the tunnel mouth open.
        assert_eq!(portal.rgba()[(36 * 72 + 36) * 4 + 3], 0);
        let badge = image::load_from_memory(BADGE).unwrap().to_rgba8();
        assert_eq!(badge.dimensions(), (72, 72));
        assert!(badge.rows().take(35).flatten().all(|pixel| pixel[3] == 0));
    }

    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn color_tray_keeps_the_brand_colors_in_both_connection_states() {
        for icon in [default_icon().unwrap(), connected_icon().unwrap()] {
            for color in [[255, 149, 102, 255], [36, 32, 29, 255]] {
                assert!(icon.rgba().chunks_exact(4).any(|pixel| pixel == color));
            }
        }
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
