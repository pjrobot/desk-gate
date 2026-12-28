# Changelog

## 0.2.0 (2026-12-28)

desk-gate is rewritten in Rust and replaces the bash script of 0.1. It does the same job:
one static binary is the daemon, an agent in your session, and the command line. Coming from
0.1, follow the
[upgrade steps](https://github.com/pjrobot/desk-gate/blob/main/docs/upgrading-from-0.1.md).

- **The daemon runs as its own user**, with `CAP_NET_ADMIN` and nothing else, no longer as you.
- **An agent in your session reports idle**, in place of `swayidle`. It works on KDE Plasma and
  GNOME, and an application that inhibits idle keeps the desk in use.
- **The settings are TOML**, in `/etc/desk-gate/desk-gate.toml`. `desk-gate migrate-config`
  writes it from 0.1's file.
- **There are packages** for Debian and Ubuntu, Fedora and openSUSE, and Arch, beside the
  tarball, for x86_64 and aarch64. The bare `desk-gate` script is no longer in a release.
- **IPv6 clients are gated**, and a lock or an unlock is acted on at once.
- **`status --json`, `probe`, `completions` and `help`** are new.
- **There is a Windows version**, a preview and not signed. It needs 0.2.0-rc.8 or later: the
  earlier candidates do not start on a new Windows.

Nothing but the version has changed since 0.2.0-rc.8. The sections of the release candidates
below have every change in full.

## 0.2.0-rc.8 (2026-12-28)

- **The Windows program starts on a new Windows.** It needed `VCRUNTIME140.dll`, which comes
  with other software and not with Windows. Without it the program ended at once and said
  nothing, and the installer reported success. The C runtime is now part of the program,
  and an install whose program cannot start fails.

## 0.2.0-rc.7 (2026-12-28)

0.2.0-rc.6 was tagged and never published: its Windows tests failed to run.

- **A D-Bus message with a header field `zbus` doesn't know no longer cuts desk-gate off from
  the bus** (RUSTSEC-2026-0724). `zbus` is now 6.9.0, and 5.19.1 where the tray app's own
  dependencies use the older line.

## 0.2.0-rc.5 (2026-12-25)

- **An application that inhibits idle over D-Bus or through logind keeps the desk in use.**
  The agent relied on the compositor to hold back its idle report, and KWin does that only
  for Wayland's own inhibitors: with one taken through `org.freedesktop.ScreenSaver` or
  `systemd-inhibit --what=idle`, the gate opened after the idle time. The agent now also
  asks Plasma and logind, and counts the idle time again from when the inhibitor is
  released. On a desktop other than Plasma, only logind's are added.
- **An agent left running across an upgrade is replaced.** An upgrade restarts the daemon
  and cannot reach into each person's session, so the agent there went on running the old
  program until the next login. The daemon now tells an agent its version, and an agent
  that finds its own program replaced, or reconnects to a daemon of another version, ends;
  its unit (or, on Windows, the service) starts the installed program in its place. An
  agent from 0.2.0-rc.4 or earlier does not know to do this: after upgrading from one,
  run `systemctl --user restart desk-gate-agent` or log in again.

## 0.2.0-rc.4 (2026-12-25)

- **A Windows backend, a preview never run on a real desktop.** The gate is Windows
  Filtering Platform filters: a persistent block with a boot-time twin, and a permit that
  Windows deletes when the daemon's process ends. The daemon runs as a service
  (`desk-gate service install|uninstall|start|stop`, from an elevated prompt), which reports
  running once the filters are loaded, the named pipe is listening and the first verdict is
  written, is told of session changes by Windows, is restarted if it fails, and starts the
  agent in each logged-in session. The named pipe stands where the socket does, and the
  peer's identity is taken from the pipe. The config, the state file and the log are in
  `C:\ProgramData\desk-gate`, which only SYSTEM and administrators can write.
  `daemon` runs it in the foreground; `load`, `close` and `probe` work there too. What it
  does not do: gate a local account's connections, cool down after a GPU reset, or keep
  established connections for the drain time when the service stops or dies (they are cut
  at once). Nothing is signed. Nothing changes on Linux. `docs/windows.md`
  says what has been run, all of it in CI.
- **The tray app reaches the daemon's named pipe on Windows.** Compiled and tested against a
  stand-in there; never run against a daemon.
- **A Windows installer (`.msi`), not signed.** It puts the program in
  Program Files and on `PATH`, and registers the service through `desk-gate service
  install`. A first install starts nothing; installing over a running service restarts it;
  an uninstall removes the service and desk-gate's firewall filters and leaves the config.
  CI installs, reinstalls and uninstalls it on a Windows runner.
- **Releases carry the Windows installer and program**, `desk-gate-windows-x86_64.msi` and
  `.exe`, with checksums and build attestations like the Linux files. They are not signed.
- **`desk-gate.exe` carries its product name and version**, as Explorer's Properties shows
  them.

## 0.2.0-rc.3 (2026-12-24)

- **Packages for Debian and Ubuntu (`.deb`), Fedora and openSUSE (`.rpm`) and Arch
  (`.pkg.tar.zst`)**, beside the tarball in each release, for x86_64 and aarch64. A package
  installs under `/usr`, creates the daemon's user, and writes a config only if there is
  none. It enables and starts nothing. An upgrade restarts a running daemon; a removal
  stops it and takes its table out of the firewall, and leaves the config. Each is
  installed and removed in a Debian, Fedora and Arch container before a release; the
  aarch64 ones are built and not run.
- **`desk-gate close` no longer fails against a firewall table that is not this
  version's.** The unit runs it after the daemon stops. On the restart that upgrades from
  0.1 it met 0.1's table, whose sets have other names, and the stop was reported as failed
  (nothing was let in). It now reloads the table blocked, as the daemon does, and says so.
  The same goes for no table at all.
- **`status` over the socket names the override in force**, with its mode and when it ends,
  also while the memory floor or the GPU cooldown comes before it. The state file and the
  reason strings are unchanged.
- **A tray app** (`app/`, not released) shows the gate's state in the system tray and asks the
  daemon for overrides. It is a client of the socket, with no privileges of its own; see
  `docs/tray-app.md`.

## 0.2.0-rc.2 (2026-12-24)

- **`status --json` has `desk`**: whether the desk alone would let the clients in
  (`free`) and why (`reason`), whatever the verdict is. Under an override or a safety
  block the verdict's reason does not say whether anyone is there, and 0.1's
  `/run/desk-gate/idle` file, which a tool could read for that, is not written by 0.2.
  The state file is unchanged.

## 0.2.0-rc.1 (2026-12-24)

A release candidate for 0.2.0, to be tried before it replaces 0.1 as the latest release.

desk-gate is rewritten in Rust: one static binary that is a privileged daemon, an agent in
your session, and the CLI. The bash script is retired. It does the same job, the state file
is unchanged, and the README has the [upgrade steps](README.md#upgrading-from-01). Linux
only, as before; Windows and macOS are planned.

### Changed for everyone upgrading

- **The daemon no longer runs as your desktop user.** It runs as its own system user,
  `desk-gate`, with `CAP_NET_ADMIN` only, under a hardened unit, and reads sessions from
  logind over D-Bus. The `User=` drop-in 0.1 needed must be removed. It watches whichever
  local graphical session is in the foreground, not one named user's.
- **Idle comes from an agent** in the graphical session (`desk-gate agent`, the
  `systemd --user` unit `desk-gate-agent.service`), which replaces `swayidle`. It tries the
  Wayland `ext-idle-notify-v1` protocol, then GNOME's Mutter idle monitor, then X11's
  XScreenSaver extension. With no agent connected, an unlocked session counts as in use.
- **Configuration is TOML**, `/etc/desk-gate/desk-gate.toml`, with the same settings under
  lower-case names (`DESK_GATE_OPEN_TTL` is `open_ttl`); see `desk-gate.toml.example`. An
  unknown setting is an error, and every config error names its line.
  **`desk-gate migrate-config`** writes the new file from an existing `desk-gate.conf`. It
  reads the old file as text and does not run it, so it takes plain assignments only: a
  value the old file computed (`$(...)`, `$VAR`) stops it with the line number and has to
  be carried over by hand. It never overwrites a config without `--force`, leaves the old
  file in place, and gives the new one the old one's mode.
- **Installing is a tarball and `install.sh`**, one tarball for x86_64 and one for aarch64,
  each with a SHA-256 file and a build provenance attestation. The release no longer
  carries a bare `desk-gate` script, so a download of
  `releases/latest/download/desk-gate` stops working. `install.sh` installs the binary, both
  units, the sysusers entry and shell completions, migrates a 0.1 config if there is one,
  and starts nothing.
- **The CLI talks to the daemon over a socket**, `/run/desk-gate/desk-gate.sock`, which
  checks who is asking: overrides are taken from the user at the desk or root, and never
  from a gated user. In 0.1 it was whoever could write to `/run/desk-gate`: the desktop
  user and root.
  `status` no longer needs `systemctl`.
- **Durations** are a number and a unit (`4hours`, `90min`, `2 hours 30 min`); GNU `date`
  is no longer what reads them, so its other forms (`tomorrow`, `next week`) are not
  accepted.
- **Fewer programs are needed.** `swayidle`, `ss`, `flock`, `setsid`, GNU `date`, `awk` and
  bash itself are no longer used. `nft` and `journalctl` still are.

### Behaviour that differs

- **One new reason string**: `unable to read session state`, a block, when logind can't be
  read. The script allowed in that case. The state file's path, its format and every other
  reason are unchanged.
- **The drain no longer depends on the daemon staying alive.** A second expiring set marks
  the drain time, and once it lapses the rules reset the gated clients' established
  connections, so a daemon killed while open or mid-drain still cuts them. At the deadline
  a live daemon also destroys the sockets over netlink, which replaces `ss -K`.
- **The unit is `Type=notify`.** The daemon tells systemd it is ready once the table is
  loaded, blocked, its socket is listening and the first verdict is written. A unit
  ordered after `desk-gate.service`, or one that `Requires=` it, starts no earlier than
  that; with 0.1's `Type=simple` plus `ExecStartPre` the table was loaded first too, so
  this keeps that promise. Units that name `desk-gate.service` need no change.
- **A stop signals the daemon alone** (`KillMode=mixed`), and it finishes the firewall
  update it is in before shutting the gate. An `nft` that is killed by a signal anyway is
  run once more, so a stop is never logged as a failed update.
- **A lock or an unlock is acted on at once**, from logind's signal. The script noticed
  either at its next poll, up to `poll_seconds` later.
- **A firewall table removed by another tool is reloaded, blocked, on the next tick**, and
  the log says so.
- **IPv6 sources** are gated, in the same table.
- **The table's sets changed**: `gated4`, `gated6`, `gated_uids`, and the flags `open` and
  `drain`, in place of `gated`, `open`, `gated_uids` and `open_uids`. Anything that read
  the sets directly needs to follow; the table's name and priority are the same.
- **A config that could not work stops the daemon at start**, with the line at fault:
  `open_ttl` not longer than `poll_seconds` (the gate would shut between renewals), no
  ports, a port of 0, `idle_minutes` or `poll_seconds` of 0, or an address that is a
  network. The script checked none of these.
- **No pid or idle-flag file** in `/run/desk-gate`. The state, override and
  `gpu-reset-last-event` files are as before. At start the daemon removes the `pid`,
  `idle` and `gpu-reset-source-warned` files a 0.1 watcher left there.
- **`status` with no daemon** prints the same line on standard output as 0.1, exits 1 as
  before, and now also says on standard error how to start the daemon.
- **A duration that can't be read** still exits 2; the message now says what a duration
  looks like.

### Added

- `desk-gate status --json`: the verdict as one JSON object, or `{"running":false}`.
- `desk-gate help [COMMAND]` and `--help` on every command. A command line that isn't
  understood says what was wrong and exits 2.
- `desk-gate completions bash|zsh|fish`; `install.sh` installs all three.
- `desk-gate probe [SECONDS]`: what desk-gate can read on this machine (sessions, memory,
  the kernel log, the idle source), changing nothing.
- `desk-gate load` and `desk-gate close` remain, for putting the table right by hand.
- Errors say what to do next: how to start a daemon that isn't running, who may set an
  override, which user must be able to read the config.
- `uninstall.sh`, beside `install.sh` in the tarball.

### Not in this release

- Gating a local client by its systemd unit or cgroup (`NFTSet=`). systemd fills such a
  set only when the unit starts, so a reloaded table would let that client through until
  its unit restarted. Gate it by user.

## 0.1.0 (2026-12-22)

First standalone release, extracted from a private workstation setup where it has gated a
CI runner and a batch pipeline off a desktop's Ollama since November 2026.

- Gates remote IPv4 clients by address and local users by socket owner, on one or more
  ports, with an nftables table of its own.
- Opens on lock, idle (swayidle, ext-idle-notify), logout or a session switched away from;
  closes when the desk is in use.
- Fails closed: allows expire unless the watcher renews them, and a restart starts blocked.
- Drains established connections after a block, once in-flight calls have had time to
  finish.
- Blocks on low available memory (with a resume margin) and after an amdgpu reset (with a
  cooldown), even during `allow`.
- `allow` and `block` overrides, with an optional duration.
- The watcher refuses to run as root.
