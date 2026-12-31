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

It works with anything that listens on a TCP port: Ollama, llama.cpp, ComfyUI and the like,
in a container or not.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/tray-app/readme-dark.png">
    <img src="docs/tray-app/readme-light.png" width="640"
         alt="The tray app's window twice: a shut farm gate over the words Clients are blocked, and an open one over Clients are allowed">
  </picture>
</p>

The window above is the [tray app](docs/tray-app.md). Everything it does, the command line
does too.

## Install

**1. Get the packages.** On Debian, Ubuntu, Fedora, openSUSE or Arch:

```sh
curl -fsSLO https://github.com/pjrobot/desk-gate/releases/latest/download/install.sh
less install.sh    # optional: it is short
sh install.sh      # add --no-app on a machine you don't sit at
```

It downloads desk-gate and the tray app, checks them against their checksums, and hands them
to your package manager. [Installing, in full](docs/installing.md) covers doing that by hand,
and other distributions.

On **Windows 11** there is [an installer](docs/windows.md). It is a preview: not signed, and so
far run only in CI and a virtual machine. macOS is planned.

**2. Start it**:

```sh
sudo systemctl enable --now desk-gate           # the daemon
systemctl --user enable --now desk-gate-agent   # as yourself: notices when you're idle
```

**3. Say who to gate.** Each takes effect at once:

```sh
desk-gate config add sources 192.0.2.20   # the machine your CI runner or batch jobs run on
desk-gate config add users ci-runner      # a runner on this machine, if you have one
desk-gate config add ports 8188           # another service, besides Ollama's 11434
desk-gate status
```

desk-gate only ever refuses; it doesn't put a service on your network. Ollama, for one, answers
only its own machine until you set
[`OLLAMA_HOST`](https://docs.ollama.com/faq#how-can-i-expose-ollama-on-my-network).

Now lock the screen, and a request from the gated machine gets in. Open **desk-gate** from your
applications menu to watch it and to overrule it.

Run `install.sh` again to upgrade.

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
- **Two safety rules come before everything**, `allow` included. Clients are blocked when
  available memory falls below a floor, until there is 2 GiB more than that again. The floor is a
  quarter of the installed memory, from 2 to 8 GiB (4 GiB on a machine with 16 GB), unless you
  set your own in the app's settings or with
  `desk-gate config set min_mem_available_mib 6144` (0 turns it off). The other, if you switch it on, is a
  pause after an AMD GPU has reset.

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

- It refuses clients; it doesn't unload anything. A model a client loaded stays in the GPU's
  memory until its server lets go of it, which Ollama does after five idle minutes by default.
- For a port a container publishes, list the port you published, not the one inside. A
  container with an address of its own on your network (macvlan, say) is not gated.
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

The Windows files are **not signed yet**. The project is applying to SignPath Foundation, which
signs open-source programs for free. Once it is accepted, releases are signed under this
policy:

Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by
[SignPath Foundation](https://signpath.org).

- **Authors and reviewers:** [pjrobot](https://github.com/pjrobot). A change from anyone
  else arrives as a pull request and is reviewed before it is merged.
- **Approvers:** [pjrobot](https://github.com/pjrobot). Every release is approved by hand
  before it is signed.

Only what the release workflow builds from this repository, on GitHub's own runners from a
version tag, will be signed.

**Privacy.** This program will not transfer any information to other networked systems
unless specifically requested by the user or the person installing or operating it. On Windows
the tray app draws its window with Microsoft's WebView2, a part of Windows 11 that
[Microsoft's privacy statement](https://www.microsoft.com/privacy/privacystatement) covers.

**What it changes on your system.** The Windows installer registers a service, adds desk-gate
to the machine's `PATH`, and starts the tray app when you log in. The service adds desk-gate's
own filters to the firewall when it first starts. Uninstalling removes all of that and leaves
your config. [Windows](docs/windows.md) has the details.

## Licence

[MIT](LICENSE).
