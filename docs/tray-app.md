# The tray app

A small desktop app that shows the gate's state in the system tray and lets the person at the
desk override it. It is not released, and it needs the Rust daemon
([Trying the Rust version](trying-the-rust-version.md)): the bash script has no socket to ask.

It is a client and nothing more. It holds no privileges and never touches the firewall. It
asks the daemon over the same socket as the command line, and the daemon decides whether this
user may override: the person whose session is at the desk, or root, and never a gated user.
When the daemon turns a request down, the app shows the daemon's own words.

## What it shows

**The tray icon** is a gatehouse, after the gate in the project's mark. Each state has its own
shape, so it does not rest on colour:

![The six tray icons, on a light and a dark panel, and at tray size](tray-app/tray-icons.png)

From the left: allowed (the portcullis is up), blocked (it is down), blocked by a safety rule
(the memory floor or the GPU cooldown: a warning sign), an allow override and a block override
(a clock), and daemon not reachable (a question mark).

**The tray menu** is enough to use the app: the sentence `desk-gate status` prints, whether the
gate is automatic or overridden and for how long, Allow for 30 minutes / 1 hour / 4 hours /
until I say, Block until I say, Back to automatic, Open and Quit.

**The window** has the same, with the reason in plain words, since when, who is gated, an
override of any length up to seven days, and the changes seen since the app started. Closing
it leaves the app in the tray.

![The window in the light theme](tray-app/window-light.png)
![The window in the dark theme](tray-app/window-dark.png)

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

- **Run:** on KDE Plasma (Wayland), against the Rust daemon: the icon registers in the tray,
  and the menu and the window show the daemon's verdict.
- **Not run:** an override sent to a real daemon (the tests send them to a stand-in), any
  other desktop, the login entry, an installed package, Windows and macOS.
- **The tray needs a StatusNotifierItem host.** KDE Plasma has one. GNOME needs the
  AppIndicator extension; without it there is no icon, and starting the app again opens the
  window.
- **On Linux the icon has no tooltip of its own.** The library the tray goes through sets none
  there, so hovering shows only the app's name; the status sentence is the first line of the
  menu. On Windows and macOS the tooltip is that sentence.
- **The app asks; it is not told.** The protocol has no way to subscribe to changes, so the
  app asks for the status every 2 seconds while the window is open and every 10 while it is
  not.
- **It does not report idle.** On Linux that stays the agent's job, as a `systemd --user` unit.
