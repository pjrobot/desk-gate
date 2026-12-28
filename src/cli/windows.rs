//! What the `desk-gate` program does on Windows.
//!
//! The commands that talk to the daemon (`status`, `allow`, `block`, `auto`)
//! are the shared ones, over the named pipe. Here are the daemon, which
//! runs as a Windows service or, for trying things, in the foreground of an
//! elevated prompt; the `service` command that registers, starts, stops and
//! removes the service; `load`, `close`, the agent's idle source and
//! `probe`.

use std::io::Write as _;
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use windows_sys::Win32::Foundation::ERROR_FAILED_SERVICE_CONTROLLER_CONNECT;

use super::{CommandHelp, Wake, config_path, fail, misuse, run_dir, run_loop, settings_path};
use crate::clock::{self, SystemZone};
use crate::control::Control;
use crate::daemon::{Backends, Daemon, Settings};
use crate::platform::windows::agents::Agents;
use crate::platform::windows::idle::LastInput;
use crate::platform::windows::sessions::{self, WtsSessions};
use crate::platform::windows::wfp::{self, Keys, WfpEnforcer};
use crate::platform::windows::{
    GlobalMemory, NoGpuFaults, console, data_dir, default_run_dir, identity, log_path, secure,
    service,
};
use crate::platform::{
    BackendError, IdleSource, MemoryProbe, Result, SessionProbe, close_or_reload,
};
use crate::server;
use crate::session::DeskSession;
use crate::settings::{Effective, Store};

/// The settings file `service install` writes when there is none.
const EXAMPLE: &str = include_str!("../../packaging/windows/desk-gate.toml.example");

/// How long `service start` and `service stop` wait for the service.
const SERVICE_WAIT: Duration = Duration::from_secs(60);

/// Past this size the log is set aside at the service's next start.
const LOG_LIMIT: u64 = 1024 * 1024;

/// Where the daemon's lines go: the console in the foreground, the log file
/// when it is a service.
type Say = Arc<dyn Fn(&str) + Send + Sync>;

fn needs_elevation(what: &str) -> Option<ExitCode> {
    match identity::elevated() {
        Ok(true) => None,
        Ok(false) => Some(fail(format!(
            "{what} needs an administrator's rights: run it from an elevated prompt (\"Run as administrator\")"
        ))),
        Err(e) => Some(fail(format!("can't tell who is running this: {e}"))),
    }
}

/// The settings, from the administrator's file and the daemon's own. Each is
/// used only if the system or an administrator owns it: they say who is
/// gated.
fn settings() -> std::result::Result<Store, String> {
    let (file, own) = (config_path(), settings_path());
    for file in [&file, &own] {
        match secure::trusted(file) {
            Ok(Some(owner)) if !owner.trusted => {
                return Err(format!(
                    "{}: it belongs to {}, not to the system or the Administrators group, so an ordinary user may have written it and it is not used. Check what it says, then save it again from an elevated prompt",
                    file.display(),
                    owner.sid
                ));
            }
            Ok(_) => {}
            Err(e) => return Err(format!("{}: {e}", file.display())),
        }
    }
    // Local users are not gated on Windows yet.
    Store::load(file, own, Box::new(identity::resolve), false).map_err(|e| e.to_string())
}

