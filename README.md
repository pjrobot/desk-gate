<p align="center">
  <img src="assets/icon.png" width="240" alt="">
</p>

<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: light)"
            srcset="assets/title-light.svg">
    <img src="assets/title-dark.svg"
         height="48" alt="desk-gate">
  </picture>
</h1>

<p align="center">
  <a href="https://github.com/pjrobot/desk-gate/actions/workflows/ci.yml"><img src="https://github.com/pjrobot/desk-gate/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI status"></a>
  <a href="https://github.com/pjrobot/desk-gate/releases"><img src="https://img.shields.io/github/v/release/pjrobot/desk-gate?include_prereleases&sort=semver" alt="Latest release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/pjrobot/desk-gate" alt="MIT licence"></a>
</p>

Keep automated clients off your desktop's GPU while you are using it.

You have one good GPU, and it is in the machine you sit at. A CI runner, a batch job or an
agent on another box would happily use the Ollama on it at any hour, including while you're
in a game or a video call. desk-gate lets those clients in while your desktop is locked,
idle or logged out, and refuses them the moment you come back.

- **You choose who is gated.** Your own apps and the rest of your network are never affected.
- **Nothing to change on the client.** It sees a refused connection, as if the machine were
  off, and can try again later.
- **You can always overrule it**, for half an hour or until you say.
- **If it breaks, the clients stay out.** You never lose the GPU to a crashed daemon.

It works with anything that listens on a TCP port: Ollama, llama.cpp, ComfyUI and the like.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/tray-app/readme-dark.png">
    <img src="docs/tray-app/readme-light.png" width="640"
         alt="The tray app's window twice: a shut farm gate over the words Clients are blocked, and an open one over Clients are allowed">
  </picture>
</p>

The window above is the [tray app](docs/tray-app.md). It is not in the releases yet, so for
now you build it yourself. Everything it does, the command line does too.

## Install

desk-gate runs on Linux with systemd. There is a [Windows preview](docs/windows.md), not
signed and so far run only in CI and a virtual machine. macOS is planned.

**1. Install the package** for Debian or Ubuntu, Fedora or openSUSE, or Arch:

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

**2. Say who to gate**, in `/etc/desk-gate/desk-gate.toml`:

```toml
sources = ["192.0.2.20"]   # the machine your CI runner or batch jobs run on
users = ["ci-runner"]      # a runner on this machine, if you have one
ports = [11434]            # Ollama's port; add any others
```

**3. Start it**:

```sh
sudo systemctl enable --now desk-gate           # the daemon
systemctl --user enable --now desk-gate-agent   # as yourself: notices when you're idle
desk-gate status
```

Now lock the screen: `desk-gate status`, or a request from the gated machine, shows the gate
open. After you change the config, run `sudo systemctl restart desk-gate`.

[Installing, in full](docs/installing.md) covers other distributions, checking a download, and
what an upgrade or a removal does.

## Use

```sh
desk-gate status          # desk-gate: clients (192.0.2.20) blocked since Mon 09:12 - session 2 in use
desk-gate allow 4hours    # let a long run in while you work
desk-gate block           # keep them out, even when you're away
desk-gate auto            # back to normal
desk-gate help            # every command
journalctl -u desk-gate   # every change, and why
```

`allow` and `block` last until `auto` or a reboot, or for as long as you say: `90min`,
`4hours`, `'2 hours 30 min'`.

## How it works

- **A daemon decides.** It watches your desktop session: locked, idle, in use or gone. It
  runs as its own user, not as root, with the one capability it needs to change the firewall.
- **An agent reports idle.** It runs in your session with no privileges. Without it, an
  unlocked session counts as in use.
- **nftables refuses.** desk-gate has its own table beside whatever firewall you run, and
  turns away new connections from the gated clients only.
- **It fails closed.** The gate stays open only while the daemon keeps renewing it. If the
  daemon crashes or hangs, the clients are blocked within a minute.
- **Work in flight gets to finish.** When the gate shuts, a connection already open has two
  minutes (`drain_seconds`) before it is cut.
- **Two safety rules come before everything**, `allow` included: too little free memory, and,
  on AMD GPUs, a pause after the GPU has reset.

## What it has run on

| | Needs | Run on |
| --- | --- | --- |
| **System** | Linux with systemd and logind, x86_64 or aarch64 | An Arch-based distribution; in virtual machines, Ubuntu 26.04, Debian 13, Fedora 45 and Arch Linux; x86_64 |
| **Firewall** | nftables (the `nft` program) | nftables 1.1.3 to 1.1.7, IPv4 and IPv6 |
| **Lock** | A screen locker that sets logind's `LockedHint` | KDE Plasma and GNOME, on Wayland |
| **Idle** | Wayland `ext-idle-notify-v1`, GNOME's idle monitor or X11 | KDE Plasma and GNOME, on Wayland |

Anything not in the last column is untested; [the full list](docs/compatibility.md) is exact
about it. Where no idle source works, the gate still opens when you lock, log out or switch
away. `desk-gate probe` prints what desk-gate can read on your machine and changes nothing. If
you run it somewhere new, an issue saying what it printed is welcome.

## Limitations

- Addresses are listed one by one: no networks (CIDRs).
- Clients behind NAT or Docker's masquerading arrive from their host's address, so gating
  is per host, not per container.
- A local client is gated by the user it runs as. Run it as its own user and list the user;
  restart desk-gate if you create the user later.
- It watches one graphical session: the local one in the foreground.
- A tool that flushes the whole nftables ruleset removes desk-gate's table too. The daemon
  puts it back, blocked, within `poll_seconds`; until then nothing is refused.

## More

- [Troubleshooting](docs/troubleshooting.md)
- [Integrating with desk-gate](docs/integrating.md): the state file, `status --json`, and
  starting Ollama or another service after the gate
- [The tray app](docs/tray-app.md)
- [Windows](docs/windows.md)
- [Changelog](CHANGELOG.md)

[Contributing](CONTRIBUTING.md) says how to report a bug or a system nobody has tried, and how
to build and test a change. A security problem goes through the
[security policy](SECURITY.md), not an issue.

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
says exactly what goes where. Uninstalling removes both and leaves your config; the same page
says how.

## Licence

[MIT](LICENSE).
