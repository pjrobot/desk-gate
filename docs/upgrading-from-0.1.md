# Upgrading from 0.1

0.1 was a bash script. 0.2 is a rewrite in Rust that does the same job; what differs is in
the [changelog](../CHANGELOG.md). The upgrade replaces the script and its unit in place:

1. **Stop 0.1**: `sudo systemctl stop desk-gate`. The clients stay blocked while it is
   stopped.
2. **Install 0.2** from the tarball, as the [README](../README.md#install) says. `install.sh` replaces `/usr/local/bin/desk-gate` and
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
