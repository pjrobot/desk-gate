//! The `desk-gate` program: the commands a person runs, the daemon and the
//! agent.
//!
//! The commands and the ones that only talk to the daemon are the same
//! everywhere. What starts the backends is Linux's here and Windows's in
//! `cli/windows.rs`, and where the help names what only one of them has (a
//! unit, a path, `sudo`), each has its own words.

#[cfg(windows)]
mod windows;

use std::fmt::Write as _;
use std::path::PathBuf;
use std::process::ExitCode;
#[cfg(not(windows))]
use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use crate::agent::{self, Ended, Upgrade};
use crate::check;
#[cfg(not(windows))]
use crate::clock;
#[cfg(not(windows))]
use crate::clock::LocalTime;
use crate::clock::SystemZone;
#[cfg(not(windows))]
use crate::config;
use crate::control;
#[cfg(not(windows))]
use crate::control::Control;
#[cfg(not(windows))]
use crate::daemon::{Backends, Daemon, Settings};
use crate::decide::{Mode, Verdict};
use crate::duration;
use crate::gpu;
use crate::memory;
#[cfg(not(windows))]
use crate::platform::IdleSource;
#[cfg(not(windows))]
use crate::platform::linux::journal::KernelLog;
#[cfg(not(windows))]
use crate::platform::linux::logind::{self, Logind};
#[cfg(not(windows))]
use crate::platform::linux::nft::NftEnforcer;
#[cfg(not(windows))]
use crate::platform::linux::{ProcMeminfo, idle, notify, own_uid};
#[cfg(not(windows))]
use crate::platform::{Enforcer, GpuFaultProbe, MemoryProbe, close_or_reload};
use crate::protocol::{self, List, Number, Request, Response};
use crate::server::{self, Client};
#[cfg(not(windows))]
use crate::session;
#[cfg(not(windows))]
use crate::settings::{Effective, Store};
use crate::state::{NOT_RUNNING, State};

#[cfg(windows)]
use self::windows::{close, daemon, load, open_idle, probe, service};

/// One command: its name, its arguments, one line for the list, and the rest
/// of what `desk-gate help NAME` prints.
pub struct CommandHelp {
    pub name: &'static str,
    pub args: &'static str,
    pub summary: &'static str,
    pub detail: &'static str,
}

macro_rules! config_detail {
    ($file:literal) => {
        concat!(
            "\
Shows the settings, or asks the daemon to change
one. A change is in force when the command returns, without a restart, and
stays after one.

  desk-gate config                          every setting
  desk-gate config get idle_minutes         one, its value alone
  desk-gate config add sources 192.0.2.20   gate one more client
  desk-gate config add users ci-runner      gate a local user
  desk-gate config add ports 8080           gate one more port
  desk-gate config remove sources 192.0.2.20
  desk-gate config label 192.0.2.20 \"Build box\"   what to call it
  desk-gate config unlabel 192.0.2.20
  desk-gate config set idle_minutes 20      or `default`

LIST is sources, users or ports. A label is for a client that is gated: it
is shown beside the address or name, and goes when the client is removed.
The numbers that can be set are
idle_minutes, drain_seconds, min_mem_available_mib and
gpu_reset_cooldown_minutes. The user at the desk may change them, and so
may root. A gated user may change nothing, and neither root nor the user at
the desk can be gated.

A change is written into
",
            $file,
            ",
and the rest of that file is left as it was.
With --json the settings are printed as one JSON object.
"
        )
    };
}
const CONFIG_DETAIL: &str = config_detail!("/etc/desk-gate/desk-gate.toml");
const CONFIG_DETAIL_WINDOWS: &str = config_detail!("C:\\ProgramData\\desk-gate\\desk-gate.toml");

