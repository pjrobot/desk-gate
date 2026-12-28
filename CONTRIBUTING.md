# Contributing

Bug reports, compatibility reports and pull requests are welcome.

## Reporting

- **A bug:** open an issue with the bug form. `desk-gate status`, the daemon's journal
  (`journalctl -u desk-gate -e`) and `desk-gate probe` usually say most of it.
- **A desktop, distribution or compositor nobody has tried:** run `desk-gate probe 5` and
  open a compatibility report with what it printed, whether it worked or not. That is how a
  line gets into [what desk-gate has been run on](docs/compatibility.md).
- **A security problem:** not in an issue. See [SECURITY.md](SECURITY.md).

## Changing the code

You need rustup and shellcheck. `rust-toolchain.toml` pins the toolchain, and rustup fetches
it on first use.

```sh
mise run check        # lint and tests; or mise-tasks/check without mise
mise run test-netns   # the daemon against real nftables, in an unprivileged namespace
mise run test-vm ubuntu  # a package on a real desktop, in a virtual machine (needs KVM and QEMU)
```

The tests need no root and change nothing on the machine. Run `test-netns` after a change
to the ruleset, the daemon loop or the firewall code. [`CLAUDE.md`](CLAUDE.md) has the
layout, the invariants a change must keep, and the tray app's and Windows's own tasks.

A change is easier to take when:

- it does one thing, and says why in the commit message;
- it comes with a test that fails without it;
- it adds an entry to the Unreleased section of [`CHANGELOG.md`](CHANGELOG.md) if someone
  using desk-gate would notice it;
- it claims nothing that was not run. The README and `docs/compatibility.md` list only
  desktops, distributions and architectures desk-gate has really run on.

Some things are interfaces, and changing them breaks other people's tools: the state
file's format and reasons, what `status` prints, the socket protocol, and the name of
`desk-gate.service`. Say so in the pull request if a change touches one.

## Pull requests

This repository is a mirror: the maintainer's copy lives elsewhere and is pushed here. A
pull request is reviewed here, and an accepted one arrives on `main` as your commits, with
you as the author, and not through the merge button. The pull request is then closed
with a link to them.

CI runs on every pull request: lint, tests, the dependency and licence check, the static
build, the packages installed in Debian, Fedora and Arch containers, and the Windows tests
and installer on a Windows runner.

## Licence

desk-gate is [MIT](LICENSE). A contribution is offered under the same licence.
