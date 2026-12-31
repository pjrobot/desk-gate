# Windows

The Windows version is a preview. It has run on a CI machine and on a Windows 11 desktop in
a virtual machine, and not yet on a physical one.

## Installing it

Each [release](https://github.com/pjrobot/desk-gate/releases) has an installer,
`desk-gate-windows-x86_64.msi`, and the bare program, `desk-gate-windows-x86_64.exe`, each
with a `.sha256` beside it. Neither is signed, so SmartScreen warns about them, and a machine
with Smart App Control on refuses them. The [code signing policy](../README.md#code-signing-policy)
says what is planned.

The installer puts desk-gate and the [tray app](tray-app.md) in
`C:\Program Files\desk-gate`, adds that folder to the machine's `PATH`, puts the app in the
Start menu, has it start when anyone logs in, and runs `desk-gate service install`. It starts
nothing itself. Then, from an elevated prompt:

```
desk-gate service start
desk-gate config add sources 192.0.2.20
desk-gate status
```

Installing a newer version over it stops the service, replaces the program and starts the
service again if it was running; the firewall block stays in place throughout. It closes the
tray app, which you open again yourself. Uninstalling from Settings runs `desk-gate service uninstall` and takes the folder off `PATH`.

Without the installer: download `desk-gate-windows-x86_64.exe` and rename it, or build
with `cargo build --release` on Windows. Put `desk-gate.exe` where only administrators can
change it (the service runs it as LocalSystem), and run `desk-gate service install` yourself
before the steps above.

`service install` registers the service to start at boot and to be restarted if it fails,
and writes an example config if there is none. Nobody is gated until the service first
starts; from then on the block is in the firewall whether the service runs or not. The
service starts `desk-gate agent` in each logged-in session by itself.
`desk-gate service uninstall` stops and removes the service and removes desk-gate's
filters, provider and sublayer from the firewall, so nobody is gated afterwards; it leaves
the config. The log is `C:\ProgramData\desk-gate\desk-gate.log`. `desk-gate probe` shows what
it can read on the machine.

## What has been run

**On Windows 11 Pro 26H2, in a virtual machine**, with version 0.2.3, Smart App Control
off, and the machine it runs on as the gated client (`mise run test-vm windows`):

- The installer, silently, on a Windows with nothing else installed.
- The client refused while the desk is in use, and let in within three seconds of Win+L.
- After unlocking, new connections refused at once, and an open one cut after the drain time.
- The gate opened after a minute without input, and shut at the next key press.
- `allow`, `block` and `auto`; and `allow` refused to an account in `users`.
- The service killed: the gate shut, and Windows restarted the service.
- The memory floor: refused under one set above the available memory, let in at once with it
  turned off, and the default worked out from the installed memory.
- A start at boot: the client let in at the login screen, and refused after logging in.
- The tray app, opened from Windows' own search: Allow and Automatic in its window, and a client
  added and taken out there, each followed at once.
- An uninstall that left no program, service or filter.
- An upgrade from 0.2.2: one copy installed, the service and agent restarted, the config
  untouched.

**In CI**, on a hosted machine (GitHub's `windows-latest`: an administrator account with no UAC
prompt, and one logged-in session), with loopback addresses standing in for the clients:

- The service installed, started, stopped and uninstalled with `desk-gate service`. It
  reported running only once the block filters were in place and the first verdict written,
  and the uninstall left no filter, provider, sublayer or service.
- `status`, `allow`, `block` and `auto` over the named pipe as an administrator, and `status`
  also without administrator rights.
- A gated source refused on a gated port and nobody else, over IPv4 and IPv6. It was let in
  while the gate was open, and an established connection was cut only after the drain time.
  A refused client saw a timeout, not a reset.
- The agent the service starts reported idle, and the gate opened on it (`idle for 1+ min`).
- The session disconnected and connected again, each acted on within a second.
- The service's process killed: the gate shut at once, and Windows restarted the service.

**Not run:**

- a physical machine
- the installer by hand, with its UAC prompt
- the commands typed by the person at the desk without administrator rights
- Windows 10
- the tray app's icon and its menu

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
  and its connections are not gated. So `desk-gate config` and the app add no users here, and the
  app shows one that is in the file as not gated.
- There is no GPU-reset cooldown, and nothing is signed.
- A session that is connected over Remote Desktop and in use counts as the desk.