/// Every command, in the order `desk-gate help` lists them. The shell
/// completions are checked against this table.
pub const COMMANDS: &[CommandHelp] = &[
    CommandHelp {
        name: "status",
        args: "[--json]",
        summary: "one line: allowed or blocked, since when, and why",
        detail: "\
Asks the daemon for its verdict and prints it:

  desk-gate: clients (192.0.2.20) blocked since Mon 09:12 - session 2 in use

During a GPU-reset cooldown a second line says when the fault was and when
the cooldown ends. With --json the same is printed as one JSON object:
\"running\", and when it is true \"verdict\" (allowed or blocked), \"since\"
(epoch seconds), \"reason\", \"clients\", during a cooldown \"gpu_fault\", and
\"desk\": what the desk says by itself (\"free\", true or false, and its
\"reason\"), which an override or a safety block does not change.

Anyone on the machine may ask. It is what `desk-gate` alone runs.

Exit status: 0 with a verdict; 1 if the daemon is not running or did not
answer (the clients are then blocked, as long as the firewall is loaded).
",
    },
    CommandHelp {
        name: "allow",
        args: "[DURATION]",
        summary: "let the clients in now, even while the desk is in use",
        detail: if cfg!(windows) {
            "\
Sets an override and prints the new status. DURATION is a number and a unit,
or several: 4hours, 90min, '2 hours 30 min', 45s, 1day. With none, the
override lasts until `desk-gate auto` or a reboot.

It never gets past the memory floor. Only the user logged in at the desk, or
an administrator at an elevated prompt, may set one, and never a user listed
in `users`.
"
        } else {
            "\
Sets an override and prints the new status. DURATION is a number and a unit,
or several: 4hours, 90min, '2 hours 30 min', 45s, 1day. With none, the
override lasts until `desk-gate auto` or a reboot.

It never gets past the memory floor or the GPU-reset cooldown. Only the user
logged in at the desk, or root, may set one, and never a gated user.
"
        },
    },
    CommandHelp {
        name: "block",
        args: "[DURATION]",
        summary: "keep the clients out, even when idle or locked",
        detail: if cfg!(windows) {
            "\
Sets an override and prints the new status. DURATION is a number and a unit,
or several: 4hours, 90min, '2 hours 30 min', 45s, 1day. With none, the
override lasts until `desk-gate auto` or a reboot.

Only the user logged in at the desk, or an administrator at an elevated
prompt, may set one, and never a user listed in `users`.
"
        } else {
            "\
Sets an override and prints the new status. DURATION is a number and a unit,
or several: 4hours, 90min, '2 hours 30 min', 45s, 1day. With none, the
override lasts until `desk-gate auto` or a reboot.

Only the user logged in at the desk, or root, may set one, and never a gated
user.
"
        },
    },
    CommandHelp {
        name: "auto",
        args: "",
        summary: "drop the override: the desk decides again",
        detail: if cfg!(windows) {
            "\
Removes an `allow` or `block` override and prints the new status. Only the
user logged in at the desk, or an administrator at an elevated prompt, may
do it.
"
        } else {
            "\
Removes an `allow` or `block` override and prints the new status. Only the
user logged in at the desk, or root, may do it.
"
        },
    },
    CommandHelp {
        name: "config",
        args: "[get|add|remove|set] [NAME] [VALUE] [--json]",
        summary: "show or change who is gated, on which ports, and when",
        detail: if cfg!(windows) {
            CONFIG_DETAIL_WINDOWS
        } else {
            CONFIG_DETAIL
        },
    },
    CommandHelp {
        name: "check",
        args: "[--json]",
        summary: "look for what keeps a gated client from its answer",
        detail: "\
For when a client can't reach the model, or gets no answer. Says whether the
gate is open, and then for each gated port, stopping at the first problem:

  - whether something is listening, and for other machines too
  - which gated clients are connected to it now
  - whether it answers a request for its front page
  - for Ollama, whether the loaded models are on the GPU

It explains and changes nothing. It sees this machine only: not another
firewall, nor the way from the client to here. With --json the findings are
one JSON list. Those who may see the settings may run it.

Exit status: 0 without a problem; 1 with one, or if the daemon did not
answer.
",
    },
    CommandHelp {
        name: "daemon",
        args: "",
        summary: if cfg!(windows) {
            "decide and enforce, in this window; the service does the same"
        } else {
            "decide and enforce; what desk-gate.service runs"
        },
        detail: if cfg!(windows) {
            "\
Loads the firewall filters with the clients blocked, then decides on every
change (an idle report, a command) and every poll_seconds, and opens or
shuts the gate, until Ctrl-C or the window closing. It reads
C:\\ProgramData\\desk-gate\\desk-gate.toml once, at start.

This is for trying things: it needs an elevated prompt, it hears of a lock
or an unlock only at its next poll, and it starts no agent (run
`desk-gate agent` in another window). The service does all three:
desk-gate service install, then desk-gate service start.
"
        } else {
            "\
Loads the firewall table with the clients blocked, then decides on every
change (a lock, an unlock, an idle report, a command) and every poll_seconds,
and opens or shuts the gate. It reads /etc/desk-gate/desk-gate.toml once, at
start: restart it after changing the file, or use `desk-gate config`.

Run it from desk-gate.service, not by hand: it needs CAP_NET_ADMIN and its
own unprivileged user, and it refuses to run as root.
"
        },
    },
    CommandHelp {
        name: "agent",
        args: if cfg!(windows) { "[--service]" } else { "" },
        summary: if cfg!(windows) {
            "report idle to the daemon; the service starts one per session"
        } else {
            "report idle to the daemon; what desk-gate-agent.service runs"
        },
        detail: if cfg!(windows) {
            "\
Runs in your session and tells the daemon when there has been no keyboard
or pointer input for idle_minutes. Without an agent, an unlocked session
always counts as in use.

The service starts one in every session that has someone logged in, as that
person, so there is nothing to set up. Run it by hand only beside a daemon
in the foreground (`desk-gate daemon`).

With --service, which is how the service starts it, it ends when the daemon
goes away; otherwise it waits for the daemon to come back.
"
        } else {
            "\
Runs in your graphical session and tells the daemon when there has been no
input for idle_minutes. It tries the Wayland ext-idle-notify-v1 protocol,
then GNOME's Mutter idle monitor, then X11's XScreenSaver extension. Without
an agent, an unlocked session always counts as in use.

Run it from the user unit: systemctl --user enable --now desk-gate-agent
"
        },
    },
    CommandHelp {
        name: "load",
        args: "",
        summary: if cfg!(windows) {
            "(re)load the firewall filters, with the clients blocked"
        } else {
            "(re)load the firewall table, with the clients blocked"
        },
        detail: if cfg!(windows) {
            "\
Replaces desk-gate's block filters in the Windows Filtering Platform with
fresh ones from the settings. The daemon does this itself at start; this is
for putting things right by hand. The filters stay, across restarts of the
machine, until `desk-gate service uninstall`. Needs an elevated prompt.
"
        } else {
            "\
Replaces the table `inet desk_gate` with a fresh one in which nobody is let
in. The daemon does this itself at start; this is for putting things right by
hand. Needs CAP_NET_ADMIN: run it with sudo.
"
        },
    },
    CommandHelp {
        name: "close",
        args: "",
        summary: if cfg!(windows) {
            "see that the block filters are in place, and load them if not"
        } else {
            "shut the gate now; what the unit runs after the daemon stops"
        },
        detail: if cfg!(windows) {
            "\
Checks that desk-gate's block filters are in the firewall as the settings
describe them, and loads them afresh if they are not. Needs an elevated
prompt.

It cannot shut a gate that a running daemon holds open: what lets the
clients in belongs to the daemon's process, and goes when that stops. Use
`desk-gate block` to keep the gate shut, or `desk-gate service stop`. With
no daemon running the gate is shut already.
"
        } else {
            "\
Refuses new connections from the gated clients at once, and leaves their
established ones drain_seconds before they are reset. A running daemon opens
the gate again on its next tick if the desk is free: use `desk-gate block` to
keep it shut. If the table is missing, or is another version's, it is loaded
afresh with the clients blocked. Needs CAP_NET_ADMIN: run it with sudo.
"
        },
    },
    CommandHelp {
        name: "probe",
        args: "[SECONDS]",
        summary: "show what desk-gate can read on this machine; changes nothing",
        detail: if cfg!(windows) {
            "\
Prints the configuration, who owns desk-gate's directories and who may
change them, the service's state, what desk-gate has in the firewall (from
an elevated prompt), available memory, and the sessions and which one
counts as the desk. With SECONDS it also opens the idle source with that
threshold and prints its reports for three times as long: stop touching the
keyboard and pointer to see `idle`.

Use it to check a machine before relying on the gate there.
"
        } else {
            "\
Prints the configuration, available memory, the login sessions and which one
counts as the desk, and whether the kernel log can be read. With SECONDS, and
run inside a graphical session, it also opens the idle source with that
threshold and prints its reports for three times as long: stop touching the
keyboard and pointer to see `idle`.

Use it to check a desktop or distribution before relying on the gate there.
"
        },
    },
    #[cfg(windows)]
    CommandHelp {
        name: "service",
        args: "install|uninstall|start|stop",
        summary: "register, start, stop or remove the Windows service",
        detail: "\
The daemon runs as a Windows service, as the local system account, and
starts with the machine. All four need an elevated prompt.

  install    registers the service to run this program where it is now,
             makes C:\\ProgramData\\desk-gate for administrators alone to
             change, and writes desk-gate.toml there if there is none. It
             starts nothing. Do it again after moving the program.
  start      starts it and waits until the gate is in place.
  stop       stops it. The clients are then blocked, and their open
             connections are cut at once, not after drain_seconds.
  uninstall  stops it, removes the service, and removes desk-gate's
             filters from the firewall, so that nobody is gated any more.
             The settings and the log are left.

If the service fails, Windows starts it again, and meanwhile the clients
are blocked. Its log is C:\\ProgramData\\desk-gate\\desk-gate.log.
",
    },
    CommandHelp {
        name: "completions",
        args: "bash|zsh|fish",
        summary: "print the completion script for a shell",
        detail: if cfg!(windows) {
            "\
Prints the script on standard output, for a bash, zsh or fish running on
Windows. They do not know the `service` command.
"
        } else {
            "\
Prints the script on standard output. The release tarball's install.sh puts
all three where each shell looks, so this is for other layouts, for example:

  desk-gate completions fish > ~/.config/fish/completions/desk-gate.fish
"
        },
    },
    CommandHelp {
        name: "help",
        args: "[COMMAND]",
        summary: "this list, or one command in full",
        detail: "\
`desk-gate COMMAND --help` prints the same as `desk-gate help COMMAND`.
",
    },
    CommandHelp {
        name: "version",
        args: "",
        summary: "print the version (also --version)",
        detail: "",
    },
];

