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

You have one good GPU, and it is in the machine you sit at. A CI runner, a batch pipeline
or an agent on another box would happily use the Ollama on it at any hour, including while
you're in a game or a video call. desk-gate lets those clients in while the desktop is
locked, idle, logged out or switched away from, and refuses them the moment you come back.
Everyone else (your own apps, a reverse proxy, the rest of the LAN) is never affected.

Clients need no change: they see a refused connection, the same as when the machine is
off. desk-gate is one static binary and two systemd units, for Linux. Windows and macOS
are planned.

## How it works

- **A daemon decides.** It runs as its own user with one capability, `CAP_NET_ADMIN`, and
  watches the graphical session through logind: locked, idle, in the foreground or gone.
- **An agent reports idle.** It runs in your session with no privileges. Without it, an
  unlocked session counts as in use.
- **nftables refuses.** desk-gate loads its own table beside whatever firewall you run, and
  rejects new connections to the gated ports from the gated addresses and local users.
- **It fails closed.** The gate stays open only while the daemon keeps renewing it. A
  daemon that crashes or hangs leaves the clients blocked within a minute.
- **Work in flight gets to finish.** When the gate closes, established connections have
  `drain_seconds` before they are reset.
- **Two safety blocks come before everything, overrides included:** too little available
  memory, and (on AMD GPUs) a cooldown after a GPU reset in the kernel log.

## Requirements

| | Needs | Run on |
| --- | --- | --- |
| **System** | Linux with systemd and logind, x86_64 or aarch64 | An Arch-based distribution, x86_64 |
| **Firewall** | nftables (the `nft` program) | nftables 1.1.7, IPv4 and IPv6 |
| **Lock** | A screen locker that sets logind's `LockedHint` | KDE Plasma on Wayland |
| **Idle** | Wayland `ext-idle-notify-v1`, GNOME's idle monitor or X11 | KDE Plasma on Wayland |

Anything not in the last column is untested, and so are a few things on that desktop.
[What desk-gate has been run on](docs/compatibility.md) says exactly which. Where no idle
source works, the gate still opens on lock, logout and switching away.

`desk-gate probe` prints what desk-gate can read on your machine and changes nothing. If
you run it somewhere untested, an issue saying what it printed is welcome.

## Install

### With a package

Each [release](https://github.com/pjrobot/desk-gate/releases/latest) has a package for
Debian and Ubuntu, Fedora and openSUSE, and Arch, for x86_64 and aarch64:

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

The package brings in `nftables`, creates the `desk-gate` user and writes a commented
config if there is none. It starts and enables nothing:

```sh
sudoedit /etc/desk-gate/desk-gate.toml          # who to gate: see Configure
sudo systemctl enable --now desk-gate           # the daemon
systemctl --user enable --now desk-gate-agent   # as yourself, in your graphical session
desk-gate status
```

An upgrade restarts a running daemon. Removing the package stops the daemon and deletes
its firewall table, and leaves your config. The packages are not signed with a
distribution key: the checksum and the build attestation vouch for them.

### From the tarball

For any other distribution:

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

`install.sh` copies the program to `/usr/local/bin`, and the units, completions and a
commented config (if there is none) into place. It starts and enables nothing, and prints
the steps to run next. `sudo ./uninstall.sh` from the same directory removes it again.
Remove a tarball install before installing a package: its units in `/etc/systemd` would
override the package's.

### Checking a download

Beside the checksum, the GitHub CLI can check that a file was built by this repository's
release workflow:

```sh
gh attestation verify "desk-gate-linux-$arch.tar.gz" --repo pjrobot/desk-gate
```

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

## More

- [Integrating with desk-gate](docs/integrating.md): the state file and `status --json`
  for other tools, and starting other units, such as Ollama, after the gate.
- [Troubleshooting](docs/troubleshooting.md)
- [Upgrading from 0.1](docs/upgrading-from-0.1.md), the bash script.
- [What desk-gate has been run on](docs/compatibility.md)
- [The tray app](docs/tray-app.md), which is in `app/` and not released yet.
- [Changelog](CHANGELOG.md)

## Limitations

- Addresses are listed one by one: no networks (CIDRs).
- A gated user is looked up when the daemon starts. Restart desk-gate after creating one.
- Clients behind NAT or Docker's masquerading arrive from their host's address, so gating
  is per host, not per container.
- A local client is gated by the user it runs as, not by its systemd unit or cgroup. Run
  such a client as its own user and list the user.
- It watches one graphical session: the local one in the foreground.
- A tool that flushes the whole nftables ruleset removes desk-gate's table too. The daemon
  puts it back, blocked, at its next tick; until then nothing is refused.

## Development

```sh
mise run check        # shellcheck, rustfmt, clippy and the tests; or mise-tasks/check without mise
mise run test-netns   # the daemon against real nftables and TCP, in an unprivileged namespace
```

The tests need no root and change nothing on the machine. [`CLAUDE.md`](CLAUDE.md) has the
layout, the invariants and how a release is made.

## Code signing policy

The Windows program is signed. Free code signing provided by
[SignPath.io](https://about.signpath.io/), certificate by
[SignPath Foundation](https://signpath.org/).

- **Authors and reviewers:** [pjrobot](https://github.com/pjrobot). A change from anyone
  else arrives as a pull request and is reviewed before it is merged.
- **Approvers:** [pjrobot](https://github.com/pjrobot). Every release is approved by hand
  before it is signed.

Only what the release workflow builds from this repository, on GitHub's own runners from a
version tag, is signed.

**Privacy.** This program will not transfer any information to other networked systems
unless specifically requested by the user or the person installing or operating it. The
daemon opens no network connection at all: it talks to the firewall and to its own agent
and CLI on the same machine.

**What it changes on your system.** Installing registers a service and, once that service
first starts, adds desk-gate's own filters to the firewall; [Windows](docs/windows.md)
says exactly what goes where. Uninstalling removes all of it, and the same page says how.

## Licence

[MIT](LICENSE).
