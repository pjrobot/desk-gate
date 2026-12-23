# Trying the Rust version

The Rust port is not released. The bash script is still what the README installs, and this page
is for trying the port on a machine where the script is already running, then going back.

## How the two sit side by side

The port installs under its own names, so nothing of the bash install is replaced:

| | bash | Rust trial |
| --- | --- | --- |
| Program | `/usr/local/bin/desk-gate` | `/usr/local/bin/desk-gate-rs` |
| Service | `desk-gate.service` | `desk-gate-rs.service` |
| Idle | `swayidle`, run by the watcher | `desk-gate-rs-agent.service`, a `systemd --user` unit |
| Runs as | the desktop's user | the `desk-gate` system user |
| Config | `/etc/desk-gate/desk-gate.conf` | `/etc/desk-gate/desk-gate.toml` |

They share two things, and so must never run at once: the firewall table `inet desk_gate`, and
`/run/desk-gate` with its state file (same path, same format, so whatever reads it keeps
working). The install adds a drop-in that makes `desk-gate-rs.service` conflict with
`desk-gate.service`: starting either one stops the other first. Each loads the whole table
afresh, blocked, when it starts.

Neither trial unit is enabled, so a reboot brings back the bash version. If the trial daemon
fails to start, the bash one has already stopped and left the table blocked: the gated clients
wait, and nothing is let through.

## Install

Build as yourself, then install as root. The install task never runs cargo as root.

```sh
cargo build --release --locked
sudo mise-tasks/install-rust      # read it first: it is short
```

It copies the binary, the two units, the drop-in, a sysusers entry and
`desk-gate.toml.example`. It starts, stops, enables and reloads nothing, and prints the commands
below. To see what it would install without touching the system, run it as yourself with
`DESTDIR=/some/empty/directory`.

### The config

If there is no `/etc/desk-gate/desk-gate.toml`, the task writes one: from
`/etc/desk-gate/desk-gate.conf` when that exists, otherwise from the example. An existing
`desk-gate.toml` is never overwritten. The same migration can be run by hand:

```sh
desk-gate-rs migrate-config --to -     # print it; nothing is written
sudo desk-gate-rs migrate-config       # /etc/desk-gate/desk-gate.conf -> desk-gate.toml
```

`--from` and `--to` name other files, and `--force` replaces an existing target. The old file
is left in place, and the new one gets its mode, never a wider one.

The old file was a shell script. The migration reads it as text and does not run it, so it
accepts only plain assignments (`DESK_GATE_PORTS="11434 8080"`, quoted or not) with comments and
blank lines. Anything else (`$(...)`, `$VAR`, backticks, a line that is not an assignment) stops
it with the line number, and nothing is written. **A value the old file computed has to be
carried over by hand**: work out what it comes to on this machine and write that in the TOML.
A setting it does not know is reported and left out.

The daemon runs as the `desk-gate` user and must be able to read the config: mode `0644`, or
group `desk-gate` with `0640`.

## Switch to it

```sh
sudo systemd-sysusers                      # creates the desk-gate user
sudo systemctl daemon-reload
sudo systemctl start desk-gate-rs          # stops desk-gate.service first
systemctl --user daemon-reload             # as yourself, no sudo
systemctl --user start desk-gate-rs-agent  # as yourself, in the graphical session
desk-gate-rs status
```

While the trial runs, use `desk-gate-rs` for `status`, `allow`, `block` and `auto`. The bash
`desk-gate status` will say its watcher is not running, which is true.

## What the trial should confirm

None of these has been run outside a test namespace, so they are the point of the trial:

- **The units start under systemd with their hardening**: `systemctl status desk-gate-rs`
  shows it running as `desk-gate`, and `journalctl -u desk-gate-rs` shows it loading the table
  and reading sessions, with no permission errors (the kernel log, logind over D-Bus, `nft`).
- **`/run/desk-gate` changes hands cleanly**: it was the desktop user's and becomes
  `desk-gate`'s; `ls -l /run/desk-gate` should show the state file and the socket.
- **The state file's contents**: `cat /run/desk-gate/state` is one line in the format the
  README gives, and whatever else reads it on the machine still does.
- **An idle transition**: leave the desk for `idle_minutes` with nothing inhibiting idle; the
  state goes to `allowed … idle for N+ min`, and back to `blocked … session N in use` on the
  first key or pointer movement. `journalctl --user -u desk-gate-rs-agent` says which idle source it chose.
- **An idle inhibitor is respected**: a playing video keeps the state at `session N in use`.
- **Lock and unlock**: locking allows at once (`session locked`), unlocking blocks at once.
- **The agent going away**: `systemctl --user stop desk-gate-rs-agent` leaves an unlocked
  session counted as in use.
- **Overrides**: `desk-gate-rs allow 10min`, `block`, `auto`, as the desktop's user.
- **The clients**: a gated client is refused while the desk is in use and gets through when
  it is not; a connection open when the desk comes back is cut after `drain_seconds`.
- **`sudo nft list table inet desk_gate`** shows the port, sources and users that were
  configured.

## Go back

```sh
systemctl --user stop desk-gate-rs-agent   # as yourself
sudo systemctl stop desk-gate-rs           # leaves the table blocked
sudo systemctl start desk-gate             # the bash version reloads its own table
desk-gate status
```

A reboot does the same.

## Remove it

```sh
sudo mise-tasks/uninstall-rust
sudo systemctl daemon-reload
systemctl --user daemon-reload
```

It refuses while `desk-gate-rs.service` is running. It removes what the install task put in
place and leaves `/etc/desk-gate/desk-gate.toml`, the `desk-gate` user (`sudo userdel
desk-gate`) and everything of the bash install.
