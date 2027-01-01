# desk-gate

A firewall gate (nftables on Linux) that keeps automated clients off a desktop's GPU services
while someone is using it. This file is for anyone (person or agent) changing it.

It is one Rust binary with three roles: a privileged `daemon` that decides and enforces, an
unprivileged `agent` in the person's session that reports idle, and the CLI. It runs on
Linux. The Windows version is a preview (see "Windows" below), and macOS is planned.

The README is for someone deciding whether to install it and then installing it: keep it
short. Detail goes in `docs/` (installing, integrating, troubleshooting, what it has been run
on), and the README links there.

The tray app (`app/`) is a Tauri app that shows the daemon's state and asks it for
overrides. It is released with desk-gate, under the same version. `docs/tray-app.md` says what it is and what has been run.

## Commands

```sh
mise run lint         # shellcheck, cargo fmt --check, cargo clippy with warnings as errors
mise run test         # cargo test: unit, CLI and install tests
mise run check        # both
mise run lint-windows # clippy on the Windows code, from Linux (needs the Windows target)
mise run test-netns   # the daemon against real nftables, in a namespace (see below)
mise run test-vm ubuntu  # a package on a real desktop, in a virtual machine (see below)
mise run deny         # cargo-deny: advisories, licences, bans, sources (needs cargo-deny)
mise run test-static  # the tests as a static musl build (needs the musl target)
mise run dist         # static binaries, release tarballs and packages into target/dist (needs both musl targets and nfpm)
mise run dist-app     # the tray app's packages, into target/dist beside those (run it after dist)
mise run check-app       # the tray app: the four below, in order
mise run lint-app        # its window: Biome, tsc, the npm licence check
mise run test-app        # its Vitest suite, then vite build
mise run lint-app-shell  # its shell: cargo fmt --check, clippy
mise run test-app-shell  # its cargo tests
mise run deny-app        # cargo-deny on its shell (needs cargo-deny)
mise run install      # the program, units, completions and (if absent) config; PREFIX, DESTDIR
mise run uninstall    # remove that again
```

The tasks are plain POSIX `sh` scripts in `mise-tasks/`. CI runs them directly, and so can
anyone without mise (`mise-tasks/check`).

Locally you need shellcheck on `PATH`, and rustup: `rust-toolchain.toml` pins the
toolchain, and rustup fetches it on first use. `deny`, `test-static`, `dist` and `lint-windows` need more
(cargo-deny; `rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl x86_64-pc-windows-msvc`; nfpm) and
are not part of `check`: CI runs them on every change, so a machine without them still
finds out. CI installs pinned versions of everything with `scripts/install-ci-tools.sh`
(shellcheck, TruffleHog, cargo-deny, nfpm) and `scripts/install-rust.sh` (rustup, the pinned
toolchain, the musl and Windows targets). The Forgejo workflow (`.forgejo/`) and the GitHub mirror's
(`.github/`) both run them, and the steps of the two jobs they share (`check`, `app`) must
stay the same. Only the checkout action differs there: each forge has its own
(`data.forgejo.org/actions/checkout`, `actions/checkout`), versioned separately. The mirror's
workflow also has `windows` and `tray`, which call `.github/workflows/windows.yml` and
`tray.yml`, as the release does. Forgejo has no Windows runner, and leaves both to the mirror.
Its own third job, `github`, waits for the mirror's run on a pull request's commit
(`scripts/wait-for-github.mjs`), so a pull request can't be merged before those have passed.

The tray app's tasks need more: Node and pnpm (`app/.node-version`, `packageManager` in
`app/package.json`), and for the shell the development packages of WebKitGTK 4.1 and the tray
library (`scripts/install-webview-deps.sh`, for Debian and Ubuntu). The shell embeds the built
window, so `test-app` comes before the two shell tasks. They are not part of `check`, so that
a release of the daemon does not depend on them. CI runs them in a second job, `app`, in a
`node` image whose tag is the Node pin: a step fails if the image and `app/.node-version`
disagree, and Renovate bumps the two together. The job ends with `mise-tasks/deny-app`
(cargo-deny, against `app/src-tauri/deny.toml`). It is not part of `check-app`: it fetches
the advisory database, so it can fail without a change here.

