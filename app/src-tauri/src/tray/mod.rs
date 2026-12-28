//! The tray icon and its menu. The menu alone is enough to use the app.
//!
//! What the tray shows is decided here, once. Drawing it is a backend's job:
//! [`sni`] on Linux, where the app is a StatusNotifierItem on the session bus
//! itself, and [`native`] (Tauri's tray icon) on Windows and macOS.

pub mod native;
#[cfg(target_os = "linux")]
pub mod sni;

use std::sync::Mutex;

use desk_gate::clock::{self, SystemZone};
use desk_gate::decide::Mode;
use desk_gate::protocol::Request;
use tauri::{AppHandle, Manager};

use crate::gate::{Gate, TrayState};
use crate::menu_text::{MenuText, menu_text};

pub(crate) const TRAY_ID: &str = "desk-gate-tray";

/// The menu's offers, and what each asks of the daemon.
pub(crate) static OFFERS: [(&str, &str, Request); 6] = [
    ("allow-30m", "Allow for 30 minutes", allow(Some(30 * 60))),
    ("allow-1h", "Allow for 1 hour", allow(Some(60 * 60))),
    ("allow-4h", "Allow for 4 hours", allow(Some(4 * 60 * 60))),
    ("allow", "Allow until I say", allow(None)),
    (
        BLOCK,
        "Block until I say",
        Request::Override {
            mode: Mode::Block,
            seconds: None,
        },
    ),
    (AUTO, "Back to automatic", Request::Auto),
];
/// "Block" and "Back to automatic" are set apart from the allows.
pub(crate) const BLOCK: &str = "block";
pub(crate) const AUTO: &str = "auto";
pub(crate) const OPEN: &str = "open";
pub(crate) const OPEN_LABEL: &str = "Open desk-gate";
pub(crate) const QUIT: &str = "quit";
pub(crate) const QUIT_LABEL: &str = "Quit";

const fn allow(seconds: Option<u64>) -> Request {
    Request::Override {
        mode: Mode::Allow,
        seconds,
    }
}

/// A state's PNG in each size there is, smallest first. They are drawn for
/// their size, so a tray that finds its own among them need not scale.
macro_rules! sizes {
    ($state:literal) => {
        [
            include_bytes!(concat!("../../icons/tray/", $state, "-22.png")),
            include_bytes!(concat!("../../icons/tray/", $state, "-24.png")),
            include_bytes!(concat!("../../icons/tray/", $state, "-32.png")),
            include_bytes!(concat!("../../icons/tray/", $state, "-44.png")),
            include_bytes!(concat!("../../icons/tray/", $state, "-48.png")),
            include_bytes!(concat!("../../icons/tray/", $state, "-64.png")),
        ]
    };
}

/// The picture for a state, as PNGs of [`SIDES`] pixels square.
pub(crate) fn pictures(state: TrayState) -> [&'static [u8]; SIDES.len()] {
    match state {
        TrayState::Allowed => sizes!("allowed"),
        TrayState::Blocked => sizes!("blocked"),
        TrayState::Safety => sizes!("safety"),
        TrayState::OverrideAllow => sizes!("override_allow"),
        TrayState::OverrideBlock => sizes!("override_block"),
        TrayState::Unreachable => sizes!("unreachable"),
    }
}
pub(crate) const SIDES: [u32; 6] = [22, 24, 32, 44, 48, 64];

/// The one picture for a tray that takes only one, to scale as it likes.
pub(crate) fn picture(state: TrayState) -> &'static [u8] {
    pictures(state)[SIDES.len() - 1]
}

/// Everything the tray shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    pub state: TrayState,
    /// The sentence `desk-gate status` prints: what hovering shows.
    pub tooltip: String,
    pub text: MenuText,
}

impl Shown {
    pub fn of(gate: Option<&Gate>, now: u64, time: &dyn clock::LocalTime) -> Self {
        Self {
            state: gate.map_or(TrayState::Unreachable, Gate::tray_state),
            tooltip: gate.map_or("desk-gate", Gate::status_line).to_string(),
            text: menu_text(gate, now, time),
        }
    }

    /// Whether the menu entry `id` can be chosen.
    pub fn offers(&self, id: &str) -> bool {
        if id == AUTO {
            self.text.can_go_automatic
        } else {
            self.text.can_override
        }
    }
}

/// One row of the menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    /// Something to read.
    Line(String),
    Separator,
    /// Something to choose.
    Choice {
        id: &'static str,
        label: &'static str,
        enabled: bool,
    },
}

