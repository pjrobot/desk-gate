# Windows

The Windows version is a preview. It has never run on a real desktop: everything known
about it comes from a CI machine.

## Installing it

From the release after 0.2.0-rc.3, each [release](https://github.com/pjrobot/desk-gate/releases)
has an installer, `desk-gate-windows-x86_64.msi`, and the bare program,
`desk-gate-windows-x86_64.exe`, each with a `.sha256` beside it. Before a release the
installer is installed, reinstalled and uninstalled on a Windows runner; it has not been
run on a real desktop. Neither file is signed, so SmartScreen warns about them, and a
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

Everything known about it comes from a hosted CI machine (GitHub's `windows-latest`, an administrator account with no UAC prompt, one logged-in session), with loopback addresses standing in for the clients. There, the service was installed, started, stopped and uninstalled with `desk-gate service`; it reported running only once the block filters were in place and the first verdict written; `status`, `allow`, `block` and `auto` reached it over the named pipe as an administrator, and `status` also from a process without administrator rights; the firewall filters refused a gated source on a gated port and nobody else, over IPv4 and IPv6, let it in while the daemon held the gate open, and left an established connection alone for the drain time before cutting it; the agent the service starts in the logged-in session reported idle and the gate opened on it (`idle for 1+ min`); disconnecting that session and connecting it again were each acted on within a second, with a five-minute poll; killing the service's process shut the gate at once and Windows restarted it; and after the uninstall no filter, provider, sublayer or service was left. A refused client there saw a timeout, not a reset. **Not run: a screen lock or unlock, input after idling, a second machine as the client, an account with UAC prompts, a start at boot, Windows 10 or 11 as opposed to Windows Server, and the tray app against the service.**

## How it differs from Linux

- **Stopping the service, or its process dying, cuts the gated clients' established
  connections at once**, not after the drain time. The filter that lets them through
  lasts only as long as the daemon's process, which is what makes a crash fail closed.
  While the daemon runs, a block still waits out the drain time as on Linux.
- A refused client's connection attempt times out; it is not reset.
- After the drain time an established connection is cut at its next packet, and the two
  ends are not both told at once.
- Only remote clients (`sources`) are gated. An account in `users` is refused overrides,
  and its connections are not gated.
- There is no GPU-reset cooldown, and nothing is signed or packaged.
- A session that is connected over Remote Desktop and in use counts as the desk.