/// Makes the runtime directory, for administrators alone to change: the
/// override lives in it. An override that was there before the directory
/// was the daemon's, and is somebody else's, is not believed.
fn prepare(run: &Path, say: &dyn Fn(&str)) -> std::result::Result<(), String> {
    let made = |dir: &Path| secure::directory(dir).map_err(|e| format!("{}: {e}", dir.display()));
    if run == default_run_dir() {
        made(&data_dir())?;
    } else if let Some(parent) = run.parent() {
        // A runtime directory of someone's choosing (a test's): what is
        // above it is theirs to look after.
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    made(run)?;
    let override_ = run.join("override");
    if let Ok(Some(owner)) = secure::trusted(&override_)
        && !owner.trusted
    {
        match std::fs::remove_file(&override_) {
            Ok(()) => say(&format!(
                "warning: removed {}, which belonged to {} and not to the daemon",
                override_.display(),
                owner.sid
            )),
            Err(e) => {
                return Err(format!(
                    "{} belongs to {} and can't be removed: {e}",
                    override_.display(),
                    owner.sid
                ));
            }
        }
    }
    Ok(())
}

/// The session probe, which also tells the identity module who is at the
/// desk: an administrator there is known to the daemon as themselves.
struct Desk(WtsSessions);

impl SessionProbe for Desk {
    fn desk(&mut self) -> Result<Option<DeskSession>> {
        let desk = self.0.desk();
        identity::at_the_desk(match &desk {
            Ok(Some(desk)) => Some(desk.uid),
            _ => None,
        });
        desk
    }
}

/// The daemon, until it is told to stop or cannot go on.
///
/// `wire` is given the way to wake and to stop the loop, for whatever tells
/// this process to stop (the console, or the service manager). `ticked` is
/// called after every decision, with true for the first: the gate is then
/// in place, the pipe is listening and the state is written.
fn serve(
    say: &Say,
    wire: impl FnOnce(mpsc::Sender<Wake>) -> std::io::Result<()>,
    mut ticked: impl FnMut(bool),
) -> std::result::Result<(), String> {
    let store = settings()?;
    let Effective {
        config,
        gate,
        gated,
        missing,
    } = store.effective();
    // Blocked before anything else, and whatever goes wrong below.
    wfp::install(&gate, Keys::installed())
        .map_err(|e| format!("can't load the firewall filters: {e}"))?;
    for user in missing {
        say(&format!(
            "warning: user '{user}' is not an account here; it is ignored until desk-gate is restarted"
        ));
    }
    if !config.users.is_empty() {
        say(
            "warning: local users are not gated on Windows yet: `users` only stops them overriding the gate",
        );
    }
    if gate.v4.is_empty() && gate.v6.is_empty() {
        say("warning: no sources are configured; nobody is gated");
    }
    let run = run_dir();
    prepare(&run, say.as_ref())?;
    {
        let say = Arc::clone(say);
        crate::daemon::tidy(&run, &mut |line| say(line));
    }

    // The pipe's name is taken before anything is decided: a second daemon
    // stops here, having changed nothing the first relies on.
    let listener = server::bind(&run).map_err(|e| {
        let pipe = server::socket_path(&run);
        // Windows refuses a second first instance of the name.
        if e.kind() == std::io::ErrorKind::PermissionDenied {
            format!(
                "{} is taken: a desk-gate daemon is already running (desk-gate service stop)",
                pipe.display()
            )
        } else {
            format!("{}: {e}", pipe.display())
        }
    })?;

    let (wake, woken) = mpsc::channel();
    let kick: Arc<dyn Fn() + Send + Sync> = {
        let wake = wake.clone();
        Arc::new(move || {
            let _ = wake.send(Wake::Kick);
        })
    };
    let control = Arc::new(Control::new(
        run.clone(),
        config.idle_minutes.saturating_mul(60),
        gated,
    ));
    let enforcer = WfpEnforcer::new(gate, Keys::installed()).map_err(|e| e.to_string())?;
    let limits = config.limits();
    let mut daemon = Daemon::new(
        Backends {
            enforcer,
            session: Desk(WtsSessions),
            memory: GlobalMemory,
            gpu: NoGpuFaults,
        },
        Settings {
            limits,
            drain_seconds: config.drain_seconds,
            heartbeat_seconds: config.heartbeat_minutes.saturating_mul(60),
            clients: config.clients(),
            run: run.clone(),
        },
        Arc::clone(&control),
        Box::new(SystemZone::new()),
        Box::new({
            let say = Arc::clone(say);
            move |line| say(line)
        }),
    )
    .with_store(store);
    daemon
        .start()
        .map_err(|e| format!("can't load the firewall filters: {e}"))?;

    std::thread::Builder::new()
        .name("pipe".to_string())
        .spawn(move || server::serve(&listener, &control, kick))
        .map_err(|e| format!("can't start a thread: {e}"))?;
    wire(wake).map_err(|e| format!("can't listen for a stop: {e}"))?;

    let poll = Duration::from_secs(config.poll_seconds);
    let mut first = true;
    let looped = run_loop(&woken, poll, || {
        daemon.tick(clock::now())?;
        ticked(first);
        first = false;
        Ok::<(), BackendError>(())
    });
    daemon.stop(clock::now());
    looped.map_err(|e| {
        format!("{e}\nStopping. The clients stay blocked: the filters that let them in go with this process.")
    })
}

/// The daemon in the foreground of an elevated prompt, until Ctrl-C or the
/// window closing.
pub(super) fn daemon() -> ExitCode {
    if let Some(refused) = needs_elevation("the daemon changes the firewall, which") {
        return refused;
    }
    let say: Say = Arc::new(|line| println!("{line}"));
    let served = serve(
        &say,
        |wake| {
            let requests = console::stop_requests()?;
            std::thread::Builder::new()
                .name("console".to_string())
                .spawn(move || {
                    if requests.recv().is_ok() {
                        let _ = wake.send(Wake::Stop);
                    }
                })
                .map(|_| ())
        },
        |_| (),
    );
    // A closed window ends the process as soon as its handler lets go.
    console::finished();
    match served {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail(e),
    }
}

/// One line in the service's log, with the time.
fn log(line: &str) {
    let stamp = jiff::ZonedDateTime::now()
        .strftime("%Y-%m-%d %H:%M:%S")
        .to_string();
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path())
    {
        for line in line.lines() {
            let _ = writeln!(file, "{stamp} {line}");
        }
    }
}

