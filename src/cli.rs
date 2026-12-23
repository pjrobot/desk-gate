//! The `desk-gate` program on Linux: the commands a person runs, the daemon
//! and the agent.

use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use crate::agent::{self, Ended};
use crate::clock::{self, LocalTime, SystemZone};
use crate::config::{self, Config};
use crate::control::Control;
use crate::daemon::{Backends, Daemon, Settings};
use crate::decide::{Mode, Verdict};
use crate::duration;
use crate::gpu;
use crate::migrate;
use crate::platform::linux::journal::KernelLog;
use crate::platform::linux::logind::{self, Logind};
use crate::platform::linux::nft::NftEnforcer;
use crate::platform::linux::{ProcMeminfo, idle, own_uid};
use crate::platform::{Enforcer, GpuFaultProbe, MemoryProbe};
use crate::protocol::{Request, Response};
use crate::ruleset::Gate;
use crate::server::{self, Client};
use crate::session;
use crate::state::{NOT_RUNNING, State};

pub const USAGE: &str = "\
desk-gate: keep automated clients (a CI runner, a batch pipeline) off this
machine's GPU services while someone is using the desktop, and let them back
in when it is locked, idle for a while, logged out or switched away.

  desk-gate status            one line: allowed/blocked, and why
  desk-gate allow [DURATION]  let the clients in now, even at the desk
  desk-gate block [DURATION]  keep them out, even when idle or locked
  desk-gate auto              drop the override
  desk-gate daemon            what desk-gate.service runs
  desk-gate agent             what desk-gate-agent.service runs, in your session
  desk-gate load | close      (re)load the firewall table blocked | shut the gate
  desk-gate probe [SECONDS]   show what the daemon and the agent would read
  desk-gate migrate-config [--from CONF] [--to TOML|-] [--force]
                              write the bash version's desk-gate.conf as TOML
  desk-gate --version

DURATION is a number and a unit, or several: 4hours, 90min, '2 hours 30 min'.
With none, the override lasts until `auto` or a reboot.
";

/// The runtime directory. `DESK_GATE_RUN` is for tests only: the systemd
/// unit creates the real one.
fn run_dir() -> PathBuf {
    std::env::var_os("DESK_GATE_RUN").map_or_else(|| PathBuf::from("/run/desk-gate"), PathBuf::from)
}

fn config_path() -> PathBuf {
    std::env::var_os("DESK_GATE_CONFIG")
        .map_or_else(|| PathBuf::from(config::DEFAULT_PATH), PathBuf::from)
}

fn fail(message: impl std::fmt::Display) -> ExitCode {
    eprintln!("desk-gate: {message}");
    ExitCode::FAILURE
}

