# desk-gate

An nftables gate that keeps automated clients off a desktop's GPU services while someone is
using it. This file is for anyone (person or agent) changing it.

It is one Rust binary with three roles: a privileged `daemon` that decides and enforces, an
unprivileged `agent` in the person's session that reports idle, and the CLI. Linux only so
far; Windows and macOS backends are planned. Release 0.1 was a bash script, retired in 0.2;
it is in the `v0.1.0` tag, and `migrate-config` still reads its config.

## Commands

```sh
mise run lint         # shellcheck, cargo fmt --check, cargo clippy with warnings as errors
mise run test         # cargo test: unit, CLI and install tests
mise run check        # both
mise run test-netns   # the daemon against real nftables, in a namespace (see below)
mise run deny         # cargo-deny: advisories, licences, bans, sources (needs cargo-deny)
mise run test-static  # the tests as a static musl build (needs the musl target)
mise run dist         # static binaries and release tarballs into target/dist (needs both musl targets)
mise run install      # the program, units, completions and (if absent) config; PREFIX, DESTDIR
mise run uninstall    # remove that again
```

The tasks are plain POSIX `sh` scripts in `mise-tasks/`. CI runs them directly, and so can
anyone without mise (`mise-tasks/check`).

Locally you need shellcheck on `PATH`, and rustup: `rust-toolchain.toml` pins the
toolchain, and rustup fetches it on first use. `deny`, `test-static` and `dist` need more
(cargo-deny; `rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl`) and
are not part of `check`: CI runs them on every change, so a machine without them still
finds out. CI installs pinned versions of everything with `scripts/install-ci-tools.sh`
(shellcheck, TruffleHog, cargo-deny) and `scripts/install-rust.sh` (rustup, the pinned
toolchain, the musl targets). The Forgejo workflow (`.forgejo/`) and the GitHub mirror's
(`.github/`) both run them, and their steps must stay the same. Only the checkout action
differs: each forge has its own (`data.forgejo.org/actions/checkout`, `actions/checkout`),
versioned separately.

`mise run test-netns` (`tests/netns/run`) is the only test of what the daemon does to real
packets. It runs the daemon in an unprivileged user and network namespace, so it needs no
root and cannot touch the host's firewall, but it does need user and mount namespaces,
subordinate uids, `nft`, `ip`, `setpriv` and `python3`, which is why it is not part of
`check` or CI. In its mount namespace it binds a slow stand-in over `nft`, to stop the
daemon in the middle of an update.
Run it after any change to `src/ruleset.rs`, `src/daemon.rs`, `src/cli.rs`,
`src/platform/linux/nft.rs` or `sockdiag.rs`.

`desk-gate probe [SECONDS]` prints what the backends read on the machine it is run on
(sessions, memory, the kernel log, and with a number the idle source) and changes nothing.
Use it to check a desktop or distribution before claiming it in the README.

## Layout

- **The logic compiles and is tested on any target, with no privileges.** `src/decide.rs` is
  the decision: a pure function from the session, the override, memory, the last GPU fault and
  the time to allow or block and the reason. `src/daemon.rs` is one tick of the loop around it,
  generic over the backends and tested against fakes. `src/control.rs` is who may ask the
  daemon for what. `src/ruleset.rs` renders the nftables text. `src/state.rs`,
  `src/protocol.rs` and `src/config.rs` are the formats.
- **What touches the machine is behind the traits in `src/platform/mod.rs`**: `Enforcer`,
  `SessionProbe`, `IdleSource`, `MemoryProbe`, `GpuFaultProbe`. `src/platform/linux/` holds
  the only implementations. Another operating system is another directory there, and must not
  need a change to the logic.
- **`src/cli.rs` and `src/server.rs` are the Linux program**: the commands, the daemon's
  threads and its socket. `COMMANDS` in `cli.rs` is the one table of commands: the help,
  the usage errors and a test of the completions all come from it. Arguments are parsed by
  hand; there is no argument-parsing crate, by choice (the daemon is the privileged
  program, and its dependencies are kept few).
- **`src/migrate.rs`** turns 0.1's `desk-gate.conf` into TOML. It reads the old file as text
  and never runs it: anything but a plain assignment is an error with its line number.
  0.1's settings are finished, so its `SETTINGS` table does not grow;
  `tests/fixtures/desk-gate-0.1.conf` is the example 0.1 shipped.
- **Tests sit beside what they test** (`#[cfg(test)]`), named after the bats case of 0.1's
  suite they came from where there is one (the comment above each names it; the suite is
  in the `v0.1.0` tag). `tests/cli.rs` runs the real binary against the real loop and
  socket over fake backends. `tests/install.rs` stages the install route into a temporary
  `DESTDIR`. A test that cannot run where it is calls `skipped`, which prints `SKIPPED`
  past the harness's capture: look for it in a CI log before trusting a green run.
