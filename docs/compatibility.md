# What desk-gate has been run on

desk-gate checks real session state, so it only works where that state is available. This
page is exact about what has been run and what has only been written:

| Area | What it needs, and what it has been run on |
| --- | --- |
| **Operating system** | Linux. macOS is planned and not yet available. Windows is a preview that has run only in CI: see [Windows](windows.md). |
| **Architecture** | x86_64 and aarch64, as static binaries. The daemon that has run on a desktop was an x86_64 build from a checkout, linked against glibc. **The static x86_64 binary has run only in CI, where the tests run it; the aarch64 binary is built by every CI run and has never been run.** |
| **Init and session** | systemd with logind. Required. Run on systemd 262, on an Arch-based distribution, where the daemon ran under its hardened unit. Other distributions are untested. |
| **Firewall** | nftables: the `nft` program, in `/usr/sbin`, `/usr/bin` or `/sbin`. Required. Run with nftables 1.1.7. IPv4 and IPv6 clients. |
| **Lock detection** | logind's `LockedHint`, which your screen locker must set. Run on **KDE Plasma (KWin) on Wayland**, under the hardened unit: locking allowed and unlocking blocked within about 100 ms of kscreenlocker. Other lockers are untested. |
| **Idle detection** | The agent tries three sources in turn. **Wayland `ext-idle-notify-v1`**: run on KDE Plasma (KWin), where the gate opened after the idle time (`idle for 10+ min`); the return from idle on the first input has not been observed yet. An idle inhibitor taken through `org.freedesktop.ScreenSaver` or logind kept the desk in use there (`desk-gate probe`, Plasma 6.8). Other compositors with the protocol (Sway, Hyprland, niri and other wlroots ones) are untested. **GNOME (Mutter's idle monitor)** and **X11 (the XScreenSaver extension)** are implemented and untested. Where no source works, an unlocked session counts as in use, so the gate opens only on lock, logout or switching away. |
| **Gated clients** | A remote client by address and a local user by socket owner are tested against real nftables and TCP in a network namespace on one machine: refused, let in, and cut after the drain. **On a real desktop, a gated client being let in and cut after the drain, and the `allow` and `block` overrides, have not been observed yet. A client on a second machine and a rootless Podman user are untested.** |
| **GPU-reset cooldown** | amdgpu only: it matches amdgpu kernel log lines, read with `journalctl`. On other GPUs it never triggers, and everything else works. |
| **Packages** | The x86_64 `.deb`, `.rpm` and Arch packages are installed and removed in Debian, Fedora and Arch containers before each release, where systemd is not running. **Ubuntu, openSUSE, the aarch64 packages, and a package on a machine with systemd running are untested.** |

`desk-gate probe` prints what desk-gate can read on your machine (sessions, memory, the
kernel log, and with `desk-gate probe 5` the idle source) and changes nothing. If you run
it somewhere this page calls untested, an issue saying what it printed is welcome.
