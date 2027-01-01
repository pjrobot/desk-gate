# The tray app

A small desktop app that shows the gate's state in the system tray and lets the person at the
desk override it. On Linux it is a package of its own, `desk-gate-tray`, which
[`install.sh`](../README.md#install) installs beside desk-gate. On Windows it is part of the
[installer](windows.md).

It is a client and nothing more. It holds no privileges and never touches the firewall. It
asks the daemon over the same socket as the command line, and the daemon decides whether this
user may override: the person whose session is at the desk, or an administrator, and never a
gated user.
When the daemon turns a request down, the app shows the daemon's own words.

## What it shows

**The tray icon** is a five-bar farm gate between two posts. Each state has its own shape, so
it does not rest on colour:

![The six tray icons, on a light and a dark panel, and at tray size](tray-app/tray-icons.png)

From the left: allowed (the gate stands open), blocked (it is shut), blocked by a safety rule
(the memory floor or the GPU cooldown: a warning sign), an allow override and a block override
(a clock), and daemon not reachable (a question mark).

Hovering over the icon shows the sentence `desk-gate status` prints, and a left click opens
the window.

**The tray menu** is enough to use the app: the sentence `desk-gate status` prints, whether the
gate is automatic or overridden and for how long, Allow for 30 minutes / 1 hour / 4 hours /
until I say, Block until I say, Back to automatic, Open and Quit.

**The window** is small (380 by 560). At the top is the gate, which swings open and shut, with
the reason in plain words and since when. A switch says who decides: Allow, Automatic (the
daemon decides, which is the usual state) or Block. Under it is how long an Allow or a Block
lasts, up to seven days; picking a length while one is in force changes it, counted from now.
Below those are three pages, each with a way back: who is gated, the changes seen since the
app started, and settings. Closing the window leaves the app in the tray. It is light or dark
as the system is.

**At login** the installed app starts by itself, in the tray and with no window, for everyone
who uses the machine. "Start in the tray when I log in" in its settings turns that off for you
alone, and on Linux so does your desktop's own list of login programs. One you built yourself
starts at login only once you turn the setting on.

**Changing the settings.** "Who is gated" adds a client, by a machine's address or the name of
a user on this one, and takes one out. It offers some: whoever has a connection open to a
gated port now, the machines this one has lately talked to (over IPv4), and this machine's
accounts. To show their names it asks your name server about those addresses, each time the
page is opened. The pencil beside a client gives it a label, such as "Kitchen laptop", which starts
out as the machine's name where the network knows one. Settings has the gated ports, how long counts as idle,
how long open connections get to finish, the memory to keep free and the wait after a GPU
reset. The gated ports page also offers the ports in use on this machine that a known service
usually has, such as 8188 for ComfyUI. It goes by the number alone and other programs use some
of the same ones, so nothing is gated until you add it. A change works at once, with no restart
and no password, and is written into `desk-gate.toml`, as `desk-gate config` does it. The daemon
takes one from whoever may override.

**Checking the connection.** For when a client can't reach a service, or gets no answer. The
page, in Settings, does what `desk-gate check` does: for each gated port it says whether
something is listening, for other machines too, which gated clients are connected and whether
the service answers, and for Ollama whether the loaded models are on the GPU. On Linux it also
says whom the gate refused in the last day, how often and when. To find out, it asks the services on the gated ports for a page. It changes nothing.

![The window in the light theme](tray-app/window-light.png)
![The window in the dark theme](tray-app/window-dark.png)

These pictures are of the window's code in a headless browser over invented data
(`pnpm screenshots`). The app itself draws with the system's webview.

## Build and run

To change it, or for a system there is no package for.

It needs Node (the version in `app/.node-version`), pnpm, the Rust toolchain, and on Linux the
development packages of WebKitGTK 4.1, the Ayatana app indicator library, librsvg and libxdo
(`scripts/install-webview-deps.sh` installs them on Debian and Ubuntu).

```sh
cd app
pnpm install
pnpm tauri build --no-bundle     # src-tauri/target/release/desk-gate-tray
pnpm tauri dev                   # or run it from source, reloading as you edit
```

`desk-gate-tray --hidden` starts with only the tray, which is how the login entry starts it.
Started a second time, it shows the window of the copy already running.

## What has and has not been run

- **Run, on a real desktop:** KDE Plasma (Wayland). The icon registers in the tray, and the
  tooltip, the menu and the window show the daemon's verdict, or that it cannot be reached.
- **Run, installed from its package in virtual machines** (`mise run test-vm`), on Ubuntu 26.04 and
  Fedora 45 (GNOME) and Debian 13 and Arch Linux (KDE Plasma). The app was opened from the
  desktop's own search. Allow and Automatic, chosen in the window with the keyboard, and the
  choices in the tray's menu let a real client in and kept it out. A client added in the window
  was refused at once, and let in again once taken out.
  The menu was driven by the message a tray sends for a click, not with a mouse.
- **Run on Windows 11, installed from the installer in a virtual machine.** The app was opened
  from Windows' own search, and Allow and Automatic, chosen in the window with the keyboard,
  let a real client in and kept it out. So did adding and taking out a client there. The icon in
  the tray and its menu were not tried.
- **Starting at login**, in the same virtual machines and Windows 11: it starts in a new session,
  and does not once it is turned off in the window.
- **Not run:** a mouse click on the icon or its menu, any other desktop, macOS.
- **The tray needs a StatusNotifierItem host.** KDE Plasma has one. GNOME needs the
  AppIndicator extension; without it there is no icon, and starting the app again opens the
  window. Whether a host shows the tooltip, and what it does with a left click, is the
  host's choice.
- **On Linux the app is its own StatusNotifierItem** (the `ksni` crate, over D-Bus), because
  the library Tauri's tray goes through there has no tooltip and reports no clicks. Windows
  and macOS use Tauri's tray, and nobody has checked that half yet.
- **On Windows the app asks over the daemon's named pipe.** That end is tested in CI against
  a stand-in for the daemon, and against the Windows service in the virtual machine.
- **The app asks; it is not told.** The protocol has no way to subscribe to changes, so the
  app asks for the status every 2 seconds while the window is open and every 10 while it is
  not.
- **It does not report idle.** On Linux that stays the agent's job, as a `systemd --user` unit.

## Dependencies

The app's dependencies are held to permissive licences, as the daemon's are, with a wider list
because a webview shell needs more. `app/src-tauri/deny.toml` is the crates' list
(`mise run deny-app`, which also fails on a RustSec advisory or a yanked version), and
`app/src/lib/licenses.ts` the npm packages' (`pnpm check-licenses`). One licence on them is
not permissive: MPL-2.0, on the CSS parser Tauri uses and on one build tool. It is copyleft
file by file, so it covers changes to those files and not the app.
