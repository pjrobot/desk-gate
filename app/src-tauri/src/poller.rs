//! Keeps the app's view of the gate current by asking the daemon for its
//! status: every couple of seconds while the window is open, less often
//! while only the tray shows it.
//!
//! The protocol has no way to be told of a change, so this is a poll. Each
//! look is one short-lived connection.

use std::sync::Mutex;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::Duration;

use desk_gate::clock::{self, SystemZone};
use desk_gate::protocol::Request;
use tauri::{AppHandle, Manager};

use crate::gate::Gate;
use crate::window::Visible;
use crate::{publish, transport};

const WHILE_OPEN: Duration = Duration::from_secs(2);
const WHILE_HIDDEN: Duration = Duration::from_secs(10);

/// Wakes the poller before its time.
pub struct Kick(Mutex<Sender<()>>);

pub fn kick(app: &AppHandle) {
    if let Some(kick) = app.try_state::<Kick>() {
        let _ = kick
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .send(());
    }
}

/// One look at the gate.
pub fn look() -> Gate {
    let endpoint = transport::endpoint();
    Gate::from_answer(
        transport::ask(&endpoint, &Request::Status),
        &endpoint,
        &SystemZone::new(),
    )
}

pub fn spawn(app: &AppHandle) -> std::io::Result<()> {
    let (sender, woken) = mpsc::channel();
    app.manage(Kick(Mutex::new(sender)));
    let app = app.clone();
    std::thread::Builder::new()
        .name("poller".to_string())
        .spawn(move || {
            loop {
                publish(&app, look(), clock::now());
                let open = app.try_state::<Visible>().is_some_and(|v| v.get());
                let wait = if open { WHILE_OPEN } else { WHILE_HIDDEN };
                match woken.recv_timeout(wait) {
                    Ok(()) | Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
                // Several kicks at once are one look.
                while woken.try_recv().is_ok() {}
            }
        })?;
    Ok(())
}