/// Sets a long log aside, keeping one old one.
fn rotate_log() {
    let path = log_path();
    if std::fs::metadata(&path).is_ok_and(|log| log.len() > LOG_LIMIT) {
        let _ = std::fs::rename(&path, path.with_extension("log.old"));
    }
}

/// What the service control manager starts: the daemon as a service.
fn service_run() -> ExitCode {
    let ran = service::run(|status, events| {
        // The log's directory, before the first line.
        let _ = secure::directory(&data_dir());
        rotate_log();
        let say: Say = Arc::new(log);
        say(&format!("desk-gate {} starting", crate::VERSION));
        let mut agents = std::env::current_exe().ok().map(Agents::new);
        let served = serve(
            &say,
            |wake| {
                std::thread::Builder::new()
                    .name("service".to_string())
                    .spawn(move || {
                        for event in events {
                            let sent = wake.send(match event {
                                service::Event::Stop => Wake::Stop,
                                // A lock, an unlock, someone coming or
                                // going: decide again now.
                                service::Event::Session(_) => Wake::Kick,
                            });
                            if sent.is_err() || event == service::Event::Stop {
                                return;
                            }
                        }
                    })
                    .map(|_| ())
            },
            |first| {
                if first {
                    // Only now: the filters are loaded, the pipe is
                    // listening and the first verdict is written.
                    status.running();
                }
                if let Some(agents) = &mut agents {
                    agents.tend(say.as_ref());
                }
            },
        );
        if let Some(agents) = &mut agents {
            agents.stop();
        }
        match served {
            Ok(()) => 0,
            Err(e) => {
                say(&format!("failed: {e}"));
                1
            }
        }
    });
    match ran {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) if e.raw_os_error() == Some(ERROR_FAILED_SERVICE_CONTROLLER_CONNECT as i32) => fail(
            "`service run` is what Windows starts the service with, and only Windows can: use `desk-gate service start`, or `desk-gate daemon` to run it in this window",
        ),
        Err(e) => fail(format!("can't run as a service: {e}")),
    }
}

fn service_install() -> ExitCode {
    let program = match std::env::current_exe() {
        Ok(program) => program,
        Err(e) => return fail(format!("can't tell where this program is: {e}")),
    };
    let data = data_dir();
    if let Err(e) = secure::directory(&data) {
        return fail(format!("{}: {e}", data.display()));
    }
    let config = data.join("desk-gate.toml");
    let written = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&config)
        .and_then(|mut file| file.write_all(EXAMPLE.as_bytes()))
    {
        Ok(()) => "written, with every setting at its default",
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => "left as it was",
        Err(e) => return fail(format!("{}: {e}", config.display())),
    };
    let fresh = match service::install(&program) {
        Ok(fresh) => fresh,
        Err(e) => return fail(format!("can't register the service: {e}")),
    };
    println!(
        "desk-gate: the service is {}, not started. It runs\n  {}\nas the local system account at every start of the machine, so keep that file\nwhere only administrators can change it.",
        if fresh {
            "registered"
        } else {
            "registered again"
        },
        program.display()
    );
    println!("Settings: {} ({written})", config.display());
    println!("Next: set `sources` there, then run: desk-gate service start");
    ExitCode::SUCCESS
}

fn service_uninstall() -> ExitCode {
    let was_there = match service::uninstall(SERVICE_WAIT) {
        Ok(was_there) => was_there,
        Err(e) => return fail(format!("can't remove the service: {e}")),
    };
    // Whether or not the service was there: `load` or a daemon in the
    // foreground leaves filters too.
    if let Err(e) = wfp::remove(Keys::installed()) {
        return fail(format!(
            "the service is removed, but desk-gate's firewall filters are not, and they still block the clients: {e}\nRun this again."
        ));
    }
    match wfp::present(Keys::installed()) {
        Ok(left) if left.nothing() => {}
        Ok(left) => {
            return fail(format!(
                "something of desk-gate's is still in the firewall ({left}). Run this again."
            ));
        }
        Err(e) => return fail(format!("can't check the firewall afterwards: {e}")),
    }
    println!(
        "desk-gate: {}; its firewall filters, sublayer and provider are removed.\nNobody is gated any more. {} (your settings and the log) is left.",
        if was_there {
            "the service is stopped and removed"
        } else {
            "there was no service to remove"
        },
        data_dir().display()
    );
    ExitCode::SUCCESS
}

fn service_start() -> ExitCode {
    match service::start(SERVICE_WAIT) {
        Ok(()) => {
            println!("desk-gate: the service is running");
            ExitCode::SUCCESS
        }
        Err(e) => fail(format!(
            "the service did not start: {e}\nIts log is {}",
            log_path().display()
        )),
    }
}

fn service_stop() -> ExitCode {
    match service::stop(SERVICE_WAIT) {
        Ok(true) => println!("desk-gate: the service is stopped; the clients are blocked"),
        Ok(false) => println!("desk-gate: the service was not running; the clients are blocked"),
        Err(e) => return fail(format!("can't stop the service: {e}")),
    }
    ExitCode::SUCCESS
}