/// What `desk-gate help` prints.
pub fn usage() -> String {
    let mut text = String::from(
        "\
desk-gate: keep automated clients (a CI runner, a batch pipeline) off this
machine's GPU services while someone is using the desktop, and let them back
in when it is locked, idle for a while, logged out or switched away.

Usage: desk-gate [COMMAND]        (with no command: status)

",
    );
    for command in COMMANDS {
        let _ = writeln!(text, "  {:<15} {}", command.name, command.summary);
    }
    text.push_str(
        "
`desk-gate help COMMAND` says more about one command.
DURATION is a number and a unit, or several: 4hours, 90min, '2 hours 30 min'.

",
    );
    text.push_str(if cfg!(windows) {
        "\
Files: C:\\ProgramData\\desk-gate\\desk-gate.toml (settings)
       C:\\ProgramData\\desk-gate\\run\\state     (the verdict, for other tools)
Log:   C:\\ProgramData\\desk-gate\\desk-gate.log  (the service's)
"
    } else {
        "\
Files: /etc/desk-gate/desk-gate.toml (settings; see desk-gate.toml.example)
       /run/desk-gate/state          (the verdict, for other tools to read)
Logs:  journalctl -u desk-gate       journalctl --user -u desk-gate-agent
"
    });
    text.push_str(
        "\
Exit status: 0 done; 1 failed, with the reason on standard error; 2 not a
command line desk-gate understands.
",
    );
    text
}

fn command_help(command: &CommandHelp) -> String {
    let mut text = format!("Usage: desk-gate {}", command.name);
    if !command.args.is_empty() {
        text.push(' ');
        text.push_str(command.args);
    }
    let _ = write!(text, "\n\n{}.\n", capitalised(command.summary));
    if !command.detail.is_empty() {
        text.push('\n');
        text.push_str(command.detail);
    }
    text
}

fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

fn find(name: &str) -> Option<&'static CommandHelp> {
    COMMANDS.iter().find(|command| command.name == name)
}

/// The runtime directory. `DESK_GATE_RUN` is for tests only: the systemd
/// unit creates the real one.
fn run_dir() -> PathBuf {
    #[cfg(not(windows))]
    let default = || PathBuf::from("/run/desk-gate");
    #[cfg(windows)]
    let default = crate::platform::windows::default_run_dir;
    std::env::var_os("DESK_GATE_RUN").map_or_else(default, PathBuf::from)
}

fn config_path() -> PathBuf {
    #[cfg(not(windows))]
    let default = || PathBuf::from(config::DEFAULT_PATH);
    #[cfg(windows)]
    let default = || crate::platform::windows::data_dir().join("desk-gate.toml");
    std::env::var_os("DESK_GATE_CONFIG").map_or_else(default, PathBuf::from)
}

fn fail(message: impl std::fmt::Display) -> ExitCode {
    eprintln!("desk-gate: {message}");
    ExitCode::FAILURE
}

/// A command line that can't be understood: what is wrong, the command's
/// synopsis, and where the rest is. Exit status 2.
fn misuse(command: &CommandHelp, message: impl std::fmt::Display) -> ExitCode {
    eprintln!("desk-gate: {message}");
    eprintln!("Usage: desk-gate {} {}", command.name, command.args);
    eprintln!("Try 'desk-gate help {}'.", command.name);
    ExitCode::from(2)
}