pub fn main(args: &[String]) -> ExitCode {
    let command = args.first().map_or("status", String::as_str);
    if command == "migrate-config" {
        return migrate_config(&args[1..]);
    }
    match (command, args.len()) {
        ("status", 0 | 1) => status(),
        ("allow", 1 | 2) => set_override(Mode::Allow, args.get(1)),
        ("block", 1 | 2) => set_override(Mode::Block, args.get(1)),
        ("auto", 1) => steer(&Request::Auto),
        ("daemon", 1) => daemon(),
        ("agent", 1) => run_agent(),
        ("load", 1) => enforce(|enforcer| enforcer.load_blocked()),
        ("close", 1) => enforce(|enforcer| {
            // What is left of a drain is not known here; give the full time.
            let drain = enforcer_drain();
            enforcer.close(drain)
        }),
        ("probe", 1 | 2) => probe(args.get(1)),
        ("--version" | "version", 1) => {
            println!("desk-gate {}", crate::VERSION);
            ExitCode::SUCCESS
        }
        _ => {
            eprint!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn print_status(response: Response) -> ExitCode {
    let time = SystemZone::new();
    match response.status {
        Some(status) if response.ok => {
            let state = State {
                verdict: if status.verdict == "allowed" {
                    Verdict::Allow
                } else {
                    Verdict::Block
                },
                since: status.since,
                reason: status.reason,
            };
            println!("{}", state.status_line(&status.clients, &time));
            if let Some(fault) = status.gpu_fault {
                println!(
                    "desk-gate: {}",
                    gpu::detail(fault.at, fault.cooldown_seconds, &time)
                );
            }
            ExitCode::SUCCESS
        }
        _ => fail(
            response
                .error
                .as_deref()
                .unwrap_or("the daemon gave no answer"),
        ),
    }
}

fn status() -> ExitCode {
    let Ok(mut client) = Client::connect(&run_dir()) else {
        println!("{NOT_RUNNING}");
        return ExitCode::FAILURE;
    };
    match client.ask(&Request::Status) {
        Ok(response) => print_status(response),
        Err(e) => fail(format!("the daemon did not answer: {e}")),
    }
}

fn set_override(mode: Mode, duration: Option<&String>) -> ExitCode {
    let seconds = match duration {
        None => None,
        Some(text) => match duration::parse(text) {
            Some(seconds) => Some(seconds),
            None => {
                eprintln!("can't read duration '{text}'");
                return ExitCode::from(2);
            }
        },
    };
    steer(&Request::Override { mode, seconds })
}

fn steer(request: &Request) -> ExitCode {
    let run = run_dir();
    let mut client = match Client::connect(&run) {
        Ok(client) => client,
        Err(e) => {
            return fail(format!(
                "can't reach the daemon at {} ({e}): is desk-gate.service running?",
                server::socket_path(&run).display()
            ));
        }
    };
    match client.ask(request) {
        Ok(response) => print_status(response),
        Err(e) => fail(format!("the daemon did not answer: {e}")),
    }
}

/// The configuration, the gate it describes, and the users it names that
/// don't exist.
fn gate() -> Result<(Config, Gate, Vec<String>), config::ConfigError> {
    let config = Config::load(&config_path())?;
    let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    let missing = config
        .users
        .iter()
        .filter(|user| config::resolve_uids(std::slice::from_ref(user), &passwd).is_empty())
        .cloned()
        .collect();
    let gate = Gate {
        ports: config.ports.clone(),
        v4: config.sources_v4(),
        v6: config.sources_v6(),
        uids: config::resolve_uids(&config.users, &passwd),
        open_ttl: config.open_ttl,
        drain_seconds: config.drain_seconds,
    };
    Ok((config, gate, missing))
}

fn enforcer_drain() -> Duration {
    Duration::from_secs(Config::load(&config_path()).map_or(0, |config| config.drain_seconds))
}

/// `load` and `close`: one enforcement step, for the unit's `ExecStopPost`
/// and for a person putting things right by hand.
fn enforce(step: impl FnOnce(&mut NftEnforcer) -> crate::platform::Result<()>) -> ExitCode {
    let gate = match gate() {
        Ok((_, gate, _)) => gate,
        Err(e) => return fail(e),
    };
    match NftEnforcer::new(gate).and_then(|mut enforcer| step(&mut enforcer)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail(e),
    }
}

/// Where the bash version kept its settings.
const OLD_CONFIG: &str = "/etc/desk-gate/desk-gate.conf";

/// `migrate-config`: reads the old shell-syntax file as text (it is never
/// run), and writes the same settings as TOML. The old file is left alone,
/// an existing new file is not replaced without `--force`, and the new file
/// gets the old one's permissions, never wider.
fn migrate_config(args: &[String]) -> ExitCode {
    let mut from = PathBuf::from(OLD_CONFIG);
    let mut to = PathBuf::from(config::DEFAULT_PATH);
    let mut force = false;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match (arg.as_str(), args.len()) {
            ("--force", _) => force = true,
            ("--from", 1..) => from = PathBuf::from(args.next().map_or("", String::as_str)),
            ("--to", 1..) => to = PathBuf::from(args.next().map_or("", String::as_str)),
            _ => {
                eprint!("{USAGE}");
                return ExitCode::from(2);
            }
        }
    }
    let (conf, mode) = match std::fs::read_to_string(&from).and_then(|conf| {
        // Read and write bits only: a config is not a program.
        Ok((conf, std::fs::metadata(&from)?.permissions().mode() & 0o666))
    }) {
        Ok(read) => read,
        Err(e) => return fail(format!("{}: {e}", from.display())),
    };
    let migrated = match migrate::migrate(&conf, &from.display().to_string()) {
        Ok(migrated) => migrated,
        Err(e) => return fail(format!("{}: {e}", from.display())),
    };
    for note in &migrated.notes {
        eprintln!("desk-gate: {}: {note}", from.display());
    }
    if to.as_os_str() == "-" {
        print!("{}", migrated.toml);
        return ExitCode::SUCCESS;
    }
    if let Err(e) = write_config(&to, &migrated.toml, mode, force) {
        return if e.kind() == std::io::ErrorKind::AlreadyExists {
            fail(format!(
                "{} exists; not overwritten (--force replaces it)",
                to.display()
            ))
        } else {
            fail(format!("{}: {e}", to.display()))
        };
    }
    eprintln!(
        "desk-gate: wrote {} (mode {mode:04o}); {} is left as it was",
        to.display(),
        from.display()
    );
    if mode & 0o004 == 0 {
        eprintln!(
            "desk-gate: {} is not world-readable, as the old file was not: make sure the daemon's user can read it",
            to.display()
        );
    }
    ExitCode::SUCCESS
}

fn write_config(to: &std::path::Path, text: &str, mode: u32, force: bool) -> std::io::Result<()> {
    use std::io::Write as _;
    let permissions = std::fs::Permissions::from_mode(mode);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).mode(mode);
    if !force {
        // Fails if the file is there, in the one step that creates it.
        let mut file = options.create_new(true).open(to)?;
        file.set_permissions(permissions)?;
        return file.write_all(text.as_bytes());
    }
    // Replaced whole, by rename, so the daemon never reads half a file.
    let mut tmp = to.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let mut file = options.create(true).truncate(true).open(&tmp)?;
    file.set_permissions(permissions)?;
    file.write_all(text.as_bytes())?;
    std::fs::rename(tmp, to)
}

enum Wake {
    /// Something changed: decide again now.
    Kick,
    Stop,
}

fn say(line: &str) {
    println!("{line}");
}

fn daemon() -> ExitCode {
    // Root would work, and is exactly what this design is for avoiding: the
    // daemon needs CAP_NET_ADMIN and nothing else.
    if own_uid() == 0 {
        eprintln!(
            "desk-gate: the daemon must run as its own unprivileged user with CAP_NET_ADMIN (see desk-gate.service), not root"
        );
        return ExitCode::FAILURE;
    }
    let (config, gate, missing) = match gate() {
        Ok(loaded) => loaded,
        Err(e) => return fail(e),
    };
    for user in missing {
        say(&format!(
            "warning: user '{user}' does not exist; not gated until desk-gate is restarted"
        ));
    }
    if gate.v4.is_empty() && gate.v6.is_empty() && gate.uids.is_empty() {
        say("warning: no sources or users are configured; nobody is gated");
    }
    let run = run_dir();
    if let Err(e) = std::fs::create_dir_all(&run) {
        return fail(format!("{}: {e}", run.display()));
    }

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
        gate.uids.clone(),
    ));
    let enforcer = match NftEnforcer::new(gate) {
        Ok(enforcer) => enforcer,
        Err(e) => return fail(e),
    };
    let limits = config.limits();
    let mut daemon = Daemon::new(
        Backends {
            enforcer,
            session: Logind::new(),
            memory: ProcMeminfo::new(),
            gpu: KernelLog::new(limits.gpu_cooldown_seconds, Arc::clone(&kick)),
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
        Box::new(say),
    );

    // The table goes in, blocked, before anything can ask for anything.
    if let Err(e) = daemon.start() {
        return fail(format!("can't load the firewall table: {e}"));
    }

    let mut signals = match signal_hook::iterator::Signals::new([
        signal_hook::consts::SIGTERM,
        signal_hook::consts::SIGINT,
    ]) {
        Ok(signals) => signals,
        Err(e) => return fail(format!("can't handle signals: {e}")),
    };
    let listener = match server::bind(&run) {
        Ok(listener) => listener,
        Err(e) => return fail(format!("{}: {e}", server::socket_path(&run).display())),
    };
    let threads = [
        std::thread::Builder::new()
            .name("signals".to_string())
            .spawn({
                let wake = wake.clone();
                move || {
                    if signals.forever().next().is_some() {
                        let _ = wake.send(Wake::Stop);
                    }
                }
            }),
        std::thread::Builder::new()
            .name("socket".to_string())
            .spawn({
                let kick = Arc::clone(&kick);
                move || server::serve(&listener, &control, kick)
            }),
        // A lock, an unlock or a session change wakes the loop at once. If
        // the bus is not there, the poll below still notices, later.
        std::thread::Builder::new()
            .name("logind".to_string())
            .spawn(move || {
                loop {
                    let _ = logind::watch(&|| kick());
                    std::thread::sleep(Duration::from_secs(5));
                }
            }),
    ];
    if let Some(Err(e)) = threads.into_iter().find(Result::is_err) {
        return fail(format!("can't start a thread: {e}"));
    }

    let poll = Duration::from_secs(config.poll_seconds);
    let code = 'ticks: loop {
        if let Err(e) = daemon.tick(clock::now()) {
            eprintln!("desk-gate: {e}");
            break ExitCode::FAILURE;
        }
        match woken.recv_timeout(poll) {
            Ok(Wake::Stop) | Err(RecvTimeoutError::Disconnected) => break ExitCode::SUCCESS,
            Err(RecvTimeoutError::Timeout) => {}
            Ok(Wake::Kick) => {
                // Changes come in bursts (logind sends several signals for
                // one unlock): let the burst land, then decide once.
                std::thread::sleep(Duration::from_millis(50));
                while let Ok(more) = woken.try_recv() {
                    if matches!(more, Wake::Stop) {
                        break 'ticks ExitCode::SUCCESS;
                    }
                }
            }
        }
    };
    daemon.stop(clock::now());
    let _ = std::fs::remove_file(server::socket_path(&run));
    code
}

