//! The commands a person runs, against the real binary. These are the cases
//! of the bash version's `test/cli.bats`.
//!
//! The daemon on the other end of the socket is the real decision loop and
//! the real socket server, over fake backends: no firewall, no logind. The
//! peer's uid is real, so the desk session is given this test's own uid.
//!
//! On Windows the socket is the daemon's named pipe and the peer is whoever
//! the pipe says it is; the commands that only Linux has yet are left out.

#![cfg(any(target_os = "linux", windows))]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use desk_gate::clock::SystemZone;
use desk_gate::control::Control;
use desk_gate::daemon::{Backends, Daemon, Settings};
use desk_gate::decide::Limits;
#[cfg(target_os = "linux")]
use desk_gate::platform::linux::own_uid;
use desk_gate::platform::{Enforcer, GpuFaultProbe, MemoryProbe, Result, SessionProbe};
use desk_gate::ruleset::Gate;
use desk_gate::server;
use desk_gate::session::DeskSession;
use desk_gate::settings::Store;

struct Fake;

/// The GPU probe: no fault, or one a minute ago.
struct Gpu(bool);

impl Enforcer for Fake {
    fn load_blocked(&mut self) -> Result<()> {
        Ok(())
    }
    fn regate(&mut self, _: Gate) -> Result<()> {
        Ok(())
    }
    fn hold_open(&mut self) -> Result<()> {
        Ok(())
    }
    fn close(&mut self, _: Duration) -> Result<()> {
        Ok(())
    }
    fn connections(&mut self) -> Result<usize> {
        Ok(0)
    }
}

impl SessionProbe for Fake {
    fn desk(&mut self) -> Result<Option<DeskSession>> {
        Ok(Some(DeskSession {
            id: "2".to_string(),
            uid: own_uid(),
            locked: false,
            foreground: true,
        }))
    }
}

impl MemoryProbe for Fake {
    fn available_mib(&mut self) -> Result<u64> {
        Ok(32_768)
    }
}

impl GpuFaultProbe for Gpu {
    fn last_fault(&mut self) -> Result<Option<f64>> {
        Ok(self.0.then(|| (now() - 60) as f64))
    }
}

/// This process as the daemon will know it when it connects.
#[cfg(windows)]
fn own_uid() -> u32 {
    desk_gate::platform::windows::identity::own().unwrap()
}

/// Says that a test could not run here, where the test harness does not hide
/// it: a skipped test otherwise looks the same as a passed one.
#[cfg(target_os = "linux")]
fn skipped(test: &str, why: &str) {
    use std::io::Write as _;
    let line = format!("SKIPPED {test}: {why}\n");
    match std::fs::OpenOptions::new().write(true).open("/dev/stderr") {
        Ok(mut stderr) => {
            let _ = stderr.write_all(line.as_bytes());
        }
        Err(_) => eprint!("{line}"),
    }
}

static NEXT: AtomicU64 = AtomicU64::new(0);

/// A runtime directory, with or without a daemon serving it.
struct Desk {
    run: PathBuf,
    stop: Arc<AtomicBool>,
    daemon: Option<std::thread::JoinHandle<()>>,
}

