<p align="center">
  <img src="assets/icon.png" width="160" alt="">
</p>

<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: light)"
            srcset="assets/title-light.svg">
    <img src="assets/title-dark.svg"
         height="48" alt="desk-gate">
  </picture>
</h1>

Keep automated clients off your desktop's GPU while you are using it.
Keep automated clients off your desktop's GPU while you are using it.

You have one good GPU, and it is in the machine you sit at. A CI runner, a batch pipeline
or an agent on another box would happily use the Ollama on it at any hour, including while
you're in a game or a video call. desk-gate lets those clients in while the desktop is
locked, idle, logged out or switched away from, and refuses them, with a TCP reset, the
moment you come back. Everyone else (your own apps, a reverse proxy, the rest of the LAN)
is never affected.

It is one static binary and two systemd units, for Linux. Clients need no change: they see
a refused connection, the same as when the machine is off, so anything that already copes
with "desktop off" copes with this. Windows and macOS are planned and not yet available.

## How it works

- **A daemon decides and enforces.** `desk-gate daemon` runs as its own system user with
  one capability, `CAP_NET_ADMIN`. It reads the graphical session from logind (locked? in
  the foreground?), available memory and the kernel log, and re-decides on every lock,
  unlock, idle report and `desk-gate` command, and every `poll_seconds` besides.
- **An agent reports idle.** `desk-gate agent` runs in your graphical session, as you, with
  no privileges, and tells the daemon when there has been no input for `idle_minutes`. The
  daemon believes it only from the user whose session is at the desk. With no agent, an
  unlocked session counts as in use, so a missing or crashed agent keeps the clients out.
- **nftables does the refusing.** desk-gate loads its own table, `inet desk_gate`, beside
  whatever firewall you already run (ufw, firewalld or none). It rejects *new* connections
  to the gated ports from the gated addresses and, by socket owner, from gated local users.
- **It fails closed.** The gate is open only while the daemon keeps renewing an entry that
  expires after `open_ttl` seconds. A daemon that crashes, hangs or is killed leaves the
  clients blocked within a minute, and a restart reloads the table blocked. Anything the
  daemon can't read (memory, the sessions) blocks.
- **In-flight work gets to finish.** When the gate closes, established connections are
  left alone for `drain_seconds`, then reset, so a pooled keep-alive connection can't
  carry a whole batch past the block. The drain is a second expiring entry, so it runs out
  whether or not the daemon is still alive.
- **Two safety blocks override everything, including `allow`:**
  - available memory under `min_mem_available_mib` (with a resume margin so it doesn't
    flap), and
  - an amdgpu ring timeout, MES failure or GPU reset in the kernel log, which blocks for
    `gpu_reset_cooldown_minutes`; each new event extends it.
- **The CLI asks the daemon** over a Unix socket, `/run/desk-gate/desk-gate.sock`. Anyone
  may ask for the status. An override is taken only from the user at the desk or root, and
  never from a gated user; the daemon gets the caller's identity from the kernel, not from
  the request.

## Requirements

desk-gate checks real session state, so it only works where that state is available. This
table is exact about what has been run and what has only been written:

