# desk-gate

An nftables gate that keeps automated clients off a desktop's GPU services while someone is
using it. This file is for anyone (person or agent) changing it.

There are two implementations in this repo for now:

- **The bash script**, `desk-gate`, plus `systemd/desk-gate.service`. It is the released one:
  the README's install steps, the release workflow and `mise run install` are all about it.
- **The Rust port** (`Cargo.toml`, `src/`, `tests/`, `packaging/linux/`), which will replace it.
  One binary with three roles: a privileged `daemon` that decides and enforces, an unprivileged
  `agent` in the person's session that reports idle, and the CLI. Linux only so far; nothing
  is released yet. `mise run install-rust` installs it for a trial beside the script, under
  its own names (`desk-gate-rs`); `docs/trying-the-rust-version.md` is the procedure.

Until the port is released, a change in behaviour goes into both, and the state file's format
and reason strings must stay the same in both.

## Commands

```sh
mise run lint        # shellcheck
mise run test        # bats test/
mise run lint-rust   # cargo fmt --check, cargo clippy with warnings as errors
mise run test-rust   # cargo test
mise run check       # all four
mise run test-netns  # the Rust daemon against real nftables, in a namespace (see below)
mise run install     # the bash script, its unit and (if absent) config; PREFIX, DESTDIR
mise run install-rust    # the Rust port for a trial, as desk-gate-rs; PREFIX, DESTDIR
mise run uninstall-rust  # remove that again
```

The tasks are plain POSIX `sh` scripts in `mise-tasks/`. CI runs them directly, and so can
anyone without mise (`mise-tasks/check`).

Locally you need shellcheck and bats on `PATH`, and rustup: `rust-toolchain.toml` pins the
toolchain, and rustup fetches it on first use. CI installs pinned versions of everything with
`scripts/install-ci-tools.sh` (shellcheck, bats, TruffleHog) and `scripts/install-rust.sh`
(rustup, then the pinned toolchain). The Forgejo workflow (`.forgejo/`) and the GitHub
mirror's (`.github/`) both run them, and their steps must stay the same. Only the checkout action
differs: each forge has its own (`data.forgejo.org/actions/checkout`, `actions/checkout`),
versioned separately.

`mise run test-netns` (`test/netns/run`) is the only test of what the Rust port does to real
packets. It runs the daemon in an unprivileged user and network namespace, so it needs no root
and cannot touch the host's firewall, but it does need user namespaces, subordinate uids, `nft`,
`ip`, `setpriv` and `python3`, which is why it is not part of `check` or CI. Run it after any
change to `src/ruleset.rs`, `src/platform/linux/nft.rs` or `sockdiag.rs`.

`desk-gate probe [SECONDS]` prints what the Rust backends read on the machine it is run on
(sessions, memory, the kernel log, and with a number the idle source) and changes nothing. Use
it to check a desktop or distribution before claiming it in the README.

`desk-gate migrate-config [--from CONF] [--to TOML|-] [--force]` turns the bash version's
`desk-gate.conf` into `desk-gate.toml` (`src/migrate.rs`). It reads the old file as text and
never runs it: anything but a plain assignment is an error with its line number. A new setting
in the script needs a row in its `SETTINGS` table, and a test fails until it has one.

`mise-tasks/install-rust` must stay safe to read and run with sudo: no cargo as root, nothing
started or enabled, nothing of the bash install replaced, and a drop-in that makes the two
services conflict because they share the table and `/run/desk-gate`. `tests/install.rs` stages
it into a temporary `DESTDIR` and pins the file list and modes.

## The Rust port's layout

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
  threads and its socket.
- **Tests sit beside what they test** (`#[cfg(test)]`), named after the bats case they came
  from where there is one. `tests/cli.rs` runs the real binary against the real loop and
  socket over fake backends.
- **`packaging/linux/`** has the daemon's unit, the agent's user unit and the sysusers entry.
  They name `/usr/local/bin/desk-gate`; the trial install rewrites that to `desk-gate-rs`.

## Releasing

