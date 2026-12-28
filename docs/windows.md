# Windows

The Windows version is a preview. It has run on a CI machine and on a Windows 11 desktop in
a virtual machine, and not yet on a physical one.

**0.2.0-rc.7 and earlier do not start on a new Windows**, which has no `VCRUNTIME140.dll`,
and their installer does not say so. Use a later version.

## Installing it

From 0.2.0-rc.4, each [release](https://github.com/pjrobot/desk-gate/releases)
has an installer, `desk-gate-windows-x86_64.msi`, and the bare program,
`desk-gate-windows-x86_64.exe`, each with a `.sha256` beside it. Before a release the
installer is installed, reinstalled and uninstalled on a Windows runner. Neither file is signed, so SmartScreen warns about them, and a
machine with Smart App Control on refuses them.

The installer puts `desk-gate.exe` in `C:\Program Files\desk-gate`, adds that folder to the
machine's `PATH`, and runs `desk-gate service install`. It starts nothing. Then, from an
elevated prompt:

```
notepad C:\ProgramData\desk-gate\desk-gate.toml
desk-gate service start
desk-gate status
```

Installing a newer version over it stops the service, replaces the program and starts the
service again if it was running; the firewall block stays in place throughout. Uninstalling
from Settings runs `desk-gate service uninstall` and takes the folder off `PATH`.

Without the installer: download `desk-gate-windows-x86_64.exe` and rename it, or build
with `cargo build --release` on Windows; put `desk-gate.exe`
where only administrators can change it (the service runs it as LocalSystem), and run
`desk-gate service install` yourself before the steps above.

`service install` registers the service to start at boot and to be restarted if it fails,
and writes an example config if there is none. Nobody is gated until the service first
starts; from then on the block is in the firewall whether the service runs or not. The
service starts `desk-gate agent` in each logged-in session by itself.
`desk-gate service uninstall` stops and removes the service and removes desk-gate's
filters, provider and sublayer from the firewall, so nobody is gated afterwards; it leaves
the config. The log is `C:\ProgramData\desk-gate\desk-gate.log`. `desk-gate probe` shows what
it can read on the machine.

## What has been run

**On Windows 11 Pro 26H2, in a virtual machine** (`mise run test-vm windows`, with the machine
it runs on as the gated client, a build made after 0.2.0-rc.7, and Smart App Control off):
the installer, silently, on a Windows with nothing else installed; the client refused while
the desk is in use, and let in within three seconds of Win+L; after unlocking, new
connections refused at once and an open one cut after the drain time; the gate opened after
a minute without input and shut at the next key press; `allow`, `block` and `auto`, and
`allow` refused to an account in `users`; the service killed, the gate shut and the service
restarted by Windows; a start at boot, with the client let in at the login screen and
refused after logging in; and an uninstall that left no program, service or filter.

**In CI**, on a hosted machine (GitHub's `windows-latest`, an administrator account with no UAC prompt, one logged-in session), with loopback addresses standing in for the clients. There, the service was installed, started, stopped and uninstalled with `desk-gate service`; it reported running only once the block filters were in place and the first verdict written; `status`, `allow`, `block` and `auto` reached it over the named pipe as an administrator, and `status` also from a process without administrator rights; the firewall filters refused a gated source on a gated port and nobody else, over IPv4 and IPv6, let it in while the daemon held the gate open, and left an established connection alone for the drain time before cutting it; the agent the service starts in the logged-in session reported idle and the gate opened on it (`idle for 1+ min`); disconnecting that session and connecting it again were each acted on within a second, with a five-minute poll; killing the service's process shut the gate at once and Windows restarted it; and after the uninstall no filter, provider, sublayer or service was left. A refused client there saw a timeout, not a reset. **Not run: a physical machine, the installer by hand with its UAC prompt, the commands typed
by the person at the desk without administrator rights, an upgrade from an earlier release on
Windows 11, Windows 10, and the tray app against the service.**

## How it differs from Linux

- **Stopping the service, or its process dying, cuts the gated clients' established
  connections at once**, not after the drain time. The filter that lets them through
  lasts only as long as the daemon's process, which is what makes a crash fail closed.
  While the daemon runs, a block still waits out the drain time as on Linux.
- **A service frozen from outside, by a debugger say, leaves the gate as it was.** One that
  hangs by itself does not: a thread of its own shuts the gate after `open_ttl`. On Linux
  the kernel does that, whatever happens to the daemon.
- A refused client's connection attempt times out; it is not reset.
- After the drain time an established connection is cut at its next packet, and the two
  ends are not both told at once.
- Only remote clients (`sources`) are gated. An account in `users` is refused overrides,
  and its connections are not gated.
- There is no GPU-reset cooldown, and nothing is signed or packaged.
- A session that is connected over Remote Desktop and in use counts as the desk.