| Area | What it needs, and what it has been run on |
| --- | --- |
| **Operating system** | Linux. Windows and macOS are planned and not yet available. |
| **Architecture** | x86_64 and aarch64, as static binaries. The daemon that has run on a desktop was an x86_64 build from a checkout, linked against glibc. **The static x86_64 binary has run only in CI, where the tests run it; the aarch64 binary is built by every CI run and has never been run.** |
| **Init and session** | systemd with logind. Required. Run on systemd 262, on an Arch-based distribution, where the daemon ran under its hardened unit. Other distributions are untested. |
| **Firewall** | nftables: the `nft` program, in `/usr/sbin`, `/usr/bin` or `/sbin`. Required. Run with nftables 1.1.7. IPv4 and IPv6 clients. |
| **Lock detection** | logind's `LockedHint`, which your screen locker must set. Run on **KDE Plasma (KWin) on Wayland**, under the hardened unit: locking allowed and unlocking blocked within about 100 ms of kscreenlocker. Other lockers are untested. |
| **Idle detection** | The agent tries three sources in turn. **Wayland `ext-idle-notify-v1`**: run on KDE Plasma (KWin), where the gate opened after the idle time (`idle for 10+ min`); the return from idle on the first input has not been observed yet. Other compositors with the protocol (Sway, Hyprland, niri and other wlroots ones) are untested. **GNOME (Mutter's idle monitor)** and **X11 (the XScreenSaver extension)** are implemented and untested. Where no source works, an unlocked session counts as in use, so the gate opens only on lock, logout or switching away. |
| **Gated clients** | A remote client by address and a local user by socket owner are tested against real nftables and TCP in a network namespace on one machine: refused, let in, and cut after the drain. **On a real desktop, a gated client being let in and cut after the drain, and the `allow` and `block` overrides, have not been observed yet. A client on a second machine and a rootless Podman user are untested.** |
| **GPU-reset cooldown** | amdgpu only: it matches amdgpu kernel log lines, read with `journalctl`. On other GPUs it never triggers, and everything else works. |

`desk-gate probe` prints what desk-gate can read on your machine (sessions, memory, the
kernel log, and with `desk-gate probe 5` the idle source) and changes nothing. If you run
it somewhere this table calls untested, an issue saying what it printed is welcome.

## Install

### With a package

Each [release](https://github.com/pjrobot/desk-gate/releases/latest) has a package for
Debian and Ubuntu, Fedora and openSUSE, and Arch, for x86_64 and aarch64. Download the one
for your system, check it, and install it with your package manager:

```sh
arch=$(uname -m)   # x86_64 or aarch64
ext=deb            # or rpm, or pkg.tar.zst
curl -fsSLO "https://github.com/pjrobot/desk-gate/releases/latest/download/desk-gate-linux-$arch.$ext"
curl -fsSLO "https://github.com/pjrobot/desk-gate/releases/latest/download/desk-gate-linux-$arch.$ext.sha256"
sha256sum -c "desk-gate-linux-$arch.$ext.sha256"

sudo apt install "./desk-gate-linux-$arch.deb"          # Debian, Ubuntu
sudo dnf install "./desk-gate-linux-$arch.rpm"          # Fedora
sudo zypper install --allow-unsigned-rpm "./desk-gate-linux-$arch.rpm"   # openSUSE
sudo pacman -U "./desk-gate-linux-$arch.pkg.tar.zst"    # Arch
```

The package puts the program in `/usr/bin` and brings in `nftables`. It creates the
`desk-gate` user and writes a commented config to `/etc/desk-gate/desk-gate.toml` if there
is none; a config that is already there is left alone. It starts and enables nothing:

```sh
sudoedit /etc/desk-gate/desk-gate.toml          # who to gate: see Configure
sudo systemctl enable --now desk-gate           # the daemon
systemctl --user enable --now desk-gate-agent   # as yourself, in your graphical session
desk-gate status
```

An upgrade restarts the daemon if it was running. Removing the package stops the daemon
and deletes its firewall table, so nobody stays gated, and leaves your config and the
`desk-gate` user. The packages are not signed with a distribution key: the checksum and
the build attestation below are what vouch for them. They have been installed and removed
on Debian, Fedora and Arch in containers; openSUSE and Ubuntu have not been run, and nor
have the aarch64 packages.

If you installed from the tarball before, remove that install first (its `uninstall.sh`):
its units in `/etc/systemd` would override the package's.

### From the tarball

For any other distribution, download the tarball for your architecture from the
[latest release](https://github.com/pjrobot/desk-gate/releases/latest), check it, and run
its install script:

```sh
arch=$(uname -m)   # x86_64 or aarch64
curl -fsSLO "https://github.com/pjrobot/desk-gate/releases/latest/download/desk-gate-linux-$arch.tar.gz"
curl -fsSLO "https://github.com/pjrobot/desk-gate/releases/latest/download/desk-gate-linux-$arch.tar.gz.sha256"
sha256sum -c "desk-gate-linux-$arch.tar.gz.sha256"
tar -xzf "desk-gate-linux-$arch.tar.gz"
cd desk-gate-*-linux-"$arch"
less install.sh    # it is short: read what it will do
sudo ./install.sh
```

With the GitHub CLI you can also check that a tarball or package was built by this
repository's release workflow:
`gh attestation verify desk-gate-linux-$arch.tar.gz --repo pjrobot/desk-gate`.

`install.sh` copies the program to `/usr/local/bin`, the two units and the daemon's
sysusers entry under `/etc`, shell completions, and a commented config to
`/etc/desk-gate/desk-gate.toml` if there is none. `PREFIX` moves the program, and `DESTDIR`
stages everything somewhere else to look at. It starts and enables nothing, and prints
these steps for you to run:

```sh
sudoedit /etc/desk-gate/desk-gate.toml          # who to gate: see Configure
sudo systemd-sysusers                           # creates the desk-gate user
sudo systemctl daemon-reload
sudo systemctl enable --now desk-gate           # the daemon
systemctl --user daemon-reload                  # as yourself, no sudo
systemctl --user enable --now desk-gate-agent   # as yourself, in your graphical session
desk-gate status
```

From a checkout, `cargo build --release --locked && sudo mise-tasks/install` does the same
through the same script.

**Optionally, start the gate before Ollama**, so nothing gets in before the table is
loaded: copy `/usr/local/share/doc/desk-gate/ollama.service.d/desk-gate.conf` to
`/etc/systemd/system/ollama.service.d/` (the tarball has it as
`systemd/ollama.service.d/desk-gate.conf`; a package has it in
`/usr/share/desk-gate/ollama.service.d/`). The same two lines work for any other GPU
service.

Other units may depend on `desk-gate.service` by name, with `After=`, `Wants=` or
`Requires=`, and may start it at any time. The unit is `Type=notify`: systemd counts it as
started only when the daemon reports that the table is loaded, blocked, so whatever is
ordered after it never runs ahead of the gate. Prefer `Wants=` to `Requires=` unless the
dependent should be stopped whenever desk-gate is stopped or restarted by hand.

To remove a tarball install again, run `sudo ./uninstall.sh` from the same directory. It leaves your
config and the `desk-gate` user, and says how to remove those.

## Configure

`/etc/desk-gate/desk-gate.toml` is read when the daemon starts: restart it after a change.
[`desk-gate.toml.example`](desk-gate.toml.example) has every setting with its default.
Usually two matter:

```toml
sources = ["192.0.2.20"]   # the box your CI runner or batch jobs run on
users = ["ci-runner"]      # a runner on this machine, if any
```

A setting the daemon doesn't know is an error, with the line it is on, so a misspelling is
noticed. The daemon runs as the `desk-gate` user and must be able to read the file: mode
`0644`, or group `desk-gate` and mode `0640`.

## Use

```sh
desk-gate status          # desk-gate: clients (192.0.2.20) blocked since Mon 09:12 - session 2 in use
desk-gate status --json   # the same, as one JSON object
desk-gate allow 4hours    # let a long run in while you work
desk-gate block           # keep them out, even when idle or locked, until `auto` or a reboot
desk-gate auto            # back to normal
desk-gate help            # every command; `desk-gate help allow` for one
journalctl -u desk-gate   # every change, and an hourly heartbeat
```

An override survives a restart of the daemon, but not a reboot. Neither override gets past
the memory floor or the GPU-reset cooldown. A duration is a number and a unit, or several:
`90min`, `4hours`, `'2 hours 30 min'`.

Exit status is 0 when the command did what was asked, 1 when it could not (the reason is on
standard error, with what to do next), and 2 for a command line it does not understand.

## The state file

Other tools can read the daemon's verdict from `/run/desk-gate/state`, one line:

```text
<allowed|blocked> <since, epoch seconds> <reason>
```

`reason` is the text `status` shows: `session locked`, `idle for 10+ min`,
`no graphical session`, `session 2 not in the foreground`, `session 2 in use`,
`available memory below 8192 MiB`, `unable to read available memory`,
`unable to read session state`, `GPU reset cooldown` or `watcher stopped`. An override
reads `override` or `override until HH:MM`, so `allowed <since> override…` means someone
let the clients in on purpose, possibly while at the desk. A tool that wants to know
whether the desk is really free should treat that as "not free".

The format and the reasons are 0.1's, with one addition (`unable to read session state`).
`desk-gate status --json` carries the same three values for tools that would rather not
parse a line.

While an override or a safety block is the reason, the line does not say whether anyone is
at the desk. `desk-gate status --json` does, in `desk`: `"free"` (true or false) and the
`"reason"` the desk alone would give, such as `idle for 10+ min` or `session 2 in use`. A
tool that holds the clients off with `desk-gate block` while it uses the GPU itself can
watch that to stop when the person comes back. 0.1's `/run/desk-gate/idle` file, which
some tools read for this, is gone.

## Upgrading from 0.1

0.1 was a bash script. 0.2 is a rewrite in Rust that does the same job; what differs is in
the [changelog](CHANGELOG.md). The upgrade replaces the script and its unit in place:

1. **Stop 0.1**: `sudo systemctl stop desk-gate`. The clients stay blocked while it is
   stopped.
2. **Install 0.2** as above. `install.sh` replaces `/usr/local/bin/desk-gate` and
   `/etc/systemd/system/desk-gate.service`, and leaves everything else.
3. **Check the migrated config.** With no `desk-gate.toml` present, `install.sh` writes one
   from `/etc/desk-gate/desk-gate.conf` using `desk-gate migrate-config`, and leaves the old
   file where it is. The old file was a shell script; the migration reads it as text and
   never runs it, so it understands only plain `NAME=value` lines. If yours computed a value
   (`$(...)`, `$VAR`), the migration stops at that line: work out the value and write it in
   `desk-gate.toml` by hand. `desk-gate migrate-config --to -` shows the result without
   writing anything.
4. **Remove the `User=` drop-in.** 0.1 ran as your desktop user, set in a drop-in
   (`systemctl edit desk-gate`). The 0.2 daemon runs as its own `desk-gate` user, and the
   drop-in would override that. `install.sh` names the file; remove it
   (`sudo rm /etc/systemd/system/desk-gate.service.d/<name>.conf`).
5. **Start 0.2**, with the steps `install.sh` printed: `sudo systemd-sysusers`,
   `sudo systemctl daemon-reload`, `sudo systemctl enable --now desk-gate`, then the agent
   as yourself.
6. **`swayidle` is no longer used.** The agent replaces it; uninstall it if nothing else
   wants it.

Whatever read `/run/desk-gate/state` keeps working: the path and the format are the same.
So does any unit that names `desk-gate.service` in `After=`, `Wants=` or `Requires=`, such
as 0.1's Ollama drop-in: the unit keeps its name, so they need no change, and they now wait
for the table to be loaded and not just for the process to exist.

If you tried the Rust version before this release as `desk-gate-rs`, `install.sh` notices
and prints how to stop and remove that trial: it shares the firewall table with
`desk-gate.service`, so only one of them may run.

## Troubleshooting

Start with `desk-gate status`, `journalctl -u desk-gate -e` and, for idle,
`journalctl --user -u desk-gate-agent -e`.

- **`status` says `watcher not running`.** The daemon is not up; the clients are blocked as
  long as the table is loaded (`sudo nft list table inet desk_gate`). `systemctl status
  desk-gate` and the journal say why. A config error names the file, the line and the
  setting; `Permission denied` on the config means the `desk-gate` user can't read it.
- **`systemctl start desk-gate` hangs, then fails with a timeout.** systemd is waiting for
  the daemon to say it is ready, which it does after loading the table and deciding once.
  The journal says what it is stuck on. Meanwhile the clients are blocked or the table is
  not loaded at all: check with `sudo nft list table inet desk_gate`.
- **`can't load the firewall table`.** `nft` is missing, or the daemon was started by hand
  without `CAP_NET_ADMIN`. Start it through the unit.
- **The gate never opens on idle.** Is the agent running, in the session at the desk?
  `systemctl --user status desk-gate-agent`. Its journal says which idle source it found,
  or that it found none. `desk-gate probe 5`, run in that session, shows the idle source's
  reports for fifteen seconds. An application that inhibits idle (a playing video, a call)
  keeps the desk in use, on purpose.
- **The gate stays shut while you are away.** `status` gives the reason. A memory floor, a
  GPU-reset cooldown or a `block` override all hold it shut whatever the desk is doing;
  `unable to read session state` means logind could not be asked, and the journal says why.
- **`only the user at the desk, or root, may override the gate`.** Run `allow`, `block` and
  `auto` as the user logged in at the desk, or with `sudo`. Over SSH as another user it is
  refused.
- **`warning: GPU reset journal reader unavailable`.** The daemon's user can't read the
  kernel log. The unit adds it to the `systemd-journal` group; on a distribution that
  names that group differently, the cooldown never triggers and everything else works.
- **A client still gets in.** `sudo nft list table inet desk_gate` shows who is gated and
  whether `open` holds an entry. A client behind NAT arrives from its host's address. A
  user created after the daemon started is not gated until a restart.
- **Another tool flushed the firewall.** `nft flush ruleset`, or a firewall that reloads
  that way, removes desk-gate's table with everything else. The daemon reloads it,
  blocked, at its next tick, and logs a warning; until then nothing is refused.

## Limitations

- Addresses are listed one by one: no networks (CIDRs).
- A gated user is looked up when the daemon starts. Restart desk-gate after creating one.
- Clients behind NAT or Docker's masquerading arrive from their host's address, so gating
  is per host, not per container.
- A local client is gated by the user it runs as, not by its systemd unit or cgroup.
  systemd can fill an nftables set with a unit's cgroup (`NFTSet=`), but only when the
  unit starts: whenever the table is reloaded, or flushed by another tool, the set would
  be empty and that client let through until its unit restarted. That fails open, so it is
  left out. Run such a client as its own user and list the user.
- It watches one graphical session: the local one in the foreground. A machine with
  several seats in use at once is not catered for.
- The table can be removed by another tool that flushes the whole ruleset, and nothing is
  refused until the daemon's next tick puts it back (see Troubleshooting).

## Development

```sh
mise run check        # shellcheck, rustfmt, clippy and the tests; or mise-tasks/check without mise
mise run test-netns   # the daemon against real nftables and TCP, in an unprivileged namespace
```

The tests need no root and change nothing on the machine. [`CLAUDE.md`](CLAUDE.md) has the
layout, the invariants and how a release is made.

A tray app, which shows the gate's state and overrides it from the desktop, is in `app/`
and is not released: see [The tray app](docs/tray-app.md).

## Licence

[MIT](LICENSE).
