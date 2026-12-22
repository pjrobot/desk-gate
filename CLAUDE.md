# desk-gate

One bash script, `desk-gate`, plus a systemd unit: an nftables gate that keeps automated
clients off a desktop's GPU services while someone is using it. This file is for anyone
(person or agent) changing it.

## Commands

```sh
mise run lint    # shellcheck
mise run test    # bats test/
mise run check   # both
mise run install # script, unit and (if absent) config; PREFIX, DESTDIR
```

The tasks are plain POSIX `sh` scripts in `mise-tasks/`. CI runs them directly, and so can
anyone without mise (`mise-tasks/check`).

Locally you need shellcheck and bats on `PATH`. CI installs pinned versions of both, plus
TruffleHog, with `scripts/install-ci-tools.sh`. The Forgejo workflow (`.forgejo/`) and the GitHub
mirror's (`.github/`) both run it, and their steps must stay the same. Only the checkout action
differs: each forge has its own (`data.forgejo.org/actions/checkout`, `actions/checkout`),
versioned separately.

## Releasing

1. Set `VERSION` in `desk-gate`, and turn `(unreleased)` in `CHANGELOG.md` into the date.
2. Merge, then tag the merge commit `v<version>` on Forgejo and push the tag.
3. The push mirror carries the tag to GitHub, where `.github/workflows/release.yml` checks that
   the tag matches `desk-gate --version`, runs `mise-tasks/check`, and publishes the script with
   its `desk-gate.sha256`. That is what the README's install steps download.
4. Add a new `## <next> (unreleased)` section to the changelog.

## Invariants

- **Fail closed.** Anything desk-gate can't read (memory, the state file) blocks. Allows
  expire unless renewed (`DESK_GATE_OPEN_TTL`); `load` recreates the table blocked; the
  watcher's trap and the unit's `ExecStopPost` both close the gate.
- **The watcher never runs as root.** As root it would find no graphical session and allow
  for good. `watch` refuses, and a test checks it.
- **The memory floor and the GPU-reset cooldown come before overrides** in `decide()`. An
  `allow` must never get past them.
- **The state file's format is an interface**: `<allowed|blocked> <since> <reason>`, with the
  reasons the README lists. Other tools parse it. Changing a reason string or the field order
  is a breaking change: say so in the changelog. `test/cli.bats` pins the format.
- **Only new connections are refused at once.** Established ones are reset after the drain
  delay, never immediately, so in-flight calls can finish.
- **The table is desk-gate's own** (`inet desk_gate`, priority `filter - 5`). Never touch the
  distro firewall's tables.
- **The script can be sourced** (the tests do): everything above the final `case` defines
  functions and settings and runs nothing with side effects.
- **The README's requirements table is part of the product.** Don't claim a desktop,
  compositor or GPU that hasn't actually been run.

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