- **`packaging/linux/`** has the daemon's unit, the agent's user unit, the sysusers entry,
  `install.sh` and `uninstall.sh`. **`packaging/completions/`** has the three completion
  scripts, written by hand and compiled into the binary (`desk-gate completions`).
- **`scripts/dist.sh`** assembles the tree a release tarball holds, and the tarball.
  `mise run install`, CI and the release all go through it and through that tree's
  `install.sh`, so there is one install route. `scripts/check-dist.sh` checks the result
  as a downloader would use it.

## Releasing

Releases are published from the public GitHub mirror by `.github/workflows/release.yml`,
when a tag arrives there.

1. In one PR: set `version` in `Cargo.toml` (and run `cargo check` so `Cargo.lock`
   follows), and turn `(unreleased)` in `CHANGELOG.md` into the date. Check the README's
   requirements table still says only what has been run.
2. Merge, then tag the merge commit `v<version>` on Forgejo and push the tag.
3. The push mirror carries the tag to GitHub. The workflow stops unless the tag equals
   the crate version and the changelog has a dated section for it. It then runs `check`,
   `deny` and `test-static`, builds static musl binaries for x86_64 and aarch64
   (`mise-tasks/dist`), checks the tarballs (`scripts/check-dist.sh`), attests their build
   provenance, and publishes `desk-gate-linux-<arch>.tar.gz` with a `.sha256` beside each.
   The tarball names carry no version so that the README's
   `releases/latest/download/...` links keep working. A tag with a suffix
   (`v0.3.0-rc.1`) is published as a pre-release and does not become `latest`.
4. Check the release: download a tarball as the README says, `sha256sum -c`, and
   `gh attestation verify <tarball> --repo pjrobot/desk-gate`.
5. Add a new `## <next> (unreleased)` section to the changelog.

## Invariants

- **Fail closed.** Anything desk-gate can't read (memory, the session) blocks. Allows
  expire unless renewed (`open_ttl`); loading the table recreates it blocked; stopping and
  the unit's `ExecStopPost` both close the gate. This is the contract of
  `Enforcer::hold_open`: the gate is open only while it keeps being called.
- **Never root.** The daemon needs `CAP_NET_ADMIN` and nothing else, and runs as its own
  user. It refuses to run as root, and tests check it (`refuse_root` in `src/cli.rs`, and
  the real binary as uid 0 of a user namespace in `tests/cli.rs`).
- **The memory floor and the GPU-reset cooldown come before overrides** in the decision. An
  `allow` must never get past them.
- **The state file's format is an interface**: `<allowed|blocked> <since> <reason>`, with the
  reasons the README lists. Other tools parse it. Changing a reason string or the field order
  is a breaking change: say so in the changelog. The tests in `src/state.rs` and
  `src/decide.rs` pin it.
- **So is what `status` prints**, including the `watcher not running` line on standard
  output and exit status 1 when the daemon is down: 0.1's users and their scripts depend
  on it. New information goes to standard error or to `--json`.
- **So is the socket protocol** (`src/protocol.rs`): other programs speak it. Adding a
  request or an optional field is fine; changing or removing one is a breaking change.
- **Only new connections are refused at once.** Established ones are reset after the drain
  delay, never immediately, so in-flight calls can finish.
- **The table is desk-gate's own** (`inet desk_gate`, priority `filter - 5`). Never touch the
  distro firewall's tables.
- **The README's requirements table is part of the product.** Don't claim a desktop,
  compositor, distribution or architecture that hasn't actually been run.
- **The daemon trusts the socket, not the request.** Who a peer is comes from
  `SO_PEERCRED`. Idle reports count only from the user whose session is at the desk, overrides
  only from that user or root, and neither from a gated user.
- **No agent means in use.** An unlocked session counts as idle only while that session's
  agent keeps saying so. A report that isn't repeated lapses, and so does one whose
  connection closes.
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

## Gotchas

- **The repo is public**, and the GitHub copy is a mirror of a self-hosted Forgejo. Nothing in it
  may refer to private infrastructure: not in files, and not in commit messages either.
- The `open` and `drain` sets hold one element, `tcp`, as a flag with a timeout; the rules
  test `meta l4proto` against them. `add element` alone does not renew a timeout, which is
  why every update flushes the set first, in the same transaction.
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
- The release tarballs are named without a version and unpack to a directory with one.
  `scripts/dist.sh` reads the version from `Cargo.toml`, not from the binary, because the
  aarch64 binary can't be run where it is built.
