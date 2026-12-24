//! The tray through Tauri's own tray icon: Windows and macOS.
//!
//! On Linux Tauri's tray goes through libayatana-appindicator, which shows no
//! tooltip and reports no click on the icon, so Linux uses `sni` instead.
//! This module is still compiled there, unused, so that the checks cover it
//! on the one system CI has.
#![cfg_attr(target_os = "linux", allow(dead_code))]

use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Wry};

use super::{BLOCK, OFFERS, OPEN, OPEN_LABEL, QUIT, QUIT_LABEL, Shown, TRAY_ID, dispatch, picture};
use crate::gate::TrayState;

/// The tray's parts.
struct Parts {
    icon: TrayIcon<Wry>,
    status: MenuItem<Wry>,
    mode: MenuItem<Wry>,
    offers: Vec<(&'static str, MenuItem<Wry>)>,
}

pub fn build(app: &AppHandle) -> tauri::Result<()> {
    let status = MenuItem::new(app, "Asking the daemon…", false, None::<&str>)?;
    let mode = MenuItem::new(app, "Not known yet", false, None::<&str>)?;
    let offers = OFFERS
        .iter()
        .map(|(id, label, _)| {
            Ok((
                *id,
                MenuItem::with_id(app, *id, *label, false, None::<&str>)?,
            ))
        })
        .collect::<tauri::Result<Vec<_>>>()?;
    let open = MenuItem::with_id(app, OPEN, OPEN_LABEL, true, None::<&str>)?;
    let quit = MenuItem::with_id(app, QUIT, QUIT_LABEL, true, None::<&str>)?;

    let menu = Menu::new(app)?;
    menu.append(&status)?;
    menu.append(&mode)?;
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    for (id, item) in &offers {
        if *id == BLOCK {
            menu.append(&PredefinedMenuItem::separator(app)?)?;
        }
        menu.append(item)?;
    }
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    menu.append(&open)?;
    menu.append(&quit)?;

    let icon = TrayIconBuilder::with_id(TRAY_ID)
        .icon(Image::from_bytes(picture(TrayState::Unreachable))?)
        .tooltip("desk-gate")
        .menu(&menu)
        // A left click opens the window; the menu is on the right button.
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| dispatch(app, event.id().as_ref()))
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                crate::window::show(tray.app_handle());
            }
        })
        .build(app)?;

    app.manage(Parts {
        icon,
        status,
        mode,
        offers,
    });
    Ok(())
}

/// Sends the desktop what differs from `before`.
pub fn show(app: &AppHandle, shown: &Shown, before: Option<&Shown>) {
    let Some(parts) = app.try_state::<Parts>() else {
        return;
    };
    // A failure to draw is not worth stopping for: the next change tries again.
    if before.map(|before| before.state) != Some(shown.state)
        && let Ok(image) = Image::from_bytes(picture(shown.state))
    {
        let _ = parts.icon.set_icon(Some(image));
    }
    let _ = parts.icon.set_tooltip(Some(&shown.tooltip));
    let _ = parts.status.set_text(&shown.text.status);
    let _ = parts.mode.set_text(&shown.text.mode);
    for (id, item) in &parts.offers {
        let _ = item.set_enabled(shown.offers(id));
    }
}
