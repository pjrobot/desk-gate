//! The one window: shown from the tray, and hidden, not closed, when the
//! person closes it.

use std::sync::atomic::{AtomicBool, Ordering};

use tauri::{AppHandle, Manager};

pub const LABEL: &str = "main";

/// Whether the window is on screen, which sets how often the daemon is asked.
#[derive(Default)]
pub struct Visible(AtomicBool);

impl Visible {
    pub fn get(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

fn set_visible(app: &AppHandle, visible: bool) {
    if let Some(flag) = app.try_state::<Visible>() {
        flag.0.store(visible, Ordering::Relaxed);
    }
}

pub fn show(app: &AppHandle) {
    let Some(window) = app.get_webview_window(LABEL) else {
        return;
    };
    let _ = window.unminimize();
    let _ = window.show();
    let _ = window.set_focus();
    set_visible(app, true);
    // What it shows should be fresh, not up to a slow poll old.
    crate::poller::kick(app);
}

pub fn hide(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.hide();
    }
    set_visible(app, false);
}