pub fn main(args: &[String]) -> ExitCode {
    let name = match args.first().map(String::as_str) {
        None => "status",
        Some("-h" | "--help") => "help",
        Some("-V" | "--version") => "version",
        Some(name) => name,
    };
    let rest = args.get(1..).unwrap_or_default();
    let Some(command) = find(name) else {
        eprintln!("desk-gate: '{name}' is not a desk-gate command\n");
        eprint!("{}", usage());
        return ExitCode::from(2);
    };
    if command.name != "help" && rest.iter().any(|arg| arg == "-h" || arg == "--help") {
        print!("{}", command_help(command));
        return ExitCode::SUCCESS;
    }
    // Most commands take nothing, or one optional word.
    let at_most = |most: usize| match rest.get(most) {
        Some(extra) => Err(misuse(command, format!("unexpected argument '{extra}'"))),
        None => Ok(()),
    };
    let run = || -> Result<ExitCode, ExitCode> {
        Ok(match command.name {
            "status" => match rest {
                [] => status(false),
                [flag] if flag == "--json" => status(true),
                [other, ..] => misuse(command, format!("unexpected argument '{other}'")),
            },
            "allow" => {
                at_most(1)?;
                set_override(command, Mode::Allow, rest.first())
            }
            "block" => {
                at_most(1)?;
                set_override(command, Mode::Block, rest.first())
            }
            "auto" => {
                at_most(0)?;
                steer(&Request::Auto)
            }
            "config" => configure(command, rest),
            "check" => match rest {
                [] => check(false),
                [flag] if flag == "--json" => check(true),
                [other, ..] => misuse(command, format!("unexpected argument '{other}'")),
            },
            "daemon" => {
                at_most(0)?;
                daemon()
            }
            #[cfg(windows)]
            "agent" => match rest {
                [] => run_agent(true),
                [flag] if flag == "--service" => run_agent(false),
                [other, ..] => misuse(command, format!("unexpected argument '{other}'")),
            },
            #[cfg(not(windows))]
            "agent" => {
                at_most(0)?;
                run_agent(true)
            }
            "load" => {
                at_most(0)?;
                load()
            }
            "close" => {
                at_most(0)?;
                close()
            }
            "probe" => {
                at_most(1)?;
                probe(command, rest.first())
            }
            #[cfg(windows)]
            "service" => service(command, rest),
            "completions" => {
                at_most(1)?;
                completions(command, rest.first())
            }
            "help" => match rest {
                [] => {
                    print!("{}", usage());
                    ExitCode::SUCCESS
                }
                [flag] if flag == "-h" || flag == "--help" => {
                    print!("{}", usage());
                    ExitCode::SUCCESS
                }
                [name] => match find(name) {
                    Some(about) => {
                        print!("{}", command_help(about));
                        ExitCode::SUCCESS
                    }
                    None => misuse(command, format!("'{name}' is not a desk-gate command")),
                },
                [_, extra, ..] => misuse(command, format!("unexpected argument '{extra}'")),
            },
            _ => {
                at_most(0)?;
                println!("desk-gate {}", crate::VERSION);
                ExitCode::SUCCESS
            }
        })
    };
    run().unwrap_or_else(|code| code)
}

const BASH_COMPLETION: &str = include_str!("../packaging/completions/desk-gate.bash");
const ZSH_COMPLETION: &str = include_str!("../packaging/completions/_desk-gate");
const FISH_COMPLETION: &str = include_str!("../packaging/completions/desk-gate.fish");

fn completions(command: &CommandHelp, shell: Option<&String>) -> ExitCode {
    let script = match shell.map(String::as_str) {
        Some("bash") => BASH_COMPLETION,
        Some("zsh") => ZSH_COMPLETION,
        Some("fish") => FISH_COMPLETION,
        Some(other) => {
            return misuse(
                command,
                format!("no completions for '{other}': bash, zsh and fish are the shells covered"),
            );
        }
        None => return misuse(command, "say which shell: bash, zsh or fish"),
    };
    print!("{script}");
    ExitCode::SUCCESS
}

/// What `status --json` prints: the daemon's status with `running` in front,
/// or `running: false` alone.
#[derive(serde::Serialize)]
struct JsonStatus {
    running: bool,
    #[serde(flatten)]
    status: Option<crate::protocol::Status>,
}

fn print_json(status: Option<crate::protocol::Status>) {
    let json = JsonStatus {
        running: status.is_some(),
        status,
    };
    // Plain values only: this cannot fail.
    println!("{}", serde_json::to_string(&json).unwrap_or_default());
}

/// Why the daemon said no, with what to do about it where that is known.
fn refusal(error: &str) -> String {
    let next = match error {
        #[cfg(windows)]
        control::NOT_THE_DESK | control::NOT_THE_DESK_SETTINGS => {
            ": run it as the user logged in at the desk, or from an elevated prompt"
        }
        #[cfg(windows)]
        control::GATED => ": use an account that is not in `users`",
        #[cfg(not(windows))]
        control::NOT_THE_DESK | control::NOT_THE_DESK_SETTINGS => {
            ": run it as the user logged in at the desk, or with sudo"
        }
        #[cfg(not(windows))]
        control::GATED => ": use an account that is not in `users`, or sudo",
        control::NO_STATE => ": the daemon has only just started; try again in a moment",
        _ => "",
    };
    format!("{error}{next}")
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
        _ => fail(refusal(
            response
                .error
                .as_deref()
                .unwrap_or("the daemon gave no answer"),
        )),
    }
}

/// Why the socket could not be reached, and what to do next.
fn unreachable(run: &std::path::Path, error: &std::io::Error) -> String {
    let socket = server::socket_path(run);
    match error.kind() {
        #[cfg(not(windows))]
        std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused => format!(
            "the daemon is not running (nothing answers at {}).\n\
             Start it:    sudo systemctl start desk-gate\n\
             If it fails: journalctl -u desk-gate -e",
            socket.display()
        ),
        #[cfg(windows)]
        std::io::ErrorKind::NotFound => format!(
            "the daemon is not running (nothing answers at {}).\n\
             Start it:    desk-gate service start   (from an elevated prompt)\n\
             If it fails: see {}",
            socket.display(),
            crate::platform::windows::log_path().display()
        ),
        _ => format!("can't reach the daemon at {}: {error}", socket.display()),
    }
}

