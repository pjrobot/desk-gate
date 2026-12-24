# Changelog

## 0.1.1 (unreleased)

### The Rust port (not released; the bash script is still what installs)

A rewrite in Rust sits beside the script: one binary that is a privileged daemon, an agent in
the person's session, and the CLI. It is Linux only so far and not released. Where it differs
from the script:

- **The daemon no longer runs as the desktop's user.** It runs as its own system user with
  `CAP_NET_ADMIN` only, and reads sessions from logind over D-Bus. It watches whichever local
  graphical session is in the foreground, not one named user's.
- **Idle comes from an agent** in the graphical session (`desk-gate agent`, a `systemd --user`
  unit), which replaces `swayidle`. It tries the Wayland `ext-idle-notify-v1` protocol, then
  GNOME's Mutter idle monitor, then X11's XScreenSaver extension. With no agent connected, an
  unlocked session counts as in use.
- **The CLI talks to the daemon over a socket**, `/run/desk-gate/desk-gate.sock`, which checks
  who is asking: overrides are taken from the user at the desk or root, and never from a gated
  user. `status` no longer needs `systemctl`.
- **Configuration is TOML**, `/etc/desk-gate/desk-gate.toml`, with the same settings under
  lower-case names (`DESK_GATE_OPEN_TTL` is `open_ttl`); see `desk-gate.toml.example`. An
  unknown setting is an error.
- **IPv6 sources** are gated, in the same table.
- **The drain no longer depends on the daemon staying alive.** A second expiring set marks
  the drain time, and once it lapses the rules reset the gated clients' established
  connections, so a daemon killed while open or mid-drain still cuts them. At the deadline a
  live daemon also destroys the sockets over netlink, which replaces `ss -K`.
- **A firewall table removed by another tool is reloaded, blocked, on the next tick**, and the
  log says so.
- **The table's sets changed**: `gated4`, `gated6`, `gated_uids`, and the flags `open` and
  `drain`, in place of `gated`, `open`, `gated_uids` and `open_uids`.
- **One new reason string**: `unable to read session state`, a block, when logind can't be
  read. The script allowed in that case. The state file's format and every other reason are
  unchanged.
- **Durations** are a number and a unit (`4hours`, `90min`, `2 hours 30 min`); GNU `date` is
  no longer what reads them, so its other forms (`tomorrow`, `next week`) are not accepted.
- **No pid or idle-flag file** in `/run/desk-gate`. The state, override and
  `gpu-reset-last-event` files are as before.
- **`desk-gate migrate-config`** writes `desk-gate.toml` from an existing `desk-gate.conf`. It
  reads the old file as text and does not run it, so it takes plain assignments only: a value
  the old file computed (`$(...)`, `$VAR`) stops it with the line number and has to be carried
  over by hand. It never overwrites a config without `--force`, leaves the old file in place,
  and gives the new one the old one's mode.
- **`mise run install-rust`** installs the port for a trial beside the script, as
  `desk-gate-rs` with units `desk-gate-rs.service` and `desk-gate-rs-agent.service`. The two
  services conflict, so only one enforces at a time, and it starts and enables nothing.
  `mise run uninstall-rust` removes it. See `docs/trying-the-rust-version.md`.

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