1. Set `VERSION` in `desk-gate`, and turn `(unreleased)` in `CHANGELOG.md` into the date.
2. Merge, then tag the merge commit `v<version>` on Forgejo and push the tag.
3. The push mirror carries the tag to GitHub, where `.github/workflows/release.yml` checks that
   the tag matches `desk-gate --version`, runs the bash lint and tests, and publishes the script with
   its `desk-gate.sha256`. That is what the README's install steps download.
4. Add a new `## <next> (unreleased)` section to the changelog.

## Invariants

These hold for both implementations unless one is named.

- **Fail closed.** Anything desk-gate can't read (memory, the session, the state file) blocks.
  Allows expire unless renewed (`open_ttl`, `DESK_GATE_OPEN_TTL`); loading the table recreates
  it blocked; stopping and the unit's `ExecStopPost` both close the gate. In the Rust port this
  is the contract of `Enforcer::hold_open`: the gate is open only while it keeps being called.
- **Never root.** The bash watcher as root would find no graphical session and allow for good.
  The Rust daemon needs `CAP_NET_ADMIN` and nothing else, and runs as its own user. Both
  refuse to run as root, and tests check it.
- **The memory floor and the GPU-reset cooldown come before overrides** in the decision. An
  `allow` must never get past them.
- **The state file's format is an interface**: `<allowed|blocked> <since> <reason>`, with the
  reasons the README lists. Other tools parse it. Changing a reason string or the field order
  is a breaking change: say so in the changelog. `test/cli.bats` and the tests in
  `src/state.rs` and `src/decide.rs` pin it.
- **Only new connections are refused at once.** Established ones are reset after the drain
  delay, never immediately, so in-flight calls can finish.
- **The table is desk-gate's own** (`inet desk_gate`, priority `filter - 5`). Never touch the
  distro firewall's tables.
- **The script can be sourced** (the tests do): everything above the final `case` defines
  functions and settings and runs nothing with side effects.
- **The README's requirements table is part of the product.** Don't claim a desktop,
  compositor or GPU that hasn't actually been run.
- **(Rust) The daemon trusts the socket, not the request.** Who a peer is comes from
  `SO_PEERCRED`. Idle reports count only from the user whose session is at the desk, overrides
  only from that user or root, and neither from a gated user.
- **(Rust) No agent means in use.** An unlocked session counts as idle only while that
  session's agent keeps saying so. A report that isn't repeated lapses, and so does one whose
  connection closes.
- **(Rust) `decide` stays pure.** No clock, file or environment is read in `src/decide.rs`;
  what it needs is passed in.
- **(Rust) No C libraries.** Every dependency is Rust down to the system calls, so a static
  musl build should need nothing else (not tried yet). Programs are run by absolute path
  with an empty environment (`nft`, `journalctl`), never through `PATH`. Dependencies must be under a licence MIT can
  ship with; rustables (GPL) is why `nft` is run and not linked.

## Gotchas

- The stubs in `test/stub/` model only what desk-gate relies on. A new external call needs
  its stub taught about it first.
- The GPU-reset tests run the real watcher for a few seconds each, with
  `DESK_GATE_POLL_SECONDS=1`. Keep their sleeps comfortably above that.
- In bats, a bare `! cmd` never fails a test; use `run ! cmd`. shellcheck (SC2314) catches it.
- `record_gpu_reset` is exported into the journal reader's `setsid bash -c` subshell, so it may
  use only variables exported before that (`GPU_RESET_STATE`).
- **The repo is public**, and the GitHub copy is a mirror of a self-hosted Forgejo. Nothing in it
  may refer to private infrastructure: not in files, and not in commit messages either.
- (Rust) The `open` and `drain` sets hold one element, `tcp`, as a flag with a timeout; the
  rules test `meta l4proto` against them. `add element` alone does not renew a timeout, which
  is why every update flushes the set first, in the same transaction.
- (Rust) The rules that reset established connections must never match a reset
  (`tcp flags & rst != rst`): the reset one chain sends passes through the other, and rejecting
  it there would swallow it.
- (Rust) zbus is async and there is no runtime in the program: each call goes through
  `zbus::block_on` on the calling thread. Don't add tokio for it.
- (Rust) The release workflow runs `mise-tasks/lint` and `mise-tasks/test` by name, not
  `check`, so that a release of the bash script does not depend on the Rust toolchain.