fn status(json: bool) -> ExitCode {
    let run = run_dir();
    let mut client = match Client::connect(&run) {
        Ok(client) => client,
        Err(e) => {
            // The first line goes to standard output, for whatever
            // reads it; what to do about it goes to standard error.
            if json {
                print_json(None);
            } else {
                println!("{NOT_RUNNING}");
            }
            return fail(unreachable(&run, &e));
        }
    };
    match client.ask(&Request::Status) {
        Ok(response) if json => match response.status {
            Some(status) if response.ok => {
                print_json(Some(status));
                ExitCode::SUCCESS
            }
            _ => {
                print_json(None);
                fail(refusal(
                    response
                        .error
                        .as_deref()
                        .unwrap_or("the daemon gave no answer"),
                ))
            }
        },
        Ok(response) => print_status(response),
        Err(e) => fail(unanswered(&e)),
    }
}

fn unanswered(error: &std::io::Error) -> String {
    #[cfg(not(windows))]
    let look = "; see journalctl -u desk-gate -e";
    #[cfg(windows)]
    let look = "; see the service's log in C:\\ProgramData\\desk-gate";
    format!("the daemon did not answer ({error}){look}")
}

fn set_override(command: &CommandHelp, mode: Mode, duration: Option<&String>) -> ExitCode {
    let seconds = match duration {
        None => None,
        Some(text) => match duration::parse(text) {
            Some(seconds) => Some(seconds),
            None => {
                return misuse(
                    command,
                    format!(
                        "can't read duration '{text}': give a number and a unit, such as 4hours, 90min or '2 hours 30 min'"
                    ),
                );
            }
        },
    };
    steer(&Request::Override { mode, seconds })
}

fn steer(request: &Request) -> ExitCode {
    let run = run_dir();
    let mut client = match Client::connect(&run) {
        Ok(client) => client,
        Err(e) => return fail(unreachable(&run, &e)),
    };
    match client.ask(request) {
        Ok(response) => print_status(response),
        Err(e) => fail(unanswered(&e)),
    }
}