/// `desk-gate service ...`.
pub(super) fn service(command: &CommandHelp, arguments: &[String]) -> ExitCode {
    let action: fn() -> ExitCode = match arguments {
        [] => return misuse(command, "say what to do: install, uninstall, start or stop"),
        [action] => match action.as_str() {
            // No rights are asked for here: Windows refuses anyone else.
            "run" => return service_run(),
            "install" => service_install,
            "uninstall" => service_uninstall,
            "start" => service_start,
            "stop" => service_stop,
            other => {
                return misuse(
                    command,
                    format!("'{other}' is not something to do with the service"),
                );
            }
        },
        [_, extra, ..] => return misuse(command, format!("unexpected argument '{extra}'")),
    };
    if let Some(refused) = needs_elevation("changing the service") {
        return refused;
    }
    action()
}

/// Puts the block filters in place, as the settings describe them. They
/// stay until `desk-gate service uninstall`.
pub(super) fn load() -> ExitCode {
    if let Some(refused) = needs_elevation("changing the firewall") {
        return refused;
    }
    let gate = match settings() {
        Ok(store) => store.effective().gate,
        Err(e) => return fail(e),
    };
    match wfp::install(&gate, Keys::installed()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail(e),
    }
}

/// Sees that the block filters are in place, and loads them if they are
/// not. What lets the clients in belongs to the running daemon's process
/// and cannot be taken from here: without a daemon it does not exist.
pub(super) fn close() -> ExitCode {
    if let Some(refused) = needs_elevation("changing the firewall") {
        return refused;
    }
    let gate = match settings() {
        Ok(store) => store.effective().gate,
        Err(e) => return fail(e),
    };
    let drain = Duration::from_secs(gate.drain_seconds);
    let closed = WfpEnforcer::new(gate, Keys::installed()).and_then(|mut enforcer| {
        close_or_reload(&mut enforcer, drain, &|line| eprintln!("desk-gate: {line}"))
    });
    match closed {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail(e),
    }
}

pub(super) fn migrate_config(_: &CommandHelp, _: &[String]) -> ExitCode {
    fail("there is nothing to migrate on Windows: desk-gate 0.1 ran on Linux only")
}

/// The idle source for this session.
pub(super) fn open_idle(threshold: Duration) -> Result<Box<dyn IdleSource>> {
    Ok(Box::new(LastInput::open(threshold)?))
}

/// One directory's owner and access list, for `probe`.
fn show_directory(what: &str, dir: &Path) {
    match secure::describe(dir) {
        Ok(access) => println!("{what}: {} ({access})", dir.display()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            println!("{what}: {} (not there yet)", dir.display());
        }
        Err(e) => println!("{what}: {} (unreadable: {e})", dir.display()),
    }
}

/// Shows what the backends read on this machine, changing nothing.
pub(super) fn probe(command: &CommandHelp, idle_seconds: Option<&String>) -> ExitCode {
    let idle_seconds = match idle_seconds.map(|text| text.parse::<u64>().map_err(|_| text)) {
        Some(Err(text)) => {
            return misuse(
                command,
                format!("'{text}' is not a whole number of seconds"),
            );
        }
        Some(Ok(seconds)) => Some(seconds),
        None => None,
    };
    match settings() {
        Ok(store) => {
            let Effective {
                config, missing, ..
            } = store.effective();
            println!(
                "config: {} and {} (clients: {})",
                config_path().display(),
                settings_path().display(),
                config.clients()
            );
            println!("users not found: {missing:?} (local users are not gated on Windows yet)");
        }
        Err(e) => println!("config: {e}"),
    }
    match identity::elevated() {
        Ok(true) => println!("running as: an administrator (elevated)"),
        Ok(false) => println!("running as: an ordinary user (not elevated)"),
        Err(e) => println!("running as: unknown ({e})"),
    }
    show_directory("settings directory", &data_dir());
    show_directory("runtime directory", &run_dir());
    match service::report() {
        Ok(Some(report)) => println!("service: {}", report.words()),
        Ok(None) => println!("service: not installed"),
        Err(e) => println!("service: unknown ({e})"),
    }
    match wfp::present(Keys::installed()) {
        Ok(present) => println!("firewall: {present}"),
        Err(e) => println!("firewall: unreadable ({e})"),
    }
    match GlobalMemory.available_mib() {
        Ok(mib) => println!("memory: {mib} MiB available"),
        Err(e) => println!("memory: unreadable ({e})"),
    }
    match sessions::sessions() {
        Ok(sessions) => {
            for s in &sessions {
                println!(
                    "session {}: user {} active {} console {} locked {}",
                    s.id,
                    s.user.as_deref().unwrap_or("(none)"),
                    s.active,
                    s.console,
                    s.locked
                );
            }
            match WtsSessions.desk() {
                Ok(Some(desk)) => println!(
                    "desk: session {} (locked {}, foreground {})",
                    desk.id, desk.locked, desk.foreground
                ),
                Ok(None) => println!("desk: nobody is logged in"),
                Err(e) => println!("desk: unreadable ({e})"),
            }
        }
        Err(e) => println!("sessions: unreadable ({e})"),
    }
    println!("GPU faults: not watched for on Windows");
    let Some(seconds) = idle_seconds else {
        println!("idle: not tried (give a number of seconds, in your own session, to try it)");
        return ExitCode::SUCCESS;
    };
    let threshold = Duration::from_secs(seconds.max(1));
    match open_idle(threshold) {
        Ok(mut source) => {
            println!(
                "idle: {} opened; watching for {}s with a {}s threshold",
                source.name(),
                seconds * 3,
                seconds
            );
            let until = std::time::Instant::now() + threshold * 3;
            loop {
                let left = until.saturating_duration_since(std::time::Instant::now());
                if left.is_zero() {
                    break;
                }
                match source.wait(left) {
                    Ok(idle) => println!("idle: {}", if idle { "idle" } else { "in use" }),
                    Err(e) => {
                        println!("idle: the source failed ({e})");
                        break;
                    }
                }
            }
        }
        Err(e) => println!("idle: {e}"),
    }
    ExitCode::SUCCESS
}

