# What desk-gate has been run on

desk-gate checks real session state, so it only works where that state is available. This
page is exact about what has been run and what has only been written:

What was run "in virtual machines" was run by `mise run test-vm`, with 0.2.0-rc.8.

| Area | What it needs, and what it has been run on |
| --- | --- |
| **Operating system** | Linux. macOS is planned and not yet available. Windows is a preview that has run in CI and on Windows 11 in a virtual machine: see [Windows](windows.md). |
| **Architecture** | x86_64 and aarch64, as static binaries. The daemon that has run on a desktop was an x86_64 build from a checkout, linked against glibc. The static x86_64 binary has run in CI, where the tests run it, and on four distributions in virtual machines. **The aarch64 binary is built by every CI run and has never been run.** |
| **Init and session** | systemd with logind. Required. Run on systemd 262, on an Arch-based distribution, and, in virtual machines, on systemd 257 (Debian 13), 259 (Ubuntu 26.04), 262 (Fedora 45, with SELinux enforcing) and 263 (Arch Linux); the daemon ran under its hardened unit on all of them. Other distributions are untested. |
| **Firewall** | nftables: the `nft` program, in `/usr/sbin`, `/usr/bin` or `/sbin`. Required. Run with nftables 1.1.3, 1.1.6 and 1.1.7, and beside an active `ufw` (Ubuntu) and `firewalld` (Fedora). IPv4 and IPv6 clients. |
| **Lock detection** | logind's `LockedHint`, which your screen locker must set. Run on **KDE Plasma (KWin) on Wayland**, under the hardened unit: locking allowed and unlocking blocked within about 100 ms of kscreenlocker. In virtual machines, locked and unlocked from the keyboard, also run on Plasma 6.3 (Debian 13) and 6.8 (Arch Linux), and on **GNOME Shell 50 and 51 on Wayland** (Ubuntu 26.04, Fedora 45). Other lockers are untested. |
| **Idle detection** | The agent tries three sources in turn. **Wayland `ext-idle-notify-v1`**: run on KDE Plasma (KWin), where the gate opened after the idle time (`idle for 10+ min`), and in virtual machines with Plasma 6.3 and 6.8, where it also shut at the first key press. An idle inhibitor taken through `org.freedesktop.ScreenSaver` or logind kept the desk in use there (`desk-gate probe`, Plasma 6.8). Other compositors with the protocol (Sway, Hyprland, niri and other wlroots ones) are untested. **GNOME (Mutter's idle monitor)**: run on GNOME Shell 50 and 51 on Wayland, in virtual machines, where the gate opened after the idle time and shut at the first key press. **X11 (the XScreenSaver extension)** is implemented and untested. Where no source works, an unlocked session counts as in use, so the gate opens only on lock, logout or switching away. |
| **Gated clients** | A remote client by address and a local user by socket owner are tested against real nftables and TCP in a network namespace on one machine: refused, let in, and cut after the drain. On the four distributions in virtual machines, whose host was the client, a gated client was refused, let in and cut after the drain, and `allow`, `block` and `auto` were followed. **A client on a second physical machine and a rootless Podman user are untested.** |
| **GPU-reset cooldown** | amdgpu only: it matches amdgpu kernel log lines, read with `journalctl`. On other GPUs it never triggers, and everything else works. |
| **Packages** | The x86_64 `.deb`, `.rpm` and Arch packages are installed and removed in Debian, Fedora and Arch containers before each release, where systemd is not running. They have also been installed, upgraded and removed on running Ubuntu 26.04, Debian 13, Fedora 45 and Arch Linux desktops, in virtual machines. **openSUSE and the aarch64 packages are untested.** |

`desk-gate probe` prints what desk-gate can read on your machine (sessions, memory, the
kernel log, and with `desk-gate probe 5` the idle source) and changes nothing. If you run
it somewhere this page calls untested, an issue saying what it printed is welcome.
