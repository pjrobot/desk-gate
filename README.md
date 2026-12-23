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
locked, idle, logged out or switched away from, and refuses them, with a TCP reset, the
moment you come back. Everyone else (your own apps, a reverse proxy, the rest of the LAN)
is never affected.

It is one bash script and a systemd unit. Clients need no change: they see a refused
connection, the same as when the machine is off, so anything that already copes with
"desktop off" copes with this.

## How it works

- **A watcher decides.** It runs as your user, reads your graphical session from logind
  (locked? in the foreground?), and runs `swayidle` to learn when you have been idle for
  `DESK_GATE_IDLE_MINUTES`. It re-decides on every input change, every `desk-gate`
  command, and every `DESK_GATE_POLL_SECONDS`.
- **nftables enforces.** desk-gate loads its own table, `inet desk_gate`, alongside
  whatever firewall you already run (ufw, firewalld or none). It rejects *new* connections
  to the gated ports from the gated addresses and, by socket owner, from gated local users.
- **It fails closed.** While it allows, the watcher keeps re-adding the clients to a set
  whose elements expire after `DESK_GATE_OPEN_TTL` seconds. A watcher that crashes, hangs
  or is killed leaves the clients blocked within a minute. A restart reloads the table
  blocked.
- **In-flight work gets to finish.** When the gate closes, established connections are
  left alone for `DESK_GATE_DRAIN_SECONDS`, then reset, so a pooled keep-alive connection
  can't carry a whole batch past the block.
- **Two safety blocks override everything, including `allow`:**
  - available memory under `DESK_GATE_MIN_MEM_AVAILABLE_MIB` (with a resume margin so it
    doesn't flap), and
  - an amdgpu ring timeout, MES failure or GPU reset in the kernel log, which blocks for
    `DESK_GATE_GPU_RESET_COOLDOWN_MINUTES`; each new event extends it.

## Requirements

desk-gate checks real session state, so it only works where that state is available. What
it has been run on, and what it hasn't:

| Area | What it needs, and what it has been run on |
| --- | --- |
| **Init and session** | systemd with logind. Required. |
| **Firewall** | nftables (`nft`), and iproute2's `ss` for draining. Required. IPv4 clients only. |
| **Idle detection** | `swayidle`, through the compositor's `ext-idle-notify` protocol. Written for and run on **KDE Plasma (KWin) on Wayland**. Other compositors that implement the protocol (Sway, Hyprland, niri and other wlroots ones) should work but are untested. **GNOME and X11 are untested**; without idle detection, an unlocked session counts as in use, so the gate opens only on lock, logout or switching away. |
| **Lock detection** | logind's `LockedHint`, which your screen locker must set (kscreenlocker does). |
| **GPU-reset cooldown** | amdgpu only: it matches amdgpu kernel log lines. On other GPUs it never triggers, and everything else works. |
| **Other tools** | bash 4+, GNU `date`, `awk`, `flock` and `setsid` (util-linux), `journalctl`. |

## Install

```sh
curl -fsSLO https://github.com/pjrobot/desk-gate/releases/latest/download/desk-gate
curl -fsSLO https://github.com/pjrobot/desk-gate/releases/latest/download/desk-gate.sha256
sha256sum -c desk-gate.sha256
sudo install -m 0755 desk-gate /usr/local/bin/desk-gate
```

Or from a checkout, which also installs the unit and a commented config:
`sudo mise-tasks/install` (or `mise run install`).

Then:

1. **Install the unit**, if you didn't use the install task:
   [`systemd/desk-gate.service`](systemd/desk-gate.service) goes in `/etc/systemd/system/`.
2. **Set the user it runs as**: your desktop user, the one whose session counts. The
   watcher refuses to run as root.

   ```sh
   sudo systemctl edit desk-gate   # add:  [Service]  User=yourname
   ```

3. **Say who to gate** in `/etc/desk-gate/desk-gate.conf`. See
   [`desk-gate.conf.example`](desk-gate.conf.example) for every setting and its default.

   ```sh
   DESK_GATE_SOURCES="192.0.2.20"   # the box your CI runner or batch jobs run on
   DESK_GATE_USERS="ci-runner"        # a runner on this machine, if any
   ```

4. **Optionally, start the gate before Ollama**, so nothing gets in before the table is
   loaded: copy [`systemd/ollama.service.d/desk-gate.conf`](systemd/ollama.service.d/desk-gate.conf)
   to `/etc/systemd/system/ollama.service.d/`.
5. `sudo systemctl daemon-reload && sudo systemctl enable --now desk-gate`

## Use

```sh
desk-gate status          # desk-gate: clients (192.0.2.20) blocked since Mon 09:12 - session 2 in use
desk-gate allow 4hours    # let a long run in while you work
desk-gate block           # keep them out, even when idle or locked, until `auto` or a reboot
desk-gate auto            # back to normal
journalctl -u desk-gate   # every change, and an hourly heartbeat
```

An override survives a restart of the watcher, but not a reboot. Neither override gets
past the memory floor or the GPU-reset cooldown.

## The state file

Other tools can read the watcher's verdict from `/run/desk-gate/state`, one line:

```text
<allowed|blocked> <since, epoch seconds> <reason>
```

`reason` is the text `status` shows, such as `session locked`, `idle for 10+ min`,
`session 2 in use`, `GPU reset cooldown` or `watcher stopped`. An override reads
`override` or `override until HH:MM`, so `allowed <since> override…` means someone let the
clients in on purpose, possibly while at the desk. A tool that wants to know whether the
desk is really free should treat that as "not free".

## Limitations

- IPv4 addresses only, listed one by one (no CIDRs).
- A gated user is looked up when the table is loaded. Restart desk-gate after creating
  one.
- Clients behind NAT or Docker's masquerading arrive from their host's address, so gating
  is per host, not per container.
- It watches one user's session: the one in `User=`.

## Development

```sh
mise run check   # shellcheck and the bats suite; or mise-tasks/check without mise
```

The tests replace `nft`, `ss`, `loginctl`, `journalctl` and the rest with stubs in
`test/stub/`, so they need no root and change nothing on the machine.

A rewrite in Rust is in progress beside the script, and is not released. To try it on a
machine that already runs the script, and to go back, see
[Trying the Rust version](docs/trying-the-rust-version.md).

## Licence

[MIT](LICENSE).
