# Integrating with desk-gate

For tools and units that need to know what the gate is doing, or to start in step with it.

## The state file

Other tools can read the daemon's verdict from `/run/desk-gate/state`, one line:

```text
<allowed|blocked> <since, epoch seconds> <reason>
```

`reason` is the text `status` shows: `session locked`, `idle for 10+ min`,
`no graphical session`, `session 2 not in the foreground`, `session 2 in use`,
`available memory below 8192 MiB`, `unable to read available memory`,
`unable to read session state`, `GPU reset cooldown` or `watcher stopped`. An override
reads `override` or `override until HH:MM`, so `allowed <since> override…` means someone
let the clients in on purpose, possibly while at the desk. A tool that wants to know
whether the desk is really free should treat that as "not free".

The format and the reasons are 0.1's, with one addition (`unable to read session state`).
`desk-gate status --json` carries the same three values for tools that would rather not
parse a line.

While an override or a safety block is the reason, the line does not say whether anyone is
at the desk. `desk-gate status --json` does, in `desk`: `"free"` (true or false) and the
`"reason"` the desk alone would give, such as `idle for 10+ min` or `session 2 in use`. A
tool that holds the clients off with `desk-gate block` while it uses the GPU itself can
watch that to stop when the person comes back. 0.1's `/run/desk-gate/idle` file, which
some tools read for this, is gone.

## Other systemd units

Other units may depend on `desk-gate.service` by name, with `After=`, `Wants=` or
`Requires=`, and may start it at any time. The unit is `Type=notify`: systemd counts it as
started only when the daemon reports that the table is loaded, blocked, so whatever is
ordered after it never runs ahead of the gate. Prefer `Wants=` to `Requires=` unless the
dependent should be stopped whenever desk-gate is stopped or restarted by hand.

To start the gate before Ollama, so nothing gets in before the table is loaded, copy the
drop-in `ollama.service.d/desk-gate.conf` to `/etc/systemd/system/ollama.service.d/`. A
package has it in `/usr/share/desk-gate/`, a tarball in its `systemd/` directory, and
`install.sh` puts it in `/usr/local/share/doc/desk-gate/`. The same two lines work for any
other GPU service.