`mise run test-netns` (`tests/netns/run`) is the only test of what the daemon does to real
packets. It runs the daemon in an unprivileged user and network namespace, so it needs no
root and cannot touch the host's firewall, but it does need user and mount namespaces,
subordinate uids, `nft`, `ip`, `setpriv` and `python3`, which is why it is not part of
`check` or CI. In its mount namespace it binds a slow stand-in over `nft`, to stop the
daemon in the middle of an update.
Run it after any change to `src/ruleset.rs`, `src/daemon.rs`, `src/cli.rs`,
`src/platform/linux/nft.rs` or `sockdiag.rs`.

`mise run test-vm GUEST` (`tests/vm/run`) installs a package in a throwaway QEMU virtual
machine with a real desktop, and drives it as a person would: it locks, unlocks and idles
the screen with real key presses, kills and hangs the daemon, reboots, uninstalls and
upgrades. This machine is the gated client. It needs `/dev/kvm`, QEMU, ssh and `python3`,
about 6 GB of memory and 15 GB of disk for each guest, and no root. It is run by hand before a release
and is not part of `check` or CI. The first run downloads a cloud image and builds the
desktop on it (minutes); later runs start from that image, kept in `~/.cache/desk-gate-vm`.
A failed run keeps its logs and a screenshot there. `machine.py` is QEMU, `scenarios.py` is
the list every guest must pass. `linux.py` is what the Linux guests share, with the parts
for GNOME, Plasma and each package manager, and `ubuntu.py`, `debian.py`, `fedora.py` and
`arch.py` say which of those a guest is and how its image is made. `windows.py` is Windows 11,
which is installed from Microsoft's ISO: download it and give it with `--iso` the first time,
which takes about 15 minutes and 15 GB. It is installed without a product key, and needs
`swtpm` and the UEFI firmware in `/usr/share/edk2/x64`. Its packages are the `.msi` files the
mirror's CI makes (`gh run download`, artifact `desk-gate-windows-x86_64-msi`). Change `scenarios.py`
for what a release must do, and the others only for how a system does it. The images are
as old as the day they were built: `--rebuild` makes one from today's packages.

`desk-gate probe [SECONDS]` prints what the backends read on the machine it is run on
(sessions, memory, the kernel log, and with a number the idle source) and changes nothing.
Use it to check a desktop or distribution before claiming it in the README or in
`docs/compatibility.md`.

## Layout

- **The logic compiles and is tested on any target, with no privileges.** `src/decide.rs` is
  the decision: a pure function from the session, the override, memory, the last GPU fault and
  the time to allow or block and the reason. `src/daemon.rs` is one tick of the loop around it,
  generic over the backends and tested against fakes. `src/control.rs` is who may ask the
  daemon for what. `src/settings.rs` reads `desk-gate.toml` and writes changes into it.
  `src/ruleset.rs` renders the nftables text. `src/services.rs` is the known services and their
  usual ports, and `src/clients.rs` who might be worth gating; the tray app offers both.
  `src/check.rs` is `desk-gate check` and the app's page for it: it runs in whoever asks, never
  in the daemon, which makes no requests to the services it guards. `src/state.rs`, `src/protocol.rs` and `src/config.rs` are the formats.
- **What touches the machine is behind the traits in `src/platform/mod.rs`**: `Enforcer`,
  `SessionProbe`, `IdleSource`, `MemoryProbe`, `GpuFaultProbe`. `src/platform/linux/` holds
  Linux's implementations and `src/platform/windows/` Windows's. Another operating system is
  another directory there, and must not need a change to the logic.
