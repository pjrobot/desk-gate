//! The tray icon and its menu. The menu alone is enough to use the app.

use std::sync::Mutex;

use desk_gate::clock::{self, SystemZone};
use desk_gate::decide::Mode;
use desk_gate::protocol::Request;
use tauri::image::Image;
use tauri::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tauri::tray::{TrayIcon, TrayIconBuilder};
use tauri::{AppHandle, Manager, Wry};

use crate::gate::{Gate, TrayState};
use crate::menu_text::{MenuText, menu_text};

const TRAY_ID: &str = "desk-gate";

/// The menu's offers, and what each asks of the daemon.
const OFFERS: [(&str, &str, Request); 6] = [
    ("allow-30m", "Allow for 30 minutes", allow(Some(30 * 60))),
    ("allow-1h", "Allow for 1 hour", allow(Some(60 * 60))),
    ("allow-4h", "Allow for 4 hours", allow(Some(4 * 60 * 60))),
    ("allow", "Allow until I say", allow(None)),
    (
        "block",
        "Block until I say",
        Request::Override {
            mode: Mode::Block,
            seconds: None,
        },
    ),
    ("auto", "Back to automatic", Request::Auto),
];
const AUTO: &str = "auto";
const OPEN: &str = "open";
const QUIT: &str = "quit";

const fn allow(seconds: Option<u64>) -> Request {
    Request::Override {
        mode: Mode::Allow,
        seconds,
    }
}

fn picture(state: TrayState) -> &'static [u8] {
    match state {
        TrayState::Allowed => include_bytes!("../icons/tray/allowed.png"),
        TrayState::Blocked => include_bytes!("../icons/tray/blocked.png"),
        TrayState::Safety => include_bytes!("../icons/tray/safety.png"),
        TrayState::OverrideAllow => include_bytes!("../icons/tray/override_allow.png"),
        TrayState::OverrideBlock => include_bytes!("../icons/tray/override_block.png"),
        TrayState::Unreachable => include_bytes!("../icons/tray/unreachable.png"),
    }
}

/// The tray's parts, and what they last showed, so that only a change is
/// sent to the desktop.
pub struct Tray {
    icon: TrayIcon<Wry>,
    status: MenuItem<Wry>,
    mode: MenuItem<Wry>,
    offers: Vec<(&'static str, MenuItem<Wry>)>,
    shown: Mutex<Option<(TrayState, MenuText)>>,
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
    let open = MenuItem::with_id(app, OPEN, "Open desk-gate", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, QUIT, "Quit", true, None::<&str>)?;

    let menu = Menu::new(app)?;
    menu.append(&status)?;
    menu.append(&mode)?;
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    for (id, item) in &offers {
        // "Block" and "Back to automatic" are set apart from the allows.
        if *id == "block" {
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
        .show_menu_on_left_click(true)
        .on_menu_event(on_menu_event)
        .build(app)?;

    app.manage(Tray {
        icon,
        status,
        mode,
        offers,
        shown: Mutex::new(None),
    });
    Ok(())
}

fn on_menu_event(app: &AppHandle, event: MenuEvent) {
    let id = event.id().as_ref();
    match id {
        OPEN => crate::window::show(app),
        QUIT => app.exit(0),
        _ => {
            let Some((_, _, request)) = OFFERS.iter().find(|(offer, _, _)| *offer == id) else {
                return;
            };
            // The daemon may take a few seconds to act: not on this thread,
            // which draws the menu.
            let app = app.clone();
            let request = request.clone();
            std::thread::spawn(move || {
                let outcome = crate::steer(&app, &request);
                if let Some(error) = outcome.error {
                    // The menu has nowhere to say why, so the window does.
                    crate::window::show(&app);
                    crate::announce_failure(&app, &error);
                }
            });
        }
    }
}

/// Shows `gate` in the tray: the picture, the tooltip, and the menu's lines.
pub fn render(app: &AppHandle, gate: Option<&Gate>) {
    let Some(tray) = app.try_state::<Tray>() else {
        return;
    };
    let state = gate.map_or(TrayState::Unreachable, Gate::tray_state);
    let text = menu_text(gate, clock::now(), &SystemZone::new());
    let mut shown = tray
        .shown
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let (state_before, text_before) = match shown.as_ref() {
        Some((state, text)) => (Some(*state), Some(text)),
        None => (None, None),
    };
    // A failure to draw is not worth stopping for: the next look tries again.
    if state_before != Some(state)
        && let Ok(image) = Image::from_bytes(picture(state))
    {
        let _ = tray.icon.set_icon(Some(image));
    }
    if text_before != Some(&text) {
        let tooltip = gate.map_or("desk-gate", Gate::status_line);
        let _ = tray.icon.set_tooltip(Some(tooltip));
        let _ = tray.status.set_text(&text.status);
        let _ = tray.mode.set_text(&text.mode);
        for (id, item) in &tray.offers {
            let _ = item.set_enabled(if *id == AUTO {
                text.can_go_automatic
            } else {
                text.can_override
            });
        }
    }
    *shown = Some((state, text));
}