/// `check`: what the daemon says of the gate, then what is behind it.
fn check(json: bool) -> ExitCode {
    let run = run_dir();
    let mut client = match Client::connect(&run) {
        Ok(client) => client,
        Err(e) => return fail(unreachable(&run, &e)),
    };
    let mut ask = |request| match client.ask(&request) {
        Ok(response) if response.ok => Ok(response),
        Ok(response) => Err(refusal(
            response
                .error
                .as_deref()
                .unwrap_or("the daemon gave no answer"),
        )),
        Err(e) => Err(unanswered(&e)),
    };
    let answers = ask(Request::Status).and_then(|status| Ok((status, ask(Request::Settings)?)));
    let (status, settings) = match answers {
        Ok((status, settings)) => (status.status, settings.settings),
        Err(e) => return fail(e),
    };
    let (Some(status), Some(settings)) = (status, settings) else {
        return fail("the daemon gave no answer");
    };
    // A daemon that can't say, as one from before an upgrade, is no reason to
    // leave out the rest.
    let refusals = ask(Request::Refusals).ok().and_then(|r| r.refusals);
    let findings = check::run(&status, &settings, refusals.as_ref(), &SystemZone::new());
    if json {
        // Plain values only: this cannot fail.
        println!("{}", serde_json::to_string(&findings).unwrap_or_default());
    } else {
        print!("{}", all_findings(&findings));
    }
    if findings
        .iter()
        .any(|finding| finding.outcome == check::Outcome::Problem)
    {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

fn all_findings(findings: &[check::Finding]) -> String {
    let mut text = String::new();
    let mut port = None;
    for finding in findings {
        if finding.port != port {
            port = finding.port;
            if let Some(port) = port {
                let _ = writeln!(text, "\nport {port}");
            }
        }
        let outcome = match finding.outcome {
            check::Outcome::Fine => "ok",
            check::Outcome::Note => "note",
            check::Outcome::Problem => "problem",
        };
        let _ = writeln!(text, "  {outcome:<8} {}", finding.says);
        if let Some(advice) = &finding.advice {
            let _ = writeln!(text, "  {:<8} {advice}", "");
        }
    }
    text
}

/// `config`: what is asked of the daemon, and how the answer is shown.
fn configure(command: &CommandHelp, args: &[String]) -> ExitCode {
    let json = args.iter().any(|arg| arg == "--json");
    let words: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|arg| *arg != "--json")
        .collect();
    if let Some(flag) = words.iter().find(|word| word.starts_with("--")) {
        return misuse(command, format!("unexpected argument '{flag}'"));
    }
    let list = |name: &str| {
        List::ALL
            .into_iter()
            .find(|list| list.name() == name)
            .ok_or_else(|| {
                misuse(
                    command,
                    format!("'{name}' is not a list: sources, users and ports are"),
                )
            })
    };
    let number = |name: &str| Number::ALL.into_iter().find(|number| number.name() == name);
    let mut only = None;
    let request = match words.as_slice() {
        [] | ["get"] => Request::Settings,
        ["get", name] => {
            if number(name).is_none() && !List::ALL.iter().any(|list| list.name() == *name) {
                return misuse(command, format!("no setting '{name}' can be shown"));
            }
            only = Some(*name);
            Request::Settings
        }
        [verb @ ("add" | "remove"), name, value] => {
            let list = match list(name) {
                Ok(list) => list,
                Err(code) => return code,
            };
            let value = (*value).to_string();
            if *verb == "add" {
                Request::Add { list, value }
            } else {
                Request::Remove { list, value }
            }
        }
        ["label", client, label] => Request::Label {
            list: list_of(client),
            value: (*client).to_string(),
            label: Some((*label).to_string()),
        },
        ["unlabel", client] => Request::Label {
            list: list_of(client),
            value: (*client).to_string(),
            label: None,
        },
        ["set", name, value] => {
            let Some(setting) = number(name) else {
                return misuse(command, format!("'{name}' can't be set here"));
            };
            let value = match (*value, value.parse()) {
                ("default", _) => None,
                (_, Ok(value)) => Some(value),
                _ => {
                    return misuse(
                        command,
                        format!("'{value}' is neither a whole number nor 'default'"),
                    );
                }
            };
            Request::Set { setting, value }
        }
        ["get" | "unlabel", _, extra, ..]
        | ["add" | "remove" | "label" | "set", _, _, extra, ..] => {
            return misuse(command, format!("unexpected argument '{extra}'"));
        }
        ["add" | "remove", ..] => return misuse(command, "say which list, and what"),
        ["label", ..] => return misuse(command, "say which client, and what to call it"),
        ["unlabel"] => return misuse(command, "say which client"),
        ["set", ..] => return misuse(command, "say which setting, and its value"),
        [other, ..] => return misuse(command, format!("unexpected argument '{other}'")),
    };
    let run = run_dir();
    let mut client = match Client::connect(&run) {
        Ok(client) => client,
        Err(e) => return fail(unreachable(&run, &e)),
    };
    let response = match client.ask(&request) {
        Ok(response) => response,
        Err(e) => return fail(unanswered(&e)),
    };
    let settings = match response.settings {
        Some(settings) if response.ok => settings,
        _ => {
            return fail(refusal(
                response
                    .error
                    .as_deref()
                    .unwrap_or("the daemon gave no answer"),
            ));
        }
    };
    if json {
        // Plain values only: this cannot fail.
        println!("{}", serde_json::to_string(&settings).unwrap_or_default());
    } else if let Some(name) = only {
        print!("{}", one_setting(&settings, name));
    } else {
        print!("{}", all_settings(&settings));
    }
    ExitCode::SUCCESS
}

/// Which list a client is in: an address is a machine, anything else a user.
fn list_of(client: &str) -> List {
    match client.parse::<std::net::IpAddr>() {
        Ok(_) => List::Sources,
        Err(_) => List::Users,
    }
}

/// The value alone, for scripts: a list has one entry to a line.
fn one_setting(settings: &protocol::Settings, name: &str) -> String {
    let mut text = String::new();
    for list in List::ALL.into_iter().filter(|list| list.name() == name) {
        for entry in settings.list(list) {
            let _ = writeln!(text, "{entry}");
        }
    }
    for number in Number::ALL.into_iter().filter(|n| n.name() == name) {
        let _ = writeln!(text, "{}", settings.number(number).value);
    }
    text
}

/// `probe`'s line on the installed memory, and the floor that follows.
fn print_installed(installed: crate::platform::Result<u64>) {
    let floor = memory::automatic_floor_mib(installed.as_ref().ok().copied());
    match installed {
        Ok(mib) => println!("installed memory: {mib} MiB (automatic floor: {floor} MiB)"),
        Err(e) => println!("installed memory: unreadable ({e}; automatic floor: {floor} MiB)"),
    }
}

fn all_settings(settings: &protocol::Settings) -> String {
    let mut text = String::new();
    for list in List::ALL {
        let entries = match settings.list(list) {
            [] => "(none)".to_string(),
            entries => entries.join(" "),
        };
        let _ = writeln!(text, "{:<27} {entries}", list.name());
    }
    for (client, label) in settings.labels.iter().flatten() {
        let _ = writeln!(text, "{:<27} {client} = {label}", "label");
    }
    for number in Number::ALL {
        let value = settings.number(number);
        let from = if value.value == value.default {
            " (default)"
        } else {
            ""
        };
        let _ = writeln!(text, "{:<27} {}{from}", number.name(), value.value);
    }
    let _ = writeln!(text, "\nin {}", settings.file);
    text
}

#[cfg(not(windows))]
/// The settings, from `desk-gate.toml`.
fn store() -> Result<Store, config::ConfigError> {
    Store::load(
        config_path(),
        Box::new(|users| {
            let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
            let missing = users
                .iter()
                .filter(|user| config::resolve_uids(std::slice::from_ref(user), &passwd).is_empty())
                .cloned()
                .collect();
            (config::resolve_uids(users, &passwd), missing)
        }),
        true,
        memory::automatic_floor_mib(ProcMeminfo::new().installed_mib().ok()),
    )
}

#[cfg(not(windows))]
/// What an `nft` failure most likely means for whoever ran the command.
fn firewall_hint(error: &crate::platform::BackendError) -> String {
    if error.0.contains("Operation not permitted") {
        format!("{error}: changing the firewall needs CAP_NET_ADMIN (run this with sudo)")
    } else {
        error.to_string()
    }
}

#[cfg(not(windows))]
fn load() -> ExitCode {
    enforce(|enforcer, _| enforcer.load_blocked())
}

#[cfg(not(windows))]
fn close() -> ExitCode {
    // What is left of a drain is not known here; give the full time.
    enforce(|enforcer, drain| {
        close_or_reload(enforcer, drain, &|line| eprintln!("desk-gate: {line}"))
    })
}

/// The idle source for this session, whichever the desktop offers.
#[cfg(not(windows))]
fn open_idle(threshold: Duration) -> crate::platform::Result<Box<dyn IdleSource>> {
    idle::open(threshold)
}

#[cfg(not(windows))]
/// `load` and `close`: one enforcement step, for the unit's `ExecStopPost`
/// and for a person putting things right by hand.
fn enforce(
    step: impl FnOnce(&mut NftEnforcer, Duration) -> crate::platform::Result<()>,
) -> ExitCode {
    let gate = match store() {
        Ok(store) => store.effective().gate,
        Err(e) => return fail(e),
    };
    let drain = Duration::from_secs(gate.drain_seconds);
    match NftEnforcer::new(gate).and_then(|mut enforcer| step(&mut enforcer, drain)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail(firewall_hint(&e)),
    }
}

pub enum Wake {
    /// Something changed: decide again now.
    Kick,
    Stop,
}

#[cfg(not(windows))]
/// The daemon must not be root: it needs one capability, and the unit gives
/// it exactly that.
fn refuse_root(uid: u32) -> Result<(), &'static str> {
    if uid == 0 {
        return Err(
            "the daemon must run as its own unprivileged user with CAP_NET_ADMIN, not root.\n\
             Start it with: sudo systemctl start desk-gate (the unit sets the user and the capability)",
        );
    }
    Ok(())
}

