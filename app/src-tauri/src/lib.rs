//! The desk-gate tray app: shows the gate's state and lets the person at the
//! desk override it.
//!
//! It is a client of the daemon and nothing more. It holds no privileges and
//! never touches the firewall; it asks the daemon over the same socket as the
//! CLI, and the daemon decides what this user may do. A refusal is shown in
//! the daemon's own words.
//!
//! - [`transport`]: the one place that knows how the daemon is reached.
//! - [`gate`]: what the app knows about the gate, as plain values.
//! - [`settings`]: the daemon's settings, and changing them.
//! - [`check`]: looking for what keeps a client from its answer.
//! - [`login`]: starting with the session.
//! - [`menu_text`]: the words in the tray's menu.
//! - [`tray`], [`window`], [`poller`]: the parts that touch the desktop.

pub mod check;
pub mod gate;
pub mod login;
pub mod menu_text;
pub mod poller;
pub mod settings;
pub mod transport;
pub mod tray;
pub mod window;

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use desk_gate::clients::{self, Account, Machine};
use desk_gate::clock::{self, SystemZone};
use desk_gate::decide::Mode;
use desk_gate::platform;
use desk_gate::protocol::Request;
use desk_gate::services::{self, Candidate};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};

use crate::gate::{AppState, Gate, Shared};

/// Passed by the login entry, so that starting with the session shows only
/// the tray.
pub const HIDDEN_ARG: &str = "--hidden";

/// The window is told of every change with this event, carrying an
/// [`AppState`].
const CHANGED: &str = "gate-changed";
/// An override asked for from the tray menu was not carried out; carries the
/// reason as text.
const ACTION_FAILED: &str = "action-failed";

/// What the window may ask of the gate: an override or its end. The settings
/// are [`settings::Change`].
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Action {
    Override { mode: Mode, seconds: Option<u64> },
    Auto,
}