- **`src/cli.rs` and `src/server.rs` are the program**: the commands, the daemon's
  threads and its socket. What is Linux's alone in them is under `#[cfg(not(windows))]`, and
  Windows's is under `#[cfg(windows)]` and in `src/cli/windows.rs`. `COMMANDS` in `cli.rs` is
  the one table of commands: the help, the usage errors and a test of the completions all
  come from it. Arguments are parsed by hand; there is no argument-parsing crate, by choice
  (the daemon is the privileged program, and its dependencies are kept few).
- **Tests sit beside what they test** (`#[cfg(test)]`). `tests/cli.rs` runs the real binary
  against the real loop and socket over fake backends. `tests/install.rs` stages the install route into a temporary
  `DESTDIR`. A test that cannot run where it is calls `skipped`, which prints `SKIPPED`
  past the harness's capture: look for it in a CI log before trusting a green run.
- **`install.sh`**, at the root, is the script a person downloads and runs. It picks this
  system's packages from the latest release, checks them and hands them to the package
  manager. `scripts/check-packages.sh` runs it for real in four distributions, with
  `DESK_GATE_RELEASES` standing in for the releases page. Its last line calls `main`, so that a
  download cut short does nothing. It is not `packaging/linux/install.sh`, the tarball's.
- **`packaging/linux/`** has the daemon's unit, the agent's user unit, the sysusers entry,
  `install.sh` and `uninstall.sh`. **`packaging/completions/`** has the three completion
  scripts, written by hand and compiled into the binary (`desk-gate completions`).
- **`scripts/dist.sh`** assembles the tree a release tarball holds, and the tarball.
  `mise run install`, CI and the release all go through it and through that tree's
  `install.sh`, so there is one install route. `scripts/check-dist.sh` checks the result
  as a downloader would use it.
- **`scripts/package.sh`** makes a `.deb`, an `.rpm` and an Arch package from that same
  tree with nfpm (`packaging/linux/nfpm.yaml`), with the units rewritten to `/usr/bin`.
  A package installs under `/usr`; `install.sh` installs under `/usr/local` and `/etc`.
  `packaging/linux/package/` has the scripts the package managers run: they create the
  user, write a config only if there is none, restart a running daemon on upgrade, and on
  removal stop it and delete the firewall table. They enable and start nothing.
  `scripts/check-packages.sh` installs and removes each package in a Debian, Fedora and
  Arch container (podman or docker); only the GitHub workflows run it.
- **`scripts/package-tray.sh`** makes the tray app's packages (`packaging/linux/tray/`). They are
  separate because the app needs a desktop, GTK and WebKitGTK, which desk-gate must not bring
  to a machine nobody sits at. `.github/workflows/tray.yml` builds them on Debian 12, on
  purpose an old one: the program runs only where glibc is at least as new. The desktop entry
  keeps the program's name, or a Wayland desktop shows the window without its icon.

## Windows

A preview: released unsigned, and run on a desktop only in a virtual machine
(`mise run test-vm windows`). `src/platform/windows/` has the backends, each small enough to read: `wfp.rs` (the `Enforcer`, as Windows Filtering Platform filters;
its head says how the gate fails closed), `sessions.rs`, `idle.rs`, `tcp.rs`, `pipe.rs` (the
named pipe that stands where the socket does), `identity.rs` (accounts as the numbers the
logic uses), `secure.rs` (the directory only SYSTEM and administrators can write),
`service.rs` (the service control manager: install, start, stop, and the dispatcher the
service runs under), `agents.rs` (the agent the service starts in each logged-in session),
`console.rs` (Ctrl-C for the daemon in the foreground) and `process.rs` (tests only: a child
with or without administrator rights). `src/cli/windows.rs` puts them together: `daemon`,
`service`, `load`, `close`, `probe`. The design is the forge's issue 7.