/// The decision loop: a tick now, then one after every wake and at least
/// every `poll`, until a stop is asked for (`Ok`) or a tick fails.
///
/// Whatever wakes the daemon sends [`Wake::Kick`]: the socket (an override,
/// an idle report), the logind watcher (a lock, an unlock, a session coming
/// or going) and the kernel-log follower. The poll is only the fallback.
pub fn run_loop<E>(
    woken: &mpsc::Receiver<Wake>,
    poll: Duration,
    mut tick: impl FnMut() -> Result<(), E>,
) -> Result<(), E> {
    loop {
        tick()?;
        match woken.recv_timeout(poll) {
            Ok(Wake::Stop) | Err(RecvTimeoutError::Disconnected) => return Ok(()),
            Err(RecvTimeoutError::Timeout) => {}
            Ok(Wake::Kick) => {
                // Changes come in bursts (logind sends several signals for
                // one unlock): let the burst land, then decide once.
                std::thread::sleep(Duration::from_millis(50));
                while let Ok(more) = woken.try_recv() {
                    if matches!(more, Wake::Stop) {
                        return Ok(());
                    }
                }
            }
        }
    }
}

#[cfg(not(windows))]
fn say(line: &str) {
    println!("{line}");
}

#[cfg(not(windows))]
fn daemon() -> ExitCode {
    // Root would work, and is exactly what this design is for avoiding: the
    // daemon needs CAP_NET_ADMIN and nothing else.
    if let Err(refusal) = refuse_root(own_uid()) {
        return fail(refusal);
    }
    let store = match store() {
        Ok(store) => store,
        Err(e) => return fail(e),
    };
    let Effective {
        config,
        limits,
        gate,
        gated,
        missing,
    } = store.effective();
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
        return fail(format!(
            "{}: {e} (desk-gate.service creates it; the daemon is not meant to be run by hand)",
            run.display()
        ));
    }
    crate::daemon::tidy(&run, &mut |line| say(line));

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
    let enforcer = match NftEnforcer::new(gate) {
        Ok(enforcer) => enforcer,
        Err(e) => return fail(e),
    };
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
    )
    .with_store(store);

    // The table goes in, blocked, before anything can ask for anything.
    if let Err(e) = daemon.start() {
        return fail(format!(
            "can't load the firewall table: {}",
            firewall_hint(&e).replace(
                "run this with sudo",
                "desk-gate.service grants it; the daemon is not meant to be run by hand"
            )
        ));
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
    // systemd is told the daemon is up only after the first decision: the
    // table is loaded, the socket is listening and the state file is written.
    // Whatever is ordered after the unit starts no earlier than that.
    let mut announced = false;
    let looped = run_loop(&woken, poll, || {
        daemon.tick(clock::now())?;
        if !announced {
            announced = true;
            if let Err(e) = notify::ready() {
                say(&format!(
                    "warning: can't tell the service manager the daemon is ready: {e}"
                ));
            }
        }
        Ok::<(), crate::platform::BackendError>(())
    });
    let _ = notify::stopping();
    let code = match looped {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail(format!(
            "{e}\nStopping; systemd starts the daemon again, and the clients stay blocked meanwhile."
        )),
    };
    daemon.stop(clock::now());
    let _ = std::fs::remove_file(server::socket_path(&run));
    code
}