impl From<Action> for Request {
    fn from(action: Action) -> Self {
        match action {
            Action::Override { mode, seconds } => Request::Override { mode, seconds },
            Action::Auto => Request::Auto,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Outcome {
    /// Why it was not done: the daemon's refusal as it worded it, or why the
    /// daemon could not be asked.
    pub error: Option<String>,
    pub state: AppState,
}

#[derive(Debug, Clone, Serialize)]
pub struct AppInfo {
    pub version: &'static str,
    pub socket: String,
}

/// Records a look at the gate, and shows it wherever it is shown.
pub(crate) fn publish(app: &AppHandle, gate: Gate, now: u64) {
    let shared = app.state::<Arc<Shared>>();
    let changed = shared.observe(gate, now);
    let state = shared.snapshot();
    // The menu counts down an override, so it is redrawn on every look; it
    // sends the desktop only what differs.
    tray::render(app, state.gate.as_ref());
    if changed {
        let _ = app.emit(CHANGED, state);
    }
}

pub(crate) fn announce_failure(app: &AppHandle, error: &str) {
    let _ = app.emit(ACTION_FAILED, error);
}

/// Asks the daemon for an override or its end, and takes its answer as the
/// newest look at the gate.
pub(crate) fn steer(app: &AppHandle, request: &Request) -> Outcome {
    let endpoint = transport::endpoint();
    let answer = transport::ask(&endpoint, request);
    let error = match &answer {
        Ok(response) if response.ok => None,
        // The daemon's refusal, as it is.
        Ok(response) => Some(
            response
                .error
                .clone()
                .unwrap_or_else(|| "the daemon gave no answer".to_string()),
        ),
        Err(_) => {
            let gate = Gate::from_answer(answer.clone(), &endpoint, &SystemZone::new());
            Some(gate.status_line().to_string())
        }
    };
    match answer {
        // A refusal says nothing about the gate: look again instead.
        Ok(response) if !response.ok => poller::kick(app),
        answer => publish(
            app,
            Gate::from_answer(answer, &endpoint, &SystemZone::new()),
            clock::now(),
        ),
    }
    Outcome {
        error,
        state: app.state::<Arc<Shared>>().snapshot(),
    }
}

#[tauri::command]
fn app_state(shared: State<'_, Arc<Shared>>) -> AppState {
    shared.snapshot()
}

// `async` moves it off the main thread: the daemon may take a few seconds.
#[tauri::command(async)]
fn act(app: AppHandle, action: Action) -> Outcome {
    steer(&app, &action.into())
}

#[tauri::command(async)]
fn settings() -> settings::Answer {
    settings::read()
}

#[tauri::command(async)]
fn change_settings(app: AppHandle, change: settings::Change) -> settings::Answer {
    let answer = settings::change(change);
    // The status names the clients.
    poller::kick(&app);
    answer
}

/// The ports a known service seems to be listening on, for the window to
/// offer. The app looks for itself: it takes no privileges, and the daemon
/// need not know. Only a hint, so not being able to look is no failure to
/// show.
#[tauri::command(async)]
fn port_candidates() -> Vec<Candidate> {
    services::candidates(&platform::listening_ports().unwrap_or_default())
}

/// Who the window may offer to gate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ClientCandidates {
    pub machines: Vec<Machine>,
    /// Empty where accounts can't be gated.
    pub accounts: Vec<Account>,
}

/// The machines and accounts to offer, `ports` being the gated ones. A hint
/// like the ports, looked for the same way.
#[tauri::command(async)]
fn client_candidates(ports: Vec<u16>) -> ClientCandidates {
    let connections = platform::open_connections().unwrap_or_default();
    let neighbours = platform::neighbours().unwrap_or_default();
    ClientCandidates {
        machines: clients::machines(&connections, &neighbours, &ports),
        #[cfg(target_os = "linux")]
        accounts: clients::accounts(
            &std::fs::read_to_string("/etc/passwd").unwrap_or_default(),
            &connections,
            &ports,
            platform::linux::own_uid(),
        ),
        #[cfg(not(target_os = "linux"))]
        accounts: Vec::new(),
    }
}

/// The names this system can find for `addresses`. Apart from the candidates
/// because a name server can take seconds.
#[tauri::command(async)]
fn names_of(addresses: Vec<IpAddr>) -> BTreeMap<IpAddr, String> {
    clients::names(addresses, Duration::from_secs(2), platform::name_of)
}

#[tauri::command(async)]
fn check_connection() -> check::Report {
    check::run()
}

#[tauri::command]
fn app_info() -> AppInfo {
    AppInfo {
        version: env!("CARGO_PKG_VERSION"),
        socket: transport::endpoint().display().to_string(),
    }
}

#[tauri::command]
fn starts_at_login(app: AppHandle) -> Result<bool, String> {
    login::is_on(&app)
}

#[tauri::command]
fn set_starts_at_login(app: AppHandle, on: bool) -> Result<(), String> {
    login::set(&app, on)
}

pub fn run() {
    let hidden = std::env::args().any(|arg| arg == HIDDEN_ARG);
    let builder = tauri::Builder::default()
        // Started a second time, the app shows the window it already has.
        // That is also the way in on a desktop with no tray. A second login
        // entry shows nothing.
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            if !args.iter().any(|arg| arg == HIDDEN_ARG) {
                window::show(app);
            }
        }));
    #[cfg(not(target_os = "linux"))]
    let builder = builder.plugin(
        tauri_plugin_autostart::Builder::new()
            // The name the installer gives its own login entry
            // (packaging/windows/nfpm.yaml). By default it would be the
            // product's name, and the app would not find that entry.
            .app_name("desk-gate-tray")
            .arg(HIDDEN_ARG)
            .build(),
    );
    builder
        .manage(Arc::new(Shared::default()))
        .manage(window::Visible::default())
        .invoke_handler(tauri::generate_handler![
            app_state,
            act,
            settings,
            change_settings,
            port_candidates,
            client_candidates,
            names_of,
            check_connection,
            app_info,
            starts_at_login,
            set_starts_at_login
        ])
        .on_window_event(|window, event| {
            // Closing the window leaves the app in the tray.
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                window::hide(window.app_handle());
            }
        })
        .setup(move |app| {
            let app = app.handle();
            // On Linux the desktop itself leaves out what was turned off.
            #[cfg(not(target_os = "linux"))]
            if hidden && login::is_on(app) == Ok(false) {
                std::process::exit(0);
            }
            tray::build(app)?;
            poller::spawn(app)?;
            if !hidden {
                window::show(app);
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("the app could not start");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The window's tests read this file, so a field renamed here fails there.
    #[test]
    fn the_window_is_sent_the_candidates_the_fixture_says() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../fixtures/candidates.json");
        let machine = |address: &str, connected| Machine {
            address: address.parse().unwrap(),
            connected,
        };
        let account = |name: &str, connected, service| Account {
            name: name.to_string(),
            connected,
            service,
        };
        let sent = serde_json::json!({
            "ports": services::candidates(&[8080, 8188, 11434].into()),
            "clients": ClientCandidates {
                machines: vec![
                    machine("192.0.2.30", true),
                    machine("192.0.2.20", false),
                    machine("192.0.2.40", false),
                ],
                accounts: vec![
                    account("backup", false, true),
                    account("guest", false, false),
                    account("transcriber", true, true),
                ],
            },
            "names": BTreeMap::from([(
                IpAddr::from([192, 0, 2, 20]),
                "build-box.example",
            )]),
        });
        if std::env::var_os("DESK_GATE_WRITE_FIXTURES").is_some() {
            let text = serde_json::to_string_pretty(&sent).unwrap() + "\n";
            std::fs::write(path, text).unwrap();
        }
        let held = std::fs::read_to_string(path).unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&held).unwrap(),
            sent
        );
    }
}