- **The installer is an MSI that nfpm writes** (`packaging/windows/nfpm.yaml`,
  `scripts/package-msi.sh`), on Linux, around the `desk-gate.exe` and `desk-gate-tray.exe` that
  the `build` and `app` jobs of `.github/workflows/windows.yml` built: its `msi` job. It registers nothing itself. Its three scripts in
  `packaging/windows/package/` call `desk-gate service install` and `service uninstall`, so
  there is one way a service is registered, and keep the machine's `PATH`. They are `.cmd`
  because a PowerShell script hook fails under a Group Policy execution policy; the `PATH`
  edit is an inline PowerShell command, which that policy does not cover. The `check-msi`
  job runs `scripts/check-msi.ps1`: install, reinstall over the running service, uninstall.
  Never change `upgrade_code`. WiX is not used: its current releases come with a fee
  agreement.
- **It is built and tested only in the mirror's CI** (`windows.yml`'s `build`, `app`,
  `msi` and `check-msi`), on a runner
  with administrator rights. Pushing a branch starts it there. The firewall tests add and
  remove real filters under keys of their own (`Keys::for_tests`), and with
  `DESK_GATE_TEST_WFP=required`, which CI sets, they fail if they cannot run.
- **The gate is open only while a live daemon holds a dynamic session.** The block filters
  are persistent; the permit and the drain filters must never be, and must be added through
  the dynamic session only. A watchdog thread in `wfp.rs` removes them when `hold_open`
  stops being called.
- **The pipe says who the peer is, and only after the peer has sent something.** The server
  reads the first request, then asks the pipe, then answers. Never take an identity from a
  request.
- **`identity.rs` is where SIDs become numbers.** 0 is a process with the Administrators
  group enabled, which stands where root does in `control.rs`. The numbers last as long as
  the process and are never stored.