impl Shown {
    /// The menu, top to bottom.
    pub fn menu(&self) -> Vec<Entry> {
        let mut menu = vec![
            Entry::Line(self.text.status.clone()),
            Entry::Line(self.text.mode.clone()),
            Entry::Separator,
        ];
        for (id, label, _) in &OFFERS {
            if *id == BLOCK {
                menu.push(Entry::Separator);
            }
            menu.push(Entry::Choice {
                id,
                label,
                enabled: self.offers(id),
            });
        }
        menu.push(Entry::Separator);
        for (id, label) in [(OPEN, OPEN_LABEL), (QUIT, QUIT_LABEL)] {
            menu.push(Entry::Choice {
                id,
                label,
                enabled: true,
            });
        }
        menu
    }
}

/// What the tray last showed, so that only a change is sent to the desktop.
struct Last(Mutex<Option<Shown>>);

/// Something chosen from the menu.
pub(crate) fn dispatch(app: &AppHandle, id: &str) {
    match id {
        OPEN => crate::window::show(app),
        QUIT => app.exit(0),
        _ => {
            let Some((_, _, request)) = OFFERS.iter().find(|(offer, _, _)| *offer == id) else {
                return;
            };
            // The daemon may take a few seconds to act: not on the thread
            // that draws the menu.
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

pub fn build(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    app.manage(Last(Mutex::new(None)));
    #[cfg(target_os = "linux")]
    sni::build(app)?;
    #[cfg(not(target_os = "linux"))]
    native::build(app)?;
    Ok(())
}

/// Shows `gate` in the tray: the picture, the tooltip, and the menu's lines.
pub fn render(app: &AppHandle, gate: Option<&Gate>) {
    let Some(last) = app.try_state::<Last>() else {
        return;
    };
    let shown = Shown::of(gate, clock::now(), &SystemZone::new());
    let mut last = last
        .0
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if last.as_ref() == Some(&shown) {
        return;
    }
    #[cfg(target_os = "linux")]
    sni::show(app, &shown);
    #[cfg(not(target_os = "linux"))]
    native::show(app, &shown, last.as_ref());
    *last = Some(shown);
}

#[cfg(test)]
mod tests {
    use desk_gate::clock::Utc;

    use super::*;
    use crate::gate::tests::{NOW, gate, unreachable};
    use crate::transport::TransportError;

    #[test]
    fn hovering_shows_the_sentence_status_prints() {
        let shown = Shown::of(Some(&gate("blocked", "session 2 in use")), NOW, &Utc);
        assert_eq!(
            shown.tooltip,
            "desk-gate: clients (192.0.2.10 ci-runner) blocked since Mon 09:12 - session 2 in use"
        );
        assert_eq!(shown.state, TrayState::Blocked);
        assert!(shown.offers("allow-30m") && shown.offers(BLOCK) && !shown.offers(AUTO));
    }

    #[test]
    fn out_of_reach_nothing_is_offered() {
        let shown = Shown::of(Some(&unreachable(TransportError::NotRunning)), NOW, &Utc);
        assert_eq!(shown.tooltip, desk_gate::state::NOT_RUNNING);
        assert!(OFFERS.iter().all(|(id, _, _)| !shown.offers(id)));
        let first = Shown::of(None, NOW, &Utc);
        assert_eq!(first.tooltip, "desk-gate");
        assert_eq!(first.state, TrayState::Unreachable);
    }

    #[test]
    fn the_menu_is_the_two_lines_the_offers_open_and_quit() {
        let shown = Shown::of(Some(&gate("blocked", "session 2 in use")), NOW, &Utc);
        let rows: Vec<String> = shown
            .menu()
            .into_iter()
            .map(|entry| match entry {
                Entry::Line(text) => format!("  {text}"),
                Entry::Separator => "---".to_string(),
                Entry::Choice { label, enabled, .. } => {
                    format!("{} {label}", if enabled { "+" } else { "-" })
                }
            })
            .collect();
        assert_eq!(
            rows,
            [
                "  clients (192.0.2.10 ci-runner) blocked since Mon 09:12 - session 2 in use",
                "  Automatic",
                "---",
                "+ Allow for 30 minutes",
                "+ Allow for 1 hour",
                "+ Allow for 4 hours",
                "+ Allow until I say",
                "---",
                "+ Block until I say",
                "- Back to automatic",
                "---",
                "+ Open desk-gate",
                "+ Quit",
            ]
        );
    }

    #[test]
    fn every_offer_has_its_own_id() {
        let mut ids: Vec<&str> = OFFERS.iter().map(|(id, _, _)| *id).collect();
        ids.extend([OPEN, QUIT]);
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), OFFERS.len() + 2);
    }
}