/// The agent. With `stay` it outlives the daemon and waits for the next
/// one, as a unit of its own must. Without, it ends when there is no daemon
/// to talk to: the Windows service starts its agents itself, and one left
/// over from a daemon that died would be a second agent beside the new
/// daemon's.
fn run_agent(stay: bool) -> ExitCode {
    let run = run_dir();
    let mut waiting_said = false;
    // Whether this process has spoken to a daemon before, and whether it
    // has already said that the daemon is another version.
    let mut reconnected = false;
    let mut differs_said = false;
    let mut missing_program_checks = 0;
    loop {
        let mut client = match Client::connect(&run) {
            Ok(client) => client,
            Err(e) => {
                if !agent::installed_program_exists() {
                    missing_program_checks += 1;
                    if missing_program_checks >= 2 {
                        eprintln!("desk-gate agent: the installed program was removed; ending");
                        // The user unit has Restart=always. This deliberate exit
                        // must not start the now-missing program every five seconds.
                        return ExitCode::from(78);
                    }
                } else {
                    missing_program_checks = 0;
                }
                if !stay {
                    return fail(format!("agent: no daemon to report to ({e})"));
                }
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
        // Only misses in a row count: one now and one at an upgrade weeks
        // later are not an uninstall.
        missing_program_checks = 0;
        let mut ask = |request: &Request| client.ask(request);
        let hello = match agent::hello(&mut ask) {
            Ok(hello) => hello,
            Err(e) => {
                eprintln!("desk-gate agent: {e}");
                std::thread::sleep(Duration::from_secs(5));
                continue;
            }
        };
        let daemon_version = hello.daemon_version.as_deref();
        match agent::upgrade(
            daemon_version,
            crate::VERSION,
            reconnected,
            agent::program_replaced(),
        ) {
            Upgrade::Current => differs_said = false,
            // Not a failure: whatever started this agent (its unit, or the
            // Windows service) starts the installed program in its place.
            Upgrade::Leave => {
                println!(
                    "desk-gate agent: the daemon is now {}, and this agent is {}; ending, to be started again as the installed version",
                    daemon_version.unwrap_or("another version"),
                    crate::VERSION
                );
                return ExitCode::SUCCESS;
            }
            Upgrade::Differs if !differs_said => {
                eprintln!(
                    "desk-gate agent: warning: the daemon is {}, and this agent is {}; has the daemon been restarted since the upgrade, and is there one install only?",
                    daemon_version.unwrap_or("another version"),
                    crate::VERSION
                );
                differs_said = true;
            }
            Upgrade::Differs => {}
        }
        reconnected = true;
        let threshold = hello.threshold;
        let mut source = match open_idle(threshold) {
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
        match agent::report(source.as_mut(), threshold, &mut ask, &mut |line| {
            println!("desk-gate agent: {line}")
        }) {
            Ended::Daemon(e) if !stay => {
                return fail(format!("agent: lost the daemon ({e})"));
            }
            Ended::Daemon(e) => {
                eprintln!("desk-gate agent: lost the daemon ({e}); reconnecting");
                std::thread::sleep(Duration::from_secs(5));
            }
            Ended::Source(e) => return fail(format!("agent: {e}")),
            Ended::Threshold => {
                println!("desk-gate agent: what counts as idle has changed; starting over");
            }
        }
    }
}

/// How far back `probe` looks for a GPU fault. The cooldown is no guide: it is
/// usually off.
#[cfg(not(windows))]
const PROBE_LOOK_BACK_SECONDS: u64 = 24 * 60 * 60;

#[cfg(not(windows))]
/// Shows what the backends read on this machine, changing nothing: for
/// checking a new desktop or distribution before trusting the gate on it.
fn probe(command: &CommandHelp, idle_seconds: Option<&String>) -> ExitCode {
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
    let time = SystemZone::new();
    let effective = store().map(|store| store.effective());
    match effective {
        Ok(Effective {
            config,
            gate,
            missing,
            ..
        }) => {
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
    print_installed(ProcMeminfo::new().installed_mib());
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
    match KernelLog::new(PROBE_LOOK_BACK_SECONDS, Arc::new(|| ())).last_fault() {
        Ok(Some(at)) => println!(
            "kernel log: readable; last amdgpu fault at {}",
            time.day_hhmm(at as u64)
        ),
        Ok(None) => println!("kernel log: readable; no amdgpu fault in the last day"),
        Err(e) => println!("kernel log: unavailable ({e})"),
    }
    let Some(seconds) = idle_seconds else {
        println!("idle: not tried (give a number of seconds, in a graphical session, to try it)");
        return ExitCode::SUCCESS;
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Instant;

    #[cfg(not(windows))]
    #[test]
    fn the_daemon_refuses_to_run_as_root() {
        let refusal = refuse_root(0).unwrap_err();
        assert!(refusal.contains("not root"), "{refusal}");
        assert!(refusal.contains("systemctl start desk-gate"), "{refusal}");
        assert_eq!(refuse_root(1000), Ok(()));
        assert_eq!(refuse_root(u32::MAX), Ok(()));
    }

    /// What wakes the daemon (a logind signal, a request on the socket, a
    /// GPU fault) must cause a decision at once, not at the next poll.
    #[test]
    fn a_kick_makes_the_loop_decide_at_once_and_a_stop_ends_it() {
        let (wake, woken) = mpsc::channel();
        let ticks = Arc::new(AtomicUsize::new(0));
        let started = Instant::now();
        let looping = std::thread::spawn({
            let ticks = Arc::clone(&ticks);
            // A poll far longer than the test: only a kick can cause a tick.
            move || {
                run_loop(&woken, Duration::from_secs(3600), || {
                    ticks.fetch_add(1, Ordering::SeqCst);
                    Ok::<(), ()>(())
                })
            }
        });
        let wait_for = |count: usize| {
            while ticks.load(Ordering::SeqCst) < count {
                assert!(
                    started.elapsed() < Duration::from_secs(10),
                    "no tick {count} after a kick"
                );
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        wait_for(1);
        // A burst of kicks is one decision, not three.
        for _ in 0..3 {
            wake.send(Wake::Kick).unwrap();
        }
        wait_for(2);
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(ticks.load(Ordering::SeqCst), 2);
        wake.send(Wake::Kick).unwrap();
        wait_for(3);
        wake.send(Wake::Stop).unwrap();
        assert_eq!(looping.join().unwrap(), Ok(()));
        assert_eq!(ticks.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn a_failed_tick_ends_the_loop_with_its_error() {
        let (_wake, woken) = mpsc::channel();
        assert_eq!(
            run_loop(&woken, Duration::from_secs(3600), || Err::<(), _>("gone")),
            Err("gone")
        );
    }

    #[test]
    fn every_command_is_listed_and_explained() {
        let usage = usage();
        for command in COMMANDS {
            assert!(
                usage.contains(&format!("\n  {:<15} ", command.name)),
                "{}",
                command.name
            );
            let help = command_help(command);
            assert!(help.starts_with(&format!("Usage: desk-gate {}", command.name)));
            assert!(
                help.lines().all(|line| line.chars().count() <= 80),
                "{help}"
            );
        }
        assert!(
            usage.lines().all(|line| line.chars().count() <= 80),
            "{usage}"
        );
    }

    #[test]
    fn the_completions_offer_every_command() {
        for (shell, script) in [
            ("bash", BASH_COMPLETION),
            ("zsh", ZSH_COMPLETION),
            ("fish", FISH_COMPLETION),
        ] {
            // The scripts are the Linux shells'; Windows's own command is
            // not in them.
            for command in COMMANDS.iter().filter(|c| c.name != "service") {
                assert!(
                    script
                        .split(|c: char| !(c.is_alphanumeric() || c == '-'))
                        .any(|word| word == command.name),
                    "{shell} completion lacks {}",
                    command.name
                );
            }
            assert!(script.contains("json"), "{shell}");
        }
    }
}
