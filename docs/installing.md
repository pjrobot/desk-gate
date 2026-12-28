# Installing, in full

The [README](../README.md#install) has the short way: a package. This page has the rest.

## What a package does

It installs the program, two systemd units, shell completions and an example config, brings
in `nftables`, creates the `desk-gate` user, and writes `/etc/desk-gate/desk-gate.toml` if
there is none. It enables and starts nothing.

An upgrade restarts the daemon if it was running. Removing the package stops the daemon,
deletes its firewall table so that nobody stays gated, and leaves your config.

## Any other distribution: the tarball

It needs systemd with logind, and nftables.

```sh
arch=$(uname -m)   # x86_64 or aarch64
curl -fsSLO "https://github.com/pjrobot/desk-gate/releases/latest/download/desk-gate-linux-$arch.tar.gz"
curl -fsSLO "https://github.com/pjrobot/desk-gate/releases/latest/download/desk-gate-linux-$arch.tar.gz.sha256"
sha256sum -c "desk-gate-linux-$arch.tar.gz.sha256"
tar -xzf "desk-gate-linux-$arch.tar.gz"
cd desk-gate-*-linux-"$arch"
less install.sh    # it is short: read what it will do
sudo ./install.sh
```

`install.sh` copies the program to `/usr/local/bin`, and the units, completions and a
commented config (if there is none) into place. It starts and enables nothing, and prints
the steps to run next. `sudo ./uninstall.sh` from the same directory removes it again.

Remove a tarball install before installing a package: its units in `/etc/systemd` would
override the package's.

## Checking a download

The packages are not signed with a distribution key. Each file has a SHA-256 beside it, and
the GitHub CLI can check that it was built by this repository's release workflow:

```sh
gh attestation verify "desk-gate-linux-$arch.deb" --repo pjrobot/desk-gate
```

## The config file

The daemon runs as the `desk-gate` user and must be able to read
`/etc/desk-gate/desk-gate.toml`: mode `0644`, or group `desk-gate` and mode `0640`. A setting
it doesn't know is an error that names the line, so a misspelling is noticed.
[`desk-gate.toml.example`](../desk-gate.toml.example) has every setting with its default.

---

Still on 0.1, the bash script? See [moving from 0.1](upgrading-from-0.1.md).