/// The real program, as a daemon in the foreground and as the real service,
/// on a machine these tests may change: they register the service under
/// its real name, use `C:\ProgramData\desk-gate` and add the real filters.
/// So they run only where `DESK_GATE_TEST_SERVICE=required` says they may
/// (CI's throwaway runner), and refuse a machine that has desk-gate
/// installed.
#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::process::{Command, Output};
    use std::sync::Mutex;
    use std::time::Instant;

    use super::*;
    use crate::platform::windows::process::{self, As};
    use crate::platform::windows::wfp::tests::{
        GATED, OTHER, connect, echo_server, echoes, reaches,
    };

    /// One at a time: they share the installed filters' keys.
    static MACHINE: Mutex<()> = Mutex::new(());

    fn allowed_here(test: &str) -> bool {
        if std::env::var_os("DESK_GATE_TEST_SERVICE").is_some_and(|v| v == "required") {
            assert!(
                identity::elevated().unwrap(),
                "{test}: the service tests need an elevated process"
            );
            return true;
        }
        crate::skipped(
            test,
            "it changes the machine: set DESK_GATE_TEST_SERVICE=required where desk-gate is not installed",
        );
        false
    }

    fn text(bytes: &[u8]) -> String {
        String::from_utf8_lossy(bytes).into_owned()
    }

    /// Runs the program and shows what it said.
    fn gate(program: &Path, arguments: &[&str], environment: &[(&str, &str)]) -> Output {
        let output = Command::new(program)
            .args(arguments)
            .envs(environment.iter().copied())
            .output()
            .unwrap();
        eprintln!(
            "NOTE desk-gate {} -> {:?}\n{}{}",
            arguments.join(" "),
            output.status.code(),
            text(&output.stdout),
            text(&output.stderr)
        );
        output
    }

    fn eventually(what: &str, limit: Duration, mut done: impl FnMut() -> bool) {
        let since = Instant::now();
        while !done() {
            assert!(since.elapsed() < limit, "{what}: not after {limit:?}");
            std::thread::sleep(Duration::from_millis(100));
        }
        eprintln!("NOTE {what}: after {:?}", since.elapsed());
    }

    fn settings_for(port: u16, poll: u64) -> String {
        format!(
            "ports = [{port}]\nsources = [\"127.0.0.2\"]\npoll_seconds = {poll}\nopen_ttl = {}\ndrain_seconds = 3\nidle_minutes = 1\nheartbeat_minutes = 0\n",
            poll * 3 + 4
        )
    }

    /// Takes everything the foreground test made away again, passed or
    /// failed.
    struct Foreground(PathBuf);

    impl Drop for Foreground {
        fn drop(&mut self) {
            if let Err(e) = wfp::remove(Keys::installed()) {
                eprintln!("NOTE could not remove the filters: {e}");
            }
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_daemon_in_the_foreground_gates_and_stops_on_ctrl_break() {
        let test = "the_daemon_in_the_foreground_gates_and_stops_on_ctrl_break";
        if !allowed_here(test) {
            return;
        }
        let _machine = MACHINE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        assert_eq!(
            service::report().unwrap(),
            None,
            "desk-gate is installed here"
        );
        let program = process::program().unwrap();
        let base = std::env::temp_dir().join(format!("desk-gate-fg-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let _tidy = Foreground(base.clone());
        let port = echo_server("127.0.0.1").unwrap();
        let config = base.join("desk-gate.toml");
        std::fs::write(&config, settings_for(port, 2)).unwrap();
        // The daemon makes its runtime directory itself.
        let run = base.join("run");
        let (run_text, config_text) = (
            run.to_string_lossy().into_owned(),
            config.to_string_lossy().into_owned(),
        );
        let environment = [
            ("DESK_GATE_RUN", run_text.as_str()),
            ("DESK_GATE_CONFIG", config_text.as_str()),
        ];
        assert!(reaches(GATED, port), "gated before anything was loaded");

        let daemon = process::spawn(&program, &["daemon"], &environment, As::Itself, true).unwrap();
        let since = Instant::now();
        while !gate(&program, &["status"], &environment).status.success() {
            assert!(
                since.elapsed() < Duration::from_secs(30)
                    && daemon.wait(Duration::ZERO).unwrap().is_none(),
                "the daemon did not come up; it said:\n{}",
                daemon.said()
            );
            std::thread::sleep(Duration::from_millis(200));
        }
        // The runtime directory is the daemon's own.
        let access = secure::describe(&run).unwrap();
        eprintln!("NOTE the daemon's runtime directory reads back as {access}");
        assert!(secure::owner(&run).unwrap().trusted, "{access}");
        assert!(access.contains("(A;OICI;FA;;;BA)"), "{access}");
        assert!(run.join("state").is_file());

        assert!(gate(&program, &["block"], &environment).status.success());
        assert!(!reaches(GATED, port));
        assert!(reaches(OTHER, port));
        let allowed = gate(&program, &["allow"], &environment);
        assert!(text(&allowed.stdout).contains("allowed"), "{allowed:?}");
        assert!(reaches(GATED, port));
        // A second daemon is turned away, and the first is not disturbed.
        let second = gate(&program, &["daemon"], &environment);
        assert_eq!(second.status.code(), Some(1));
        assert!(
            text(&second.stderr).contains("already running"),
            "{second:?}"
        );
        assert!(reaches(GATED, port));

        // Ctrl-Break, as a person at the window would give it.
        if let Err(e) = daemon.send_break() {
            assert!(
                std::env::var_os("DESK_GATE_TEST_CTRL_BREAK").is_none_or(|v| v != "required"),
                "can't send Ctrl-Break here: {e}"
            );
            crate::skipped(
                test,
                &format!("the stop on Ctrl-Break: can't send it here ({e})"),
            );
            return;
        }
        let code = daemon.wait(Duration::from_secs(20)).unwrap();
        eprintln!(
            "NOTE the daemon ended with {code:?} and said:\n{}",
            daemon.said()
        );
        assert_eq!(code, Some(0), "it did not stop on Ctrl-Break");
        assert!(daemon.said().contains("clients blocked: watcher stopped"));
        let state = std::fs::read_to_string(run.join("state")).unwrap();
        assert!(
            state.starts_with("blocked ") && state.contains("watcher stopped"),
            "{state}"
        );
        assert!(!reaches(GATED, port), "stopped, and the gate is open");
        assert!(reaches(OTHER, port));
        let left = wfp::present(Keys::installed()).unwrap();
        assert_eq!((left.blocking, left.permitting), (2, 0), "{left}");
    }

    /// Removes the service, the filters and the directory, passed or failed.
    struct Installed(PathBuf);

    impl Drop for Installed {
        fn drop(&mut self) {
            let log = std::fs::read_to_string(log_path()).unwrap_or_default();
            eprintln!("NOTE the service's log:\n{log}");
            let _ = gate(&self.0, &["service", "uninstall"], &[]);
            if let Err(e) = wfp::remove(Keys::installed()) {
                eprintln!("NOTE could not remove the filters: {e}");
            }
            let _ = std::fs::remove_dir_all(data_dir());
        }
    }

    fn status_of(program: &Path) -> (Option<i32>, String) {
        let output = gate(program, &["status"], &[]);
        (output.status.code(), text(&output.stdout))
    }

    /// How many `desk-gate.exe` processes there are.
    fn programs_running() -> usize {
        let listed = Command::new("tasklist")
            .args(["/FI", "IMAGENAME eq desk-gate.exe", "/FO", "CSV", "/NH"])
            .output()
            .unwrap();
        text(&listed.stdout)
            .lines()
            .filter(|line| line.starts_with("\"desk-gate.exe\""))
            .count()
    }

    fn reason(program: &Path) -> String {
        let output = Command::new(program).arg("status").output().unwrap();
        text(&output.stdout)
            .trim()
            .rsplit_once(" - ")
            .map(|(_, reason)| reason.to_string())
            .unwrap_or_default()
    }

    /// Whether the service is told at once when a session changes: with a
    /// poll far longer than the wait, the desk's session is disconnected,
    /// as switching user does, and connected again. The verdict's reason
    /// can only follow in time if Windows's notice woke the daemon.
    ///
    /// Disconnecting a session is not something every machine lets a test
    /// do, so unless `DESK_GATE_TEST_SESSION_CHANGE=required` a machine
    /// that will not is a skip, said aloud.
    fn session_change(program: &Path, port: u16) {
        let test = "the_service_from_install_to_uninstall (session change)";
        let required =
            std::env::var_os("DESK_GATE_TEST_SESSION_CHANGE").is_some_and(|v| v == "required");
        let sessions = sessions::sessions().unwrap();
        let Some(desk) = sessions::pick(&sessions) else {
            assert!(!required, "nobody is logged in here");
            crate::skipped(test, "nobody is logged in here");
            return;
        };
        let id = desk.id.to_string();
        std::fs::write(data_dir().join("desk-gate.toml"), settings_for(port, 300)).unwrap();
        assert!(gate(program, &["service", "stop"], &[]).status.success());
        assert!(gate(program, &["service", "start"], &[]).status.success());
        assert!(gate(program, &["auto"], &[]).status.success());
        // Settled: the agent has reported, and nothing else is due for
        // five minutes.
        std::thread::sleep(Duration::from_secs(3));
        let before = reason(program);
        let changed = |from: &str, what: &str| {
            let since = Instant::now();
            loop {
                let now = reason(program);
                if now != from {
                    eprintln!(
                        "NOTE {what}: the reason went from '{from}' to '{now}' after {:?}",
                        since.elapsed()
                    );
                    return Some(now);
                }
                if since.elapsed() > Duration::from_secs(20) {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        };
        let disconnected = Command::new("tsdiscon").arg(&id).output();
        eprintln!("NOTE tsdiscon {id}: {disconnected:?}");
        if !disconnected.is_ok_and(|output| output.status.success()) {
            assert!(!required, "session {id} could not be disconnected");
            crate::skipped(test, "this machine would not disconnect the session");
            return;
        }
        let after = changed(&before, "session disconnected");
        let connected = Command::new("tscon")
            .args([id.as_str(), "/dest:console"])
            .output();
        eprintln!("NOTE tscon {id} /dest:console: {connected:?}");
        let Some(after) = after else {
            assert!(
                !required,
                "the session was disconnected and the daemon did not notice"
            );
            crate::skipped(
                test,
                "disconnecting the session changed nothing the daemon reports",
            );
            return;
        };
        if connected.is_ok_and(|output| output.status.success()) {
            let back = changed(&after, "session connected again");
            assert!(
                back.is_some() || !required,
                "the session came back and the daemon did not notice"
            );
        }
        eprintln!("NOTE sessions afterwards: {:?}", sessions::sessions());
    }

    #[test]
    fn the_service_from_install_to_uninstall() {
        let test = "the_service_from_install_to_uninstall";
        if !allowed_here(test) {
            return;
        }
        let _machine = MACHINE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        assert_eq!(
            service::report().unwrap(),
            None,
            "desk-gate is installed here"
        );
        assert!(!data_dir().exists(), "desk-gate has settings here");
        let program = process::program().unwrap();
        let port = echo_server("127.0.0.1").unwrap();
        let _installed = Installed(program.clone());

        // Installed: registered and stopped, the directory made, the
        // settings written, and nothing in the firewall yet.
        let installed = gate(&program, &["service", "install"], &[]);
        assert!(installed.status.success());
        assert!(service::report().unwrap().unwrap().stopped());
        let access = secure::describe(&data_dir()).unwrap();
        eprintln!("NOTE {} reads back as {access}", data_dir().display());
        assert!(secure::owner(&data_dir()).unwrap().trusted, "{access}");
        assert!(access.contains("(A;OICI;FA;;;BA)"), "{access}");
        let config = data_dir().join("desk-gate.toml");
        assert_eq!(std::fs::read_to_string(&config).unwrap(), EXAMPLE);
        assert!(wfp::present(Keys::installed()).unwrap().nothing());
        assert!(reaches(GATED, port));
        // Installing again keeps the settings.
        std::fs::write(&config, settings_for(port, 2)).unwrap();
        let again = gate(&program, &["service", "install"], &[]);
        assert!(text(&again.stdout).contains("left as it was"), "{again:?}");
        assert_eq!(
            std::fs::read_to_string(&config).unwrap(),
            settings_for(port, 2)
        );

        // Started: the manager must not say "running" before the filters
        // are loaded and the state is written. A watcher looks at the
        // firewall the moment it first sees "running".
        let state_file = default_run_dir().join("state");
        let watcher = std::thread::spawn({
            let state_file = state_file.clone();
            move || {
                let since = Instant::now();
                loop {
                    if service::report().unwrap().is_some_and(|r| r.running()) {
                        return Some((
                            wfp::present(Keys::installed()).unwrap(),
                            state_file.is_file(),
                        ));
                    }
                    if since.elapsed() > Duration::from_secs(90) {
                        return None;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        });
        let started = gate(&program, &["service", "start"], &[]);
        assert!(started.status.success());
        let (loaded, state_written) = watcher.join().unwrap().expect("never seen running");
        eprintln!("NOTE when first seen running: {loaded}; state written: {state_written}");
        assert_eq!(loaded.blocking, 2, "{loaded}");
        assert!(loaded.sublayer && loaded.provider, "{loaded}");
        assert!(state_written);
        let running = service::report().unwrap().unwrap();
        assert!(running.running());

        // It answers over the pipe, to an administrator and to an ordinary
        // user alike.
        let (code, said) = status_of(&program);
        assert_eq!(code, Some(0));
        assert!(
            said.starts_with("desk-gate: clients (127.0.0.2) "),
            "{said}"
        );
        let ordinary = process::spawn(&program, &["status"], &[], As::OrdinaryUser, false).unwrap();
        let code = ordinary.wait(Duration::from_secs(30)).unwrap();
        eprintln!(
            "NOTE status as an ordinary user: {code:?}\n{}",
            ordinary.said()
        );
        assert_eq!(code, Some(0));
        assert!(
            ordinary
                .said()
                .starts_with("desk-gate: clients (127.0.0.2) ")
        );
        let probe = gate(&program, &["probe"], &[]);
        assert!(
            text(&probe.stdout).contains("service: running"),
            "{probe:?}"
        );

        // The gate, driven through the pipe.
        assert!(gate(&program, &["block"], &[]).status.success());
        assert!(!reaches(GATED, port));
        assert!(reaches(OTHER, port));
        let allowed = gate(&program, &["allow"], &[]);
        assert!(text(&allowed.stdout).contains("allowed"), "{allowed:?}");
        assert!(reaches(GATED, port));
        let established = connect(GATED, port).unwrap();
        assert!(echoes(&established));

        // The agent: the service starts one in the session of whoever is
        // logged in, and the desk is then judged by its reports.
        let log = || std::fs::read_to_string(log_path()).unwrap_or_default();
        eventually("an agent was started", Duration::from_secs(20), || {
            log().contains("started the agent in session")
        });
        assert!(gate(&program, &["auto"], &[]).status.success());
        let json = gate(&program, &["status", "--json"], &[]);
        eprintln!("NOTE without an override: {}", text(&json.stdout));

        // Killed outright with the gate open: shut at once, and Windows
        // starts the service again.
        assert!(gate(&program, &["allow"], &[]).status.success());
        assert!(reaches(GATED, port));
        let killed = Command::new("taskkill")
            .args(["/F", "/PID", &running.process.to_string()])
            .output()
            .unwrap();
        assert!(killed.status.success(), "{killed:?}");
        eventually(
            "the gate shut after the kill",
            Duration::from_secs(10),
            || !reaches(GATED, port),
        );
        assert!(
            !echoes(&established),
            "the daemon is dead and its clients talk on"
        );
        eventually(
            "Windows started the service again",
            Duration::from_secs(60),
            || {
                service::report()
                    .unwrap()
                    .is_some_and(|r| r.running() && r.process != running.process)
            },
        );
        // The override was kept, so the gate opens again.
        eventually("the gate opened again", Duration::from_secs(20), || {
            reaches(GATED, port)
        });
        // The dead daemon's agent ends by itself and the new daemon has
        // started its own: the service and one agent, no more.
        eventually("one agent is left", Duration::from_secs(45), || {
            programs_running() == 2
        });

        session_change(&program, port);

        // Stopped: shut, the state says why, and the block is still there.
        let stopped = gate(&program, &["service", "stop"], &[]);
        assert!(stopped.status.success());
        assert!(service::report().unwrap().unwrap().stopped());
        assert!(!reaches(GATED, port), "stopped, and the gate is open");
        assert!(reaches(OTHER, port));
        let (code, said) = status_of(&program);
        assert_eq!(code, Some(1));
        assert!(said.contains("watcher not running"), "{said}");
        let state = std::fs::read_to_string(&state_file).unwrap();
        assert!(
            state.starts_with("blocked ") && state.contains("watcher stopped"),
            "{state}"
        );
        let left = wfp::present(Keys::installed()).unwrap();
        assert_eq!((left.blocking, left.permitting), (2, 0), "{left}");
        // `close` finds the block in place; with it gone, it loads it.
        assert!(gate(&program, &["close"], &[]).status.success());
        wfp::remove(Keys::installed()).unwrap();
        assert!(reaches(GATED, port));
        let closed = gate(&program, &["close"], &[]);
        assert!(closed.status.success());
        assert!(
            text(&closed.stderr).contains("reloading it blocked"),
            "{closed:?}"
        );
        assert!(!reaches(GATED, port));

        // Uninstalled: no service, nothing in the firewall, nobody gated.
        let uninstalled = gate(&program, &["service", "uninstall"], &[]);
        assert!(uninstalled.status.success());
        assert_eq!(service::report().unwrap(), None);
        assert!(wfp::present(Keys::installed()).unwrap().nothing());
        assert!(reaches(GATED, port));
        assert!(config.is_file(), "the settings were removed");
    }
}