fn run_agent() -> ExitCode {
    let run = run_dir();
    let mut waiting_said = false;
    loop {
        let mut client = match Client::connect(&run) {
            Ok(client) => client,
            Err(e) => {
                if !waiting_said {
                    eprintln!(
                        "desk-gate agent: waiting for the daemon at {} ({e})",
                        server::socket_path(&run).display()
                    );
                    waiting_said = true;
                }
                std::thread::sleep(Duration::from_secs(5));
                continue;
            }
        };
        waiting_said = false;
        let mut ask = |request: &Request| client.ask(request);
        let threshold = match agent::idle_threshold(&mut ask) {
            Ok(threshold) => threshold,
            Err(e) => {
                eprintln!("desk-gate agent: {e}");
                std::thread::sleep(Duration::from_secs(5));
                continue;
            }
        };
        let mut source = match idle::open(threshold) {
            Ok(source) => source,
            // Without a source there is nothing to report; the daemon then
            // counts an unlocked session as in use. The unit starts us again.
            Err(e) => return fail(format!("agent: {e}")),
        };
        println!(
            "desk-gate agent: reporting idle after {} min without input, from {}",
            threshold.as_secs() / 60,
            source.name()
        );
        match agent::report(source.as_mut(), &mut ask, &mut |line| {
            println!("desk-gate agent: {line}")
        }) {
            Ended::Daemon(e) => {
                eprintln!("desk-gate agent: lost the daemon ({e}); reconnecting");
                std::thread::sleep(Duration::from_secs(5));
            }
            Ended::Source(e) => return fail(format!("agent: {e}")),
        }
    }
}

