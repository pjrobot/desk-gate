# What desk-gate has been run on

desk-gate checks real session state, so it only works where that state is available. This page
is exact about what has been run and what has only been written. "In virtual machines" means
`mise run test-vm`, with version 0.2.2.

## At a glance

| | Run on a real desktop | Run in virtual machines | Not run |
| --- | --- | --- | --- |
| **System** | An Arch-based distribution | Ubuntu 26.04, Debian 13, Fedora 45, Arch Linux, Windows 11 | Any other; macOS (planned) |
| **Architecture** | x86_64 | x86_64 | aarch64: built by every CI run, never run |
| **Desktop** | KDE Plasma on Wayland | Plasma 6.3 and 6.8, GNOME Shell 50 and 51, all on Wayland | Sway, Hyprland, niri and others; anything on X11 |
| **Clients** | | Another machine, by address | One on a second physical machine; a rootless Podman user |

[Windows](windows.md) has its own page. The rest of this one is about Linux.

## In detail

**systemd with logind** is required. It has run on systemd 262 on the real desktop, and in
virtual machines on 257 (Debian 13), 259 (Ubuntu 26.04), 262 (Fedora 45, with SELinux
enforcing) and 263 (Arch Linux). The daemon ran under its hardened unit on all of them.

**nftables** is required: the `nft` program, in `/usr/sbin`, `/usr/bin` or `/sbin`. It has run
with 1.1.3, 1.1.6 and 1.1.7, and beside an active `ufw` (Ubuntu) and `firewalld` (Fedora), for
IPv4 and IPv6 clients.

**Containers.** A port published by Docker (Debian 13) and by Podman run as root (Fedora 45)
was gated in virtual machines over IPv4: refused, let in, and cut after the drain. Redirected
ports are also tested over IPv6, in network namespaces without either
(`mise run test-netns`). Rootless containers, Docker Compose and Swarm have not been run.

**The binaries.** The static x86_64 binary in the releases has run on the real desktop, from
0.2.1's Arch package, in CI, where the tests run it, and in the virtual machines.

**Lock detection** reads logind's `LockedHint`, which your screen locker must set. On the real
desktop, locking opened the gate and unlocking shut it within about 100 ms. In the virtual
machines the screen was locked and unlocked from the keyboard, on Plasma and on GNOME.

**Idle detection.** The agent tries three sources in turn. Where none works, an unlocked
session counts as in use, so the gate opens only on lock, logout or switching away.

1. **Wayland's `ext-idle-notify-v1`**: run on Plasma, where the gate opened after the idle time
   and shut at the first key press. An application that inhibits idle, through
   `org.freedesktop.ScreenSaver` or logind, kept the desk in use (Plasma 6.8). Other
   compositors have the protocol and are untested.
2. **GNOME's idle monitor**: run on GNOME Shell 50 and 51, where the gate opened after the idle
   time and shut at the first key press.
3. **X11's XScreenSaver extension**: written, and untested.

**Gated clients.** In the virtual machines, whose host was the client, a gated client was
refused, let in and cut after the drain, and `allow`, `block` and `auto` were followed. A
client by address and a local user are also tested against real nftables and TCP, in a network
namespace on one machine.

**The GPU-reset cooldown**, off unless you switch it on, reads amdgpu's kernel log lines, with `journalctl`. On other GPUs it
never triggers, and everything else works.

**Packages.** The x86_64 `.deb`, `.rpm` and Arch packages have been installed, upgraded and
removed on the four running desktops in virtual machines. Before each release they are also
installed and removed in Debian, Fedora and Arch containers. On openSUSE
Tumbleweed they have only been installed and removed, in a container. The aarch64 packages are
untested.

**The tray app** has [its own list](tray-app.md#what-has-and-has-not-been-run).

## Trying it somewhere new

`desk-gate probe` prints what desk-gate can read on your machine (sessions, memory, the kernel
log, and with `desk-gate probe 5` the idle source) and changes nothing. If you run it somewhere
this page doesn't list, an issue saying what it printed is welcome.