- **The desk user's agent may be elevated.** With UAC off, or as the built-in Administrator,
  everything that user runs has the Administrators group enabled. So the pipe gives a `Who`
  (the account's number, and whether it is an administrator), and `Who::uid` answers 0 only
  for an administrator who is not the account at the desk. The daemon's session probe tells
  `identity.rs` who is at the desk on every tick. `control.rs` knows none of this.
- **The service is LocalSystem, on purpose.** The firewall engine's default access lets
  administrators and a few named services add filters, not LocalService or NetworkService,
  and starting the agent in a session (`WTSQueryUserToken`) needs LocalSystem. Its
  privileges are cut down to the list in `service.rs`.
- **It reports running only when the gate is in place**: filters loaded, pipe listening,
  first verdict written. The control handler does nothing but send on a channel; never
  block or lock in it.
- **`C:\ProgramData\desk-gate` is trusted only by its owner and access list.** `secure.rs`
  makes it, or takes an existing one only if SYSTEM or the Administrators group owns it, and
  resets its access list. The config and the override file are read only if such an owner
  owns them. ProgramData lets any user create directories, so do not skip these checks.
- **A stop or a crash cuts established connections at once**, unlike Linux: the drain filter
  lives in the dynamic session, which ends with the process. Moving it out of the session
  would mean a filter that outlives a dead daemon, so it would need its own expiry first.
- **The agent started by the service runs with `--service`** and ends when the daemon goes
  away, so a restarted service does not collect agents. `agents.rs` is re-run every tick.
- **The service tests change the machine** (the real service name, the real ProgramData
  directory, the installed filter keys), so they run only with
  `DESK_GATE_TEST_SERVICE=required`, which CI sets; anywhere else they print `SKIPPED`.
  `DESK_GATE_TEST_CTRL_BREAK` and `DESK_GATE_TEST_SESSION_CHANGE` make the two steps a
  machine may not allow into failures. They run the built `desk-gate.exe` beside the test
  binary, and an "ordinary user" in them is this account with a restricted token.
- **FFI is `windows-sys` declarations and nothing else.** `unsafe` is denied crate-wide; each
  call sits in a small function with `#[allow(unsafe_code)]` and a `SAFETY` comment. Keep
  parsing out of those functions (`tcp.rs` reads the table as bytes in safe code).
- **`std::os::windows` is not used.** Handles are `Handle` in `platform/windows/mod.rs`, and
  strings go through `wide`. Keeping to `windows-sys` alone is also what lets the Windows
  modules be type-checked on Linux without a Windows `std`.
- **Run `mise run lint-windows` after any change Windows compiles**, and
  `mise-tasks/lint-windows app/src-tauri` for the app's shell (it needs `app/dist`, and `llvm-rc` from LLVM). It finds
  on Linux what the compiler and clippy would find in the mirror's CI. It runs no tests.

## The tray app's layout

- **`app/src-tauri/` is the shell**, a crate and a Cargo workspace of its own, with its own
  lockfile, so the webview's dependencies stay out of the daemon's. It depends on the root
  crate for the protocol types, the status line and the clock. `transport.rs` is the only
  place that knows how the daemon is reached (a Unix socket; on Windows the named pipe,
  through the root crate's `PipeStream`). `gate.rs` and `menu_text.rs` are plain values and
  words, with the tests. `tray/`, `window.rs` and `poller.rs` touch the desktop. `tray/mod.rs` decides what the tray shows
  (picture, tooltip, menu rows) and what a choice does; `tray/sni.rs` draws it on Linux as a
  StatusNotifierItem (ksni) and `tray/native.rs` everywhere else with Tauri's tray. A change
  to the menu goes in `mod.rs`, never in one backend.
- **`app/src/` is the window**: Vite, React, TypeScript and Tailwind 4. `lib/backend.ts` is the
  one module that calls the shell; in a browser it hands over to `lib/backend.mock.ts`.
  `lib/describe.ts` decides what is shown for a look at the gate, and is pure. Components
  only lay that out.
- **`app/fixtures/` is shared by both sides' tests.** `reasons.json` lists every reason the
  daemon can give and the tray picture for it. `app-state.json` is what the shell sends the
  window, and `settings.json`, `candidates.json` and `check.json` the rest, written by the shell's tests (`DESK_GATE_WRITE_FIXTURES=1 cargo test` rewrites it).
- **The state icons are the SVGs in `app/src/icons/`**, one for each `TrayState`. The window
  uses them as masks over the theme's colours (`state-icon-*` in `app.css`). The tray shows
  the PNGs in `app/src-tauri/icons/tray/`, drawn from the same shapes at each size; nothing
  here generates them, so a changed SVG needs new PNGs beside it. The shell's tests check the
  sizes and that the colours are the same.
- **The app's own icon** (`app/src-tauri/icons/`) is the window's gate on an off-white tile. At
  32 pixels and below, where the painting blurs, it is the tray's gate shape in brown. `tauri
  icon` makes every size from one picture, so it would undo that.
- **The gate in the window** is `app/src/art/gate.png`,
  four poses of the gate side by side, shut to open, and `gate-art` in `app.css`
  swings it by moving the background. A button or box gets its edge from `frame`.
- **`pnpm screenshots`** (`app/scripts/screenshots.ts`) takes every scene in both themes from a
  headless Chromium over the mocked backend. The pictures in `docs/tray-app/` are made from
  those by hand; keep them few and small.

## Releasing

Releases are published from the public GitHub mirror by `.github/workflows/release.yml`,
when a tag arrives there.

Before a release that changes the workflows, rehearse it: `gh workflow run release.yml -R
pjrobot/desk-gate --ref <branch>` builds and checks every file, keeps them as artifacts and
publishes nothing.

1. In one PR: set `version` in `Cargo.toml`, `app/src-tauri/Cargo.toml` and `app/package.json`
   (and run `cargo check` in both crates so each `Cargo.lock` follows), and turn `(unreleased)` in `CHANGELOG.md` into the date. Check the README's
   "What it has run on" table and `docs/compatibility.md` still say only what has been run. Run
   `mise run dist x86_64` and `mise run dist-app`, then `mise run test-vm GUEST --previous <directory with the last
   release's packages>` for `ubuntu`, `debian`, `fedora` and `arch`, and for `windows` with
   `--package <the .msi from CI>`. They can run side by side.
2. Merge, then tag the merge commit `v<version>` on Forgejo and push the tag.
3. The push mirror carries the tag to GitHub. The workflow stops unless the tag equals
   the crate version and the changelog has a dated section for it. It then runs `check`,
   `deny` and `test-static`, builds static musl binaries for x86_64 and aarch64
   (`mise-tasks/dist`) and the packages around them, checks the tarballs
   (`scripts/check-dist.sh`), installs the packages in containers
   (`scripts/check-packages.sh`), and runs `windows.yml` as CI does. A last job, the only
   one that may write, checks every checksum, attests the files' build provenance, and
   publishes `desk-gate-linux-<arch>.tar.gz`, `.deb`, `.rpm` and `.pkg.tar.zst`, and
   `desk-gate-tray-linux-x86_64`'s three packages, `desk-gate-windows-x86_64.msi` and `.exe`
   (unsigned), with a `.sha256` beside each, and `install.sh`.
   `scripts/release-notes.sh` makes the notes from the changelog. The file names carry no version so that the README's
   `releases/latest/download/...` links keep working. A tag with a suffix
   (`v0.3.0-rc.1`) is published as a pre-release and does not become `latest`.
4. Check the release: download a tarball and a package as the README says,
   `sha256sum -c`, and `gh attestation verify <file> --repo pjrobot/desk-gate`.
5. Add a new `## <next> (unreleased)` section to the changelog.

## Invariants

- **Fail closed.** Anything desk-gate can't read (the session, and memory unless its floor
  is off, at 0) blocks. Allows
  expire unless renewed (`open_ttl`); loading the table recreates it blocked; stopping and
  the unit's `ExecStopPost` both close the gate. This is the contract of
  `Enforcer::hold_open`: the gate is open only while it keeps being called.
- **Never root.** The daemon needs `CAP_NET_ADMIN` and nothing else, and runs as its own
  user. It refuses to run as root, and tests check it (`refuse_root` in `src/cli.rs`, and
  the real binary as uid 0 of a user namespace in `tests/cli.rs`). Windows is the
  exception, and a known cost: its service is LocalSystem, with its privileges cut down,
  because nothing less can do the job there (see "Windows").
- **The memory floor and the GPU-reset cooldown come before overrides** in the decision. An
  `allow` must never get past them.
- **The state file's format is an interface**: `<allowed|blocked> <since> <reason>`, with the
  reasons `docs/integrating.md` lists. Other tools parse it. Changing a reason string or the field order
  is a breaking change: say so in the changelog. The tests in `src/state.rs` and
  `src/decide.rs` pin it.
- **So is what `status` prints**, including the `watcher not running` line on standard
  output and exit status 1 when the daemon is down: scripts depend on it.
  New information goes to standard error or to `--json`. On Windows the line's hint names `desk-gate probe` instead of `nft`
  (`NOT_RUNNING` in `src/state.rs`).
- **So is the socket protocol** (`src/protocol.rs`): other programs speak it. Adding a
  request or an optional field is fine; changing or removing one is a breaking change.
- **Only new connections are refused at once.** Established ones are reset after the drain
  delay, never immediately, so in-flight calls can finish. On Linux this holds even when the
  daemon is stopped or killed. On Windows it holds only while the daemon lives: a stop or a
  crash cuts them at once (see "Windows").
- **The table is desk-gate's own** (`inet desk_gate`, priority `filter - 5`). Never touch the
  distro firewall's tables.
- **The README's "What it has run on" table and `docs/compatibility.md` are part of the product.** Don't claim a desktop,
  compositor, distribution or architecture that hasn't actually been run.
- **The daemon trusts the socket, not the request.** Who a peer is comes from
  `SO_PEERCRED` (on Windows, from the pipe client's token). Idle reports count only from the user whose session is at the desk, overrides
  only from that user or root, and neither from a gated user.
- **No agent means in use.** An unlocked session counts as idle only while that session's
  agent keeps saying so. A report that isn't repeated lapses, and so does one whose
  connection closes.
- **`desk-gate.toml` is the only settings file.** What `desk-gate config` or the app changes is
  written into it by the daemon (`src/settings.rs`): the one value, with every comment and the
  rest of the file as they were. The file is read again for each change, so what someone typed
  there since is kept. `[labels]` is its one section and stays last: a new setting goes in before
  its heading (`with_new_line`). On Linux the unit's `ExecStartPre=+` gives the daemon's group the
  directory, and `ReadWritePaths=` opens it.
- **The settings are changed by whoever may override**: the user at the desk, or root, and
  nobody is asked for a password. A gated user may change nothing. Root and the user at the
  desk can't be gated, as nobody would be left to undo it.
- **A change is in force before it is kept.** The firewall takes the new gate, blocked, then the
  file is written, and only then does the daemon work to it. If either fails, the old gate goes
  back. Only the decision loop does this; the socket's threads hand it the change and wait.
- **`decide` stays pure.** No clock, file or environment is read in `src/decide.rs`; what
  it needs is passed in.
- **No C libraries.** Every dependency is Rust down to the system calls, which is what lets
  the release be a static musl binary linked by the toolchain's own `rust-lld`
  (`.cargo/config.toml`) with no C cross-compiler. Programs are run by absolute path with
  an empty environment (`nft`, `journalctl`), never through `PATH`. Dependencies must be
  under a licence MIT can ship with; rustables (GPL) is why `nft` is run and not linked.
  `deny.toml` holds both rules, and CI enforces it.
- **The unit is started when the gate is in place, and stopped without a casualty.** It is
  `Type=notify`: the daemon sends `READY=1` (`src/platform/linux/notify.rs`, the sd_notify
  datagram written out, no libsystemd) after the table is loaded, the socket bound and the
  first tick done, never before. Other units depend on `desk-gate.service` by name and may
  start it at any time; its name and that promise are an interface. `KillMode=mixed`
  signals the daemon alone, and `NftEnforcer` runs an `nft` that was killed by a signal
  once more, so a stop mid-update still ends blocked with `watcher stopped` in the state
  file and no warning. The namespace suite checks both, each way of being signalled.
- **`install.sh` does only what it says at its top**: it copies files, and starts, stops,
  enables, creates and removes nothing. It must stay short enough to read before running
  it with sudo. `tests/install.rs` pins the file list, the modes and that no command is run
  on the person's behalf.
- **The daemon removes only named files from its runtime directory** (`STALE` in
  `src/daemon.rs`), never "everything it doesn't know": the directory is whatever
  `DESK_GATE_RUN` says.
- **(Tray app) A client only.** It never touches the firewall, holds no privileges, and sends
  the daemon nothing but `status`, `override`, `auto`, `settings`, `refusals`, `add`,
  `remove`, `label` and `set`. Who may do what is the daemon's decision; a refusal is shown in the daemon's words. Beside the daemon
  it talks only to the services on the gated ports, for the connection check, with GETs that
  change nothing.
- **(Tray app) The protocol's types are not copied.** The shell uses the root crate's. The
  window's TypeScript describes the JSON, and the shared fixtures fail one side's tests when
  the other changes it. A new reason in `src/decide.rs` fails the shell's tests until it is
  in `app/fixtures/reasons.json`, and then the window's until it has words for it.
- **(Tray app) Every colour, size, corner and gap is a token** in `app/src/styles/tokens.css`.
  Components use the Tailwind utilities made from them and no raw values, and a colour pair a
  component uses is listed in `app/src/theme/pairs.ts`; tests check both.
- **(Tray app) No private packages.** The repo is public, so everything `app/` installs comes
  from a public registry. The Biome and TypeScript settings come from
  `@peterramsay/biome-config` and `@peterramsay/tsconfig` on npmjs.com, and `app/biome.json`
  and `app/tsconfig.json` hold only what is particular to this app. The contrast test is still
  the app's own.

## Gotchas

- **The repo is public**, and the GitHub copy is a mirror of a self-hosted Forgejo. Nothing in it
  may refer to private infrastructure: not in files, and not in commit messages either.
- The `open` and `drain` sets hold one element, `tcp`, as a flag with a timeout; the rules
  test `meta l4proto` against them. `add element` alone does not renew a timeout, which is
  why every update flushes the set first, in the same transaction.
- **Counting a refusal is a rule of its own, before the one that refuses.** A set that is full
  ends the rule it is in, so `update @refused4 {...} reject` would let the client in. The sets'
  timeouts stop while the machine is suspended: `Awake` in `src/platform/linux/nft.rs` turns
  them into times. One `nft` run listing two sets fails on some of them, so the whole table is
  listed.
- The rules that reset established connections must never match a reset
  (`tcp flags & rst != rst`): the reset one chain sends passes through the other, and
  rejecting it there would swallow it.
- zbus is async and there is no runtime in the program: each call goes through
  `zbus::block_on` on the calling thread. Don't add tokio for it.
- The daemon is woken by three things besides its poll: the socket, the logind watcher
  (`logind::watch`, any signal from logind) and the kernel-log follower. All three send
  `Wake::Kick` into `run_loop`. A new source of change should do the same, or it is only
  noticed at the next poll.
- `journalctl` and `nft` are started with an empty environment, so a stand-in for one in a
  test gets no variables and no `PATH`: everything it needs goes in its text
  (`src/platform/linux/journal.rs` has the pattern).
- A test that writes a script and runs it must write it with `write_script`
  (`src/control.rs` tests), which has another process do the writing. Written by the test
  itself, the file is open for writing when another test's thread forks, and running it
  fails now and then with "Text file busy".
- The musl targets are not in `rust-toolchain.toml`, on purpose: rustup would then fetch
  them on every machine at first use. CI adds them in `scripts/install-rust.sh`.
- `cargo deny` fetches the advisory database, so it can fail without any change here when
  a new advisory lands. That is why it is its own CI step and not part of `check`.
- A package's example config is in `/usr/share/desk-gate`, not `/usr/share/doc`: a minimal
  Debian leaves `/usr/share/doc` out, and the install script copies the example from there.
- A release candidate's package version is written so it sorts before the release:
  `0.2.0~rc.1` for dpkg and rpm, `0.2.0rc.1` for pacman. `scripts/package.sh` does it.
- The release tarballs are named without a version and unpack to a directory with one.
  `scripts/dist.sh` reads the version from `Cargo.toml`, not from the binary, because the
  aarch64 binary can't be run where it is built.
- (Tray app) `cargo` in `app/src-tauri` fails without `app/dist`: the shell embeds the built
  window at compile time. A plain `cargo build` there also makes a binary that loads the dev
  server's address, not the built window; use `pnpm tauri build` (add `--debug --no-bundle`
  for a quick one).
- (Tray app) Tauri's tray on Linux goes through libayatana-appindicator, which has no tooltip
  and reports no clicks on the icon. That is why Linux has its own backend (`tray/sni.rs`).
  `tray/native.rs` is still compiled on Linux, so that clippy sees it, but never runs there.
- (Tray app) A new crate or npm package with a licence not yet listed fails CI. Add the
  licence to `app/src-tauri/deny.toml` or `app/src/lib/licenses.ts` only if it is permissive,
  with the name of what needs it.
- (Tray app) Don't open the app's window on a desktop someone is using just to look at a
  change. `pnpm screenshots` draws every state without one.
