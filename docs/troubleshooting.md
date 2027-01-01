# Troubleshooting

Start with `desk-gate status`, `journalctl -u desk-gate -e` and, for idle,
`journalctl --user -u desk-gate-agent -e`.

- **A client can't reach the service, or gets no answer.** `desk-gate check`, or "Check the
  connection" in the tray app's settings, follows a request from this machine's side: is the
  gate open, whom did it refuse, is anything listening, for other machines too, is a gated
  client connected, does the service answer, and are Ollama's models on the GPU. It can't see another firewall, or the
  way from the client to here. It asks the service for its front page, and Ollama for its list
  of loaded models; neither loads one. A container's port can show as not listened on when
  Docker runs without its proxy (`userland-proxy` off). Refusals are counted on Linux only, by
  connection, so a program that tries again by itself counts several times for one request. They
  are kept for a day, and start again when the daemon does, and when the clients, the ports or
  the drain time change. If a gated client tried while the gate was shut and isn't among them,
  it never got here.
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
  keeps the desk in use, on purpose, and the idle time starts again when it stops.
  `systemd-inhibit --list` shows logind's inhibitors (look for `idle` with mode `block`);
  Plasma's battery and brightness widget names the applications it knows of.
- **The agent's journal warns that the daemon is another version.** An agent ends by itself
  when an upgrade leaves it behind, and its unit starts the installed program. The warning
  is for when that would not help: the daemon has not been restarted since the upgrade
  (`sudo systemctl restart desk-gate`), or there are two installs, a package's in `/usr`
  and a tarball's in `/usr/local`. Remove one.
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
  user created after the daemon started is not gated until a restart. For a container, the
  port to list is the one it is published at on this machine.
- **Another tool flushed the firewall.** `nft flush ruleset`, or a firewall that reloads
  that way, removes desk-gate's table with everything else. The daemon reloads it,
  blocked, at its next tick, and logs a warning; until then nothing is refused.
