# The tray app

A small desktop app that shows the gate's state in the system tray and lets the person at the
desk override it. It is not released, and it needs desk-gate 0.2 or
later: 0.1, the bash script, has no socket to ask.

It is a client and nothing more. It holds no privileges and never touches the firewall. It
asks the daemon over the same socket as the command line, and the daemon decides whether this
user may override: the person whose session is at the desk, or root, and never a gated user.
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
Below those, three sections fold open one at a time: who is gated, the changes seen since the
app started, and settings (starting at login, the raw status line, the version). Closing the
window leaves the app in the tray. It has one theme, a dark one.

![The window: blocked, allowed for a while, held shut by a safety rule, its list of changes, and without a daemon](tray-app/window.png)

These pictures are of the window's code in a headless browser over invented data
(`pnpm screenshots`). The app itself draws with the system's webview.

## Build and run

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

- **Run:** on KDE Plasma (Wayland), against the daemon: the icon registers in the tray,
  and the tooltip, the menu and the window show the daemon's verdict, or that it cannot be
  reached.
- **Not run:** an override sent to a real daemon (the tests send them to a stand-in), a click
  on the icon or on a menu entry, any other desktop, the login entry, an installed package,
  Windows and macOS.
- **The tray needs a StatusNotifierItem host.** KDE Plasma has one. GNOME needs the
  AppIndicator extension; without it there is no icon, and starting the app again opens the
  window. Whether a host shows the tooltip, and what it does with a left click, is the
  host's choice.
- **On Linux the app is its own StatusNotifierItem** (the `ksni` crate, over D-Bus), because
  the library Tauri's tray goes through there has no tooltip and reports no clicks. Windows
  and macOS use Tauri's tray; that half has been compiled and never run.
- **On Windows the app asks over the daemon's named pipe.** That end is tested in CI against
  a stand-in for the daemon. The app has never been started on Windows, and never asked the
  Windows service anything.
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