/// Shows what the backends read on this machine, changing nothing: for
/// checking a new desktop or distribution before trusting the gate on it.
fn probe(idle_seconds: Option<&String>) -> ExitCode {
    let time = SystemZone::new();
    match gate() {
        Ok((config, gate, missing)) => {
            println!(
                "config: {} (clients: {})",
                config_path().display(),
                config.clients()
            );
            println!("gated uids: {:?}; users not found: {missing:?}", gate.uids);
        }
        Err(e) => println!("config: {e}"),
    }
    match ProcMeminfo::new().available_mib() {
        Ok(mib) => println!("memory: {mib} MiB available"),
        Err(e) => println!("memory: unreadable ({e})"),
    }
    match Logind::new().sessions() {
        Ok(sessions) => {
            for s in &sessions {
                println!(
                    "session {}: uid {} class {} type {} state {} active {} locked {} remote {}",
                    s.id, s.uid, s.class, s.kind, s.state, s.active, s.locked, s.remote
                );
            }
            match session::pick(&sessions) {
                Some(desk) => println!(
                    "desk: session {} of uid {} (locked {}, foreground {})",
                    desk.id, desk.uid, desk.locked, desk.foreground
                ),
                None => println!("desk: no graphical session"),
            }
        }
        Err(e) => println!("sessions: unreadable ({e})"),
    }
    let cooldown = Config::load(&config_path()).map_or(1800, |c| c.limits().gpu_cooldown_seconds);
    match KernelLog::new(cooldown, Arc::new(|| ())).last_fault() {
        Ok(Some(at)) => println!(
            "kernel log: readable; last amdgpu fault at {}",
            time.day_hhmm(at as u64)
        ),
        Ok(None) => println!("kernel log: readable; no amdgpu fault within the cooldown"),
        Err(e) => println!("kernel log: unavailable ({e})"),
    }
    let Some(seconds) = idle_seconds else {
        println!("idle: not tried (give a number of seconds, in a graphical session, to try it)");
        return ExitCode::SUCCESS;
    };
    let Ok(seconds) = seconds.parse::<u64>() else {
        return fail("probe takes a whole number of seconds");
    };
    let threshold = Duration::from_secs(seconds.max(1));
    match idle::open(threshold) {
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