impl Desk {
    fn without_a_daemon() -> Self {
        let run = std::env::temp_dir().join(format!(
            "desk-gate-cli-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&run).unwrap();
        Self {
            run,
            stop: Arc::default(),
            daemon: None,
        }
    }

    fn with_a_daemon() -> Self {
        Self::with_a_daemon_and(false)
    }

    fn with_a_daemon_and(gpu_fault: bool) -> Self {
        let mut desk = Self::without_a_daemon();
        let run = desk.run.clone();
        let stop = Arc::clone(&desk.stop);
        let toml = run.join("desk-gate.toml");
        let settings = run.join("settings.toml");
        std::fs::write(&toml, "sources = [\"192.0.2.10\"]\ndrain_seconds = 120\n").unwrap();
        let listener = server::bind(&run).unwrap();
        let (ready, is_ready) = mpsc::channel();
        desk.daemon = Some(std::thread::spawn(move || {
            let (wake, woken) = mpsc::channel();
            let control = Arc::new(Control::new(run.clone(), 600, vec![]));
            {
                let control = Arc::clone(&control);
                std::thread::spawn(move || {
                    server::serve(
                        &listener,
                        &control,
                        Arc::new(move || {
                            let _ = wake.send(());
                        }),
                    );
                });
            }
            let mut daemon = Daemon::new(
                Backends {
                    enforcer: Fake,
                    session: Fake,
                    memory: Fake,
                    gpu: Gpu(gpu_fault),
                },
                Settings {
                    limits: Limits {
                        min_mem_mib: 8192,
                        mem_resume_margin_mib: 2048,
                        gpu_cooldown_seconds: 1800,
                        idle_minutes: 10,
                    },
                    drain_seconds: 120,
                    heartbeat_seconds: 0,
                    clients: "192.0.2.10".to_string(),
                    run,
                },
                control,
                Box::new(SystemZone::new()),
                Box::new(|_| ()),
            )
            .with_store(
                Store::load(
                    toml,
                    settings,
                    Box::new(|users| (vec![947; users.len()], Vec::new())),
                    true,
                )
                .unwrap(),
            );
            while !stop.load(Ordering::Relaxed) {
                daemon.tick(now()).unwrap();
                let _ = ready.send(());
                let _ = woken.recv_timeout(Duration::from_millis(100));
            }
        }));
        is_ready.recv_timeout(Duration::from_secs(10)).unwrap();
        desk
    }

    fn gate(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_desk-gate"))
            .args(args)
            .env("DESK_GATE_RUN", &self.run)
            .env("DESK_GATE_CONFIG", self.run.join("no-such.toml"))
            .output()
            .unwrap()
    }

    fn file(&self, name: &str) -> Option<String> {
        std::fs::read_to_string(self.run.join(name)).ok()
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(daemon) = self.daemon.take() {
            let _ = daemon.join();
        }
        let _ = std::fs::remove_dir_all(&self.run);
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout)
        .trim_end()
        .to_string()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr)
        .trim_end()
        .to_string()
}

fn exists(path: &Path) -> bool {
    path.exists()
}

// cli.bats: "--version prints the version".
#[test]
fn version_prints_the_version() {
    let desk = Desk::without_a_daemon();
    for args in [["--version"], ["-V"], ["version"]] {
        let output = desk.gate(&args);
        assert!(output.status.success());
        assert_eq!(
            stdout(&output),
            format!("desk-gate {}", env!("CARGO_PKG_VERSION"))
        );
    }
}

#[test]
fn an_unknown_command_prints_usage_and_exits_2() {
    let output = Desk::without_a_daemon().gate(&["frobnicate"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).starts_with("desk-gate: 'frobnicate' is not a desk-gate command"));
    assert!(stderr(&output).contains("  status "));
    assert!(stderr(&output).contains("DURATION"));
    assert_eq!(stdout(&output), "");
}

#[test]
fn help_goes_to_stdout_and_exits_0_for_the_program_and_for_each_command() {
    let desk = Desk::without_a_daemon();
    for args in [["--help"], ["-h"], ["help"]] {
        let output = desk.gate(&args);
        assert!(output.status.success());
        assert!(stdout(&output).contains("Usage: desk-gate [COMMAND]"));
        assert_eq!(stderr(&output), "");
    }
    for command in desk_gate::cli::COMMANDS {
        let by_flag = desk.gate(&[command.name, "--help"]);
        let by_help = desk.gate(&["help", command.name]);
        // `help --help` is the list; every other command explains itself.
        if command.name != "help" {
            assert_eq!(stdout(&by_flag), stdout(&by_help), "{}", command.name);
        }
        assert!(by_help.status.success() && by_flag.status.success());
        assert!(
            stdout(&by_help).starts_with(&format!("Usage: desk-gate {}", command.name)),
            "{}",
            stdout(&by_help)
        );
    }
    // Asking for help never runs the command: no daemon is started here.
    let output = desk.gate(&["daemon", "--help"]);
    assert!(output.status.success());
    assert!(!exists(&desk.run.join("state")));
}

#[test]
fn a_command_line_that_is_not_understood_exits_2_and_says_what_and_where_to_look() {
    let desk = Desk::without_a_daemon();
    let mut cases = vec![
        (&["status", "--jsn"][..], "unexpected argument '--jsn'"),
        (&["auto", "now"], "unexpected argument 'now'"),
        (&["allow", "1hour", "more"], "unexpected argument 'more'"),
        (&["daemon", "x"], "unexpected argument 'x'"),
        (
            &["probe", "soon"],
            "'soon' is not a whole number of seconds",
        ),
        (&["completions"], "say which shell"),
        (&["completions", "tcsh"], "no completions for 'tcsh'"),
        (
            &["help", "frobnicate"],
            "'frobnicate' is not a desk-gate command",
        ),
    ];
    // There was no 0.1 on Windows, so nothing there reads its arguments.
    if cfg!(target_os = "linux") {
        cases.push((
            &["migrate-config", "--to"],
            "--to needs a file name after it",
        ));
        cases.push((
            &["migrate-config", "--frm", "x"],
            "unexpected argument '--frm'",
        ));
    }
    for (args, complaint) in cases {
        let output = desk.gate(args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        let said = stderr(&output);
        assert!(said.starts_with("desk-gate: "), "{said}");
        assert!(said.contains(complaint), "{args:?}: {said}");
        assert!(
            said.contains(&format!("Usage: desk-gate {}", args[0])),
            "{said}"
        );
        assert!(
            said.contains(&format!("Try 'desk-gate help {}'.", args[0])),
            "{said}"
        );
        assert_eq!(stdout(&output), "", "{args:?}");
    }
}

#[test]
fn completions_prints_a_script_for_each_shell() {
    let desk = Desk::without_a_daemon();
    for (shell, mark) in [
        ("bash", "complete -F _desk_gate desk-gate"),
        ("zsh", "#compdef desk-gate"),
        ("fish", "complete -c desk-gate"),
    ] {
        let output = desk.gate(&["completions", shell]);
        assert!(output.status.success());
        assert!(stdout(&output).contains(mark), "{shell}");
    }
}

#[test]
fn status_says_when_the_watcher_is_not_running() {
    let output = Desk::without_a_daemon().gate(&["status"]);
    assert_eq!(output.status.code(), Some(1));
    // Standard output is what 0.1 printed, to the letter.
    #[cfg(target_os = "linux")]
    assert_eq!(
        stdout(&output),
        "desk-gate: watcher not running; clients blocked (if the table is loaded: sudo nft list table inet desk_gate)"
    );
    // Windows never had 0.1; the line starts the same and names no `nft`.
    #[cfg(windows)]
    assert_eq!(
        stdout(&output),
        "desk-gate: watcher not running; clients blocked (if the filters are loaded: desk-gate probe)"
    );
    // What to do about it is new, and on standard error.
    let said = stderr(&output);
    assert!(
        said.starts_with("desk-gate: the daemon is not running"),
        "{said}"
    );
    if cfg!(target_os = "linux") {
        assert!(said.contains("sudo systemctl start desk-gate"), "{said}");
        assert!(said.contains("journalctl -u desk-gate"), "{said}");
    }
}

#[test]
fn status_as_json_carries_the_same_verdict() {
    let desk = Desk::with_a_daemon();
    let output = desk.gate(&["status", "--json"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let json: serde_json::Value = serde_json::from_str(&stdout(&output)).unwrap();
    assert_eq!(json["running"], true);
    assert_eq!(json["verdict"], "blocked");
    assert_eq!(json["reason"], "session 2 in use");
    assert_eq!(json["clients"], "192.0.2.10");
    assert!(json["since"].as_u64().unwrap() <= now());
    assert!(json.get("gpu_fault").is_none());
    assert_eq!(json["desk"]["free"], false);
    assert_eq!(json["desk"]["reason"], "session 2 in use");
    let state = desk.file("state").unwrap();
    assert_eq!(
        state.trim_end(),
        format!("blocked {} session 2 in use", json["since"])
    );
}

#[test]
fn status_as_json_says_when_the_daemon_is_not_running() {
    let output = Desk::without_a_daemon().gate(&["status", "--json"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(stdout(&output), r#"{"running":false}"#);
    assert!(stderr(&output).contains("the daemon is not running"));
}

// gpu-reset.bats: "a burst of reset events makes one block, and status
// explains it" (the status half; the daemon's half is in src/daemon.rs).
#[test]
fn status_explains_a_gpu_reset_cooldown_on_a_second_line() {
    let desk = Desk::with_a_daemon_and(true);
    let output = desk.gate(&["status"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let printed = stdout(&output);
    let lines: Vec<&str> = printed.lines().collect();
    assert_eq!(lines.len(), 2, "{printed}");
    assert!(lines[0].starts_with("desk-gate: clients (192.0.2.10) blocked since "));
    assert!(lines[0].ends_with(" - GPU reset cooldown"), "{printed}");
    assert!(
        lines[1].starts_with("desk-gate: GPU reset at "),
        "{printed}"
    );
    assert!(lines[1].contains(", cooling down until "), "{printed}");

    let json: serde_json::Value =
        serde_json::from_str(&stdout(&desk.gate(&["status", "--json"]))).unwrap();
    assert_eq!(json["reason"], "GPU reset cooldown");
    assert_eq!(json["gpu_fault"]["cooldown_seconds"], 1800);
    // The cooldown is the verdict's reason; the desk's own is still told.
    assert_eq!(json["desk"]["reason"], "session 2 in use");
}

// cli.bats: "watch refuses to run as root". The refusal itself is unit-tested
// in src/cli.rs; this runs the real binary as uid 0 of a user namespace, where
// the kernel allows one.
#[cfg(target_os = "linux")]
#[test]
fn the_daemon_run_as_root_refuses_and_touches_nothing() {
    let desk = Desk::without_a_daemon();
    let output = Command::new("unshare")
        .args([
            "--user",
            "--map-root-user",
            env!("CARGO_BIN_EXE_desk-gate"),
            "daemon",
        ])
        .env("DESK_GATE_RUN", &desk.run)
        .env("DESK_GATE_CONFIG", desk.run.join("no-such.toml"))
        .output();
    let output = match output {
        Ok(output) if !stderr(&output).contains("unshare") => output,
        _ => {
            skipped(
                "the_daemon_run_as_root_refuses_and_touches_nothing",
                "no unprivileged user namespaces here",
            );
            return;
        }
    };
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("not root"), "{}", stderr(&output));
    assert_eq!(std::fs::read_dir(&desk.run).unwrap().count(), 0);
}

#[test]
fn status_reports_the_verdict_and_it_matches_the_state_file() {
    let desk = Desk::with_a_daemon();
    for args in [&["status"][..], &[]] {
        let output = desk.gate(args);
        assert!(output.status.success(), "{}", stderr(&output));
        let line = stdout(&output);
        assert!(
            line.starts_with("desk-gate: clients (192.0.2.10) blocked since "),
            "{line}"
        );
        assert!(line.ends_with(" - session 2 in use"), "{line}");
    }
    let state = desk.file("state").unwrap();
    let fields: Vec<&str> = state.trim_end().splitn(3, ' ').collect();
    assert_eq!(fields[0], "blocked");
    assert!(fields[1].parse::<u64>().unwrap() <= now());
    assert_eq!(fields[2], "session 2 in use");
}

#[test]
fn allow_with_a_duration_sets_an_expiring_override_and_shows_the_new_verdict() {
    let desk = Desk::with_a_daemon();
    let output = desk.gate(&["allow", "2hours"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let line = stdout(&output);
    assert!(
        line.contains(") allowed since ") && line.contains(" - override until "),
        "{line}"
    );
    let file = desk.file("override").unwrap();
    let (mode, expiry) = file.trim_end().split_once(' ').unwrap();
    assert_eq!(mode, "allow");
    assert!(expiry.parse::<u64>().unwrap() > now() + 7000);
    assert!(desk.file("state").unwrap().starts_with("allowed "));
}

#[test]
fn block_without_a_duration_lasts_until_auto() {
    let desk = Desk::with_a_daemon();
    let output = desk.gate(&["block"]);
    assert!(
        stdout(&output).ends_with(" - override"),
        "{}",
        stdout(&output)
    );
    assert_eq!(desk.file("override").unwrap(), "block 0\n");
    assert!(
        desk.file("state")
            .unwrap()
            .trim_end()
            .ends_with(" override")
    );
}

#[test]
fn a_duration_that_cannot_be_read_is_refused() {
    let desk = Desk::with_a_daemon();
    let output = desk.gate(&["block", "not a duration"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(
        stderr(&output).starts_with(
            "desk-gate: can't read duration 'not a duration': give a number and a unit, such as 4hours"
        ),
        "{}",
        stderr(&output)
    );
    assert!(!exists(&desk.run.join("override")));
}

#[test]
fn auto_drops_the_override() {
    let desk = Desk::with_a_daemon();
    assert!(desk.gate(&["block"]).status.success());
    let output = desk.gate(&["auto"]);
    assert!(output.status.success());
    assert!(
        stdout(&output).ends_with(" - session 2 in use"),
        "{}",
        stdout(&output)
    );
    assert!(!exists(&desk.run.join("override")));
}

#[test]
fn an_override_without_a_daemon_says_so() {
    let output = Desk::without_a_daemon().gate(&["allow"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).starts_with("desk-gate: the daemon is not running"));
    if cfg!(target_os = "linux") {
        assert!(stderr(&output).contains("sudo systemctl start desk-gate"));
    }
    assert_eq!(stdout(&output), "");
}

/// A directory for `migrate-config` to read from and write to.
#[cfg(target_os = "linux")]
fn scratch() -> Desk {
    Desk::without_a_daemon()
}

#[cfg(target_os = "linux")]
fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).unwrap().permissions().mode() & 0o7777
}

#[cfg(target_os = "linux")]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

#[cfg(target_os = "linux")]
#[test]
fn migrate_config_writes_toml_beside_the_old_file_with_its_mode() {
    let desk = scratch();
    let (from, to) = (
        desk.run.join("desk-gate.conf"),
        desk.run.join("desk-gate.toml"),
    );
    let conf = "# who\nDESK_GATE_SOURCES=\"192.0.2.10 192.0.2.11\"\nDESK_GATE_OPEN_TTL=45\n";
    std::fs::write(&from, conf).unwrap();
    set_mode(&from, 0o640);
    let output = desk.gate(&[
        "migrate-config",
        "--from",
        from.to_str().unwrap(),
        "--to",
        to.to_str().unwrap(),
    ]);
    assert!(output.status.success(), "{}", stderr(&output));
    let toml = std::fs::read_to_string(&to).unwrap();
    assert!(
        toml.contains("sources = [\"192.0.2.10\", \"192.0.2.11\"]\nopen_ttl = 45\n"),
        "{toml}"
    );
    assert_eq!(mode(&to), 0o640);
    assert!(stderr(&output).contains("make sure the daemon's user can read it"));
    // The old file is untouched.
    assert_eq!(std::fs::read_to_string(&from).unwrap(), conf);
    assert_eq!(mode(&from), 0o640);
}

#[cfg(target_os = "linux")]
#[test]
fn migrate_config_never_widens_the_mode_and_drops_execute_bits() {
    let desk = scratch();
    let (from, to) = (desk.run.join("old.conf"), desk.run.join("new.toml"));
    std::fs::write(&from, "DESK_GATE_OPEN_TTL=45\n").unwrap();
    for (old, new) in [(0o600, 0o600), (0o755, 0o644), (0o444, 0o444)] {
        set_mode(&from, old);
        let _ = std::fs::remove_file(&to);
        assert!(
            desk.gate(&[
                "migrate-config",
                "--from",
                from.to_str().unwrap(),
                "--to",
                to.to_str().unwrap()
            ])
            .status
            .success()
        );
        assert_eq!(mode(&to), new, "from {old:o}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn migrate_config_does_not_overwrite_without_force() {
    let desk = scratch();
    let (from, to) = (desk.run.join("old.conf"), desk.run.join("new.toml"));
    std::fs::write(&from, "DESK_GATE_OPEN_TTL=45\n").unwrap();
    std::fs::write(&to, "open_ttl = 90\n").unwrap();
    set_mode(&to, 0o666);
    let args = [
        "migrate-config",
        "--from",
        from.to_str().unwrap(),
        "--to",
        to.to_str().unwrap(),
    ];
    let output = desk.gate(&args);
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("not overwritten"));
    assert_eq!(std::fs::read_to_string(&to).unwrap(), "open_ttl = 90\n");

    let forced = desk.gate(&[&args[..], &["--force"]].concat());
    assert!(forced.status.success(), "{}", stderr(&forced));
    assert!(
        std::fs::read_to_string(&to)
            .unwrap()
            .contains("open_ttl = 45")
    );
    // The replacement takes the old file's mode, not the wider one it replaced.
    assert_eq!(mode(&to), mode(&from));
    assert!(!exists(&desk.run.join("new.toml.tmp")));
}

#[cfg(target_os = "linux")]
#[test]
fn migrate_config_prints_to_stdout_and_reports_what_it_left_out() {
    let desk = scratch();
    let from = desk.run.join("old.conf");
    std::fs::write(&from, "DESK_GATE_RUN=/tmp/x\nDESK_GATE_USERS=ci-runner\n").unwrap();
    let output = desk.gate(&[
        "migrate-config",
        "--from",
        from.to_str().unwrap(),
        "--to",
        "-",
    ]);
    assert!(output.status.success());
    assert!(
        stdout(&output).ends_with("users = [\"ci-runner\"]"),
        "{}",
        stdout(&output)
    );
    assert!(
        stderr(&output).contains("line 1: DESK_GATE_RUN"),
        "{}",
        stderr(&output)
    );
    assert_eq!(std::fs::read_dir(&desk.run).unwrap().count(), 1);
}

#[cfg(target_os = "linux")]
#[test]
fn migrate_config_refuses_shell_and_writes_nothing() {
    let desk = scratch();
    let (from, to) = (desk.run.join("old.conf"), desk.run.join("new.toml"));
    // If this were run and not read, it would leave a file behind.
    let canary = desk.run.join("ran");
    std::fs::write(
        &from,
        format!(
            "DESK_GATE_PORTS=11434\nDESK_GATE_SOURCES=\"$(touch {})\"\n",
            canary.display()
        ),
    )
    .unwrap();
    let output = desk.gate(&[
        "migrate-config",
        "--from",
        from.to_str().unwrap(),
        "--to",
        to.to_str().unwrap(),
    ]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("old.conf: line 2: "),
        "{}",
        stderr(&output)
    );
    assert!(stderr(&output).contains("Nothing was written."));
    assert!(!exists(&to) && !exists(&canary));
}

#[cfg(target_os = "linux")]
#[test]
fn migrate_config_with_a_missing_file_or_a_bad_flag_fails() {
    let desk = scratch();
    let missing = desk.gate(&[
        "migrate-config",
        "--from",
        desk.run.join("absent").to_str().unwrap(),
        "--to",
        "-",
    ]);
    assert_eq!(missing.status.code(), Some(1));
    assert!(
        stderr(&missing).contains("nothing to migrate"),
        "{}",
        stderr(&missing)
    );
    assert_eq!(
        desk.gate(&["migrate-config", "--frm", "x"]).status.code(),
        Some(2)
    );
    assert_eq!(
        desk.gate(&["migrate-config", "--to"]).status.code(),
        Some(2)
    );
}

/// What only Linux has says so, and `service` wants to be told what to do.
/// `service run` is for Windows to start: from anywhere else it explains.
#[cfg(windows)]
#[test]
fn the_windows_commands_explain_themselves_and_change_nothing() {
    let desk = Desk::without_a_daemon();
    let migrate = desk.gate(&["migrate-config"]);
    assert_eq!(migrate.status.code(), Some(1));
    assert!(
        stderr(&migrate).contains("Linux only"),
        "{}",
        stderr(&migrate)
    );
    for args in [
        &["service"][..],
        &["service", "restart"],
        &["service", "start", "now"],
        &["agent", "--often"],
    ] {
        let output = desk.gate(args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(stderr(&output).contains("Usage: desk-gate "), "{args:?}");
        assert_eq!(stdout(&output), "");
    }
    let run = desk.gate(&["service", "run"]);
    assert_eq!(run.status.code(), Some(1));
    assert!(
        stderr(&run).contains("desk-gate service start"),
        "{}",
        stderr(&run)
    );
    let help = desk.gate(&["help", "service"]);
    assert!(help.status.success());
    assert!(stdout(&help).contains("uninstall"), "{}", stdout(&help));
    let usage = stdout(&desk.gate(&["help"]));
    assert!(
        usage.contains(r"C:\ProgramData\desk-gate\desk-gate.toml"),
        "{usage}"
    );
    assert!(
        !usage.contains("journalctl") && !usage.contains("/etc/"),
        "{usage}"
    );
    for name in ["daemon", "agent", "load", "close", "allow", "probe"] {
        let help = stdout(&desk.gate(&["help", name]));
        for linux in ["systemctl", "sudo", "nft", "CAP_NET_ADMIN", "/etc/", "root"] {
            assert!(!help.contains(linux), "help {name} says {linux}:\n{help}");
        }
    }
    assert_eq!(std::fs::read_dir(&desk.run).unwrap().count(), 0);
}

/// `probe` reads the real backends and changes nothing.
#[cfg(windows)]
#[test]
fn probe_reads_this_machine() {
    let desk = Desk::without_a_daemon();
    let output = desk.gate(&["probe"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let said = stdout(&output);
    eprintln!("NOTE probe says:\n{said}");
    assert!(
        said.contains("\nmemory: ") && said.contains(" MiB available"),
        "{said}"
    );
    assert!(said.contains("\nsession "), "{said}");
    assert!(said.contains("\ndesk: "), "{said}");
    assert!(said.contains("\nservice: "), "{said}");
    assert!(said.contains("\nfirewall: "), "{said}");
    assert!(said.contains("\nruntime directory: "), "{said}");
    assert_eq!(std::fs::read_dir(&desk.run).unwrap().count(), 0);
}

/// Copies the program with another process. Copied by the test itself, the file is open for
/// writing when another test's thread forks, and running it then fails now and then with
/// "Text file busy".
#[cfg(target_os = "linux")]
fn copy_program(to: &std::path::Path) {
    let status = Command::new("cp")
        .arg(env!("CARGO_BIN_EXE_desk-gate"))
        .arg(to)
        .status()
        .unwrap();
    assert!(status.success(), "cp: {status}");
}

/// An upgrade replaces the program and restarts the daemon, and the agent in
/// a session is still the old program. It ends when it meets the new daemon,
/// so that its unit starts the installed one.
#[cfg(target_os = "linux")]
#[test]
fn an_agent_whose_program_was_replaced_ends_when_the_daemon_is_another_version() {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixListener;
    use std::process::Stdio;

    let desk = Desk::without_a_daemon();
    let program = desk.run.join("desk-gate");
    copy_program(&program);
    let agent = Command::new(&program)
        .arg("agent")
        .env("DESK_GATE_RUN", &desk.run)
        .env("DESK_GATE_CONFIG", desk.run.join("no-such.toml"))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // Once it runs from the copy, install over it as a package does: a new
    // file renamed into place.
    let exe = PathBuf::from(format!("/proc/{}/exe", agent.id()));
    let started = std::time::Instant::now();
    while std::fs::read_link(&exe).ok().as_deref() != Some(program.as_path()) {
        assert!(started.elapsed() < Duration::from_secs(10), "never started");
        std::thread::sleep(Duration::from_millis(20));
    }
    let next = desk.run.join("desk-gate.new");
    copy_program(&next);
    std::fs::rename(&next, &program).unwrap();

    // The upgraded daemon: all it needs to say is that it is another version.
    let listener = UnixListener::bind(server::socket_path(&desk.run)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let waiting = std::time::Instant::now();
    let stream = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                assert!(
                    waiting.elapsed() < Duration::from_secs(30),
                    "the agent never connected"
                );
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => panic!("{e}"),
        }
    };
    stream.set_nonblocking(false).unwrap();
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line).unwrap();
    assert_eq!(line.trim_end(), r#"{"cmd":"hello"}"#);
    (&stream)
        .write_all(b"{\"ok\":true,\"idle_seconds\":600,\"version\":\"9.9.9\"}\n")
        .unwrap();

    let output = agent.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let said = stdout(&output);
    assert!(said.contains("the daemon is now 9.9.9"), "{said}");
    assert!(said.contains(env!("CARGO_PKG_VERSION")), "{said}");
}

#[test]
fn config_shows_the_settings_and_where_they_come_from() {
    let desk = Desk::with_a_daemon();
    let all = desk.gate(&["config"]);
    assert!(all.status.success(), "{}", stderr(&all));
    let all = stdout(&all);
    for line in [
        "sources                     192.0.2.10*",
        "users                       (none)",
        "ports                       11434",
        "idle_minutes                10 (default)",
        "drain_seconds               120*",
    ] {
        assert!(all.contains(line), "{line:?} is not in:\n{all}");
    }
    assert!(all.contains("desk-gate.toml: change it there"));
    assert_eq!(stdout(&desk.gate(&["config", "get", "ports"])), "11434");
    let json = desk.gate(&["config", "--json"]);
    let json: serde_json::Value = serde_json::from_str(&stdout(&json)).unwrap();
    assert_eq!(json["sources"][0]["managed"], true);
    assert_eq!(json["idle_minutes"]["from"], "default");
}

// The fake desk's user is this one, who on a CI runner may be root.
#[test]
fn config_adds_at_once_and_needs_an_administrator_for_the_rest() {
    let desk = Desk::with_a_daemon();
    let added = desk.gate(&["config", "add", "sources", "192.0.2.20"]);
    assert!(added.status.success(), "{}", stderr(&added));
    assert!(stdout(&desk.gate(&["status"])).contains("192.0.2.10 192.0.2.20"));
    assert!(desk.file("settings.toml").unwrap().contains("192.0.2.20"));
    let bad = desk.gate(&["config", "add", "sources", "somewhere"]);
    assert_eq!(bad.status.code(), Some(1));
    assert!(stderr(&bad).contains("not an IPv4 or IPv6 address"));

    let set = desk.gate(&["config", "set", "idle_minutes", "20"]);
    let administrator = set.status.success();
    if administrator {
        let shown = desk.gate(&["config", "get", "idle_minutes"]);
        assert_eq!(stdout(&shown), "20");
    } else {
        assert!(stderr(&set).contains("only an administrator"));
        assert!(!desk.file("settings.toml").unwrap().contains("idle_minutes"));
    }
    #[cfg(target_os = "linux")]
    assert_eq!(administrator, own_uid() == 0);
}

#[test]
fn a_config_command_that_is_not_understood_exits_2() {
    let desk = Desk::without_a_daemon();
    for args in [
        &["config", "show"][..],
        &["config", "add", "sources"],
        &["config", "add", "idle_minutes", "3"],
        &["config", "set", "idle_minutes"],
        &["config", "set", "idle_minutes", "soon"],
        &["config", "set", "poll_seconds", "3"],
        &["config", "get", "colour"],
        &["config", "add", "ports", "1", "2"],
        &["config", "--force"],
    ] {
        let output = desk.gate(args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(stderr(&output).contains("Usage: desk-gate config"));
    }
}
