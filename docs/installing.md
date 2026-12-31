# Installing, in full

The [README](../README.md#install) has the short way: `install.sh`. This page has the rest.

## What install.sh does

It works out whether this system takes a `.deb`, an `.rpm` or an Arch package, downloads the
latest release's packages and their checksums, checks one against the other, and runs your
package manager with `sudo`, which asks before it installs. It starts nothing.

| | |
| --- | --- |
| `--no-app` | only desk-gate, without the tray app |
| `--version 0.2.0` | that release, and not the latest |
| `--download DIR` | only download and check the packages |
| `--yes` | don't let the package manager ask |

## The packages, by hand

There are two: `desk-gate`, for x86_64 and aarch64, and `desk-gate-tray`, the app, for x86_64
and systems at least as new as Debian 12. The app needs the first one, and brings in GTK and
WebKitGTK. From the [latest release](https://github.com/pjrobot/desk-gate/releases/latest),
download the files for your system and install them together:

```sh
sudo apt install ./desk-gate-linux-x86_64.deb ./desk-gate-tray-linux-x86_64.deb    # Debian, Ubuntu
sudo dnf install ./desk-gate-linux-x86_64.rpm ./desk-gate-tray-linux-x86_64.rpm    # Fedora
sudo zypper install --allow-unsigned-rpm ./desk-gate-*linux-x86_64.rpm             # openSUSE
sudo pacman -U ./desk-gate-linux-x86_64.pkg.tar.zst ./desk-gate-tray-linux-x86_64.pkg.tar.zst
```

`desk-gate` installs the program, two systemd units, shell completions and an example config, brings
in `nftables`, creates the `desk-gate` user, and writes `/etc/desk-gate/desk-gate.toml` if
there is none. It enables and starts nothing.

An upgrade restarts the daemon if it was running. Removing the package stops the daemon,
deletes its firewall table so that nobody stays gated, and leaves your config.

`desk-gate-tray` installs the app, its menu entry, and a login entry that starts it in the tray. After an upgrade, quit the app from its
tray menu and open it again to run the new version.

## Any other distribution: the tarball

It holds desk-gate without the app, which you can [build](tray-app.md#build-and-run). It needs
systemd with logind, and nftables.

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

This `install.sh` is another script than the one above. It copies the program to `/usr/local/bin`, and the units, completions and a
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

## The settings, and the config file

`desk-gate config` shows the settings and changes the clients, the ports and the main numbers
at once. So does the tray app. Whoever is at the desk may change them, and so may root.
`desk-gate help config` has the details.

They are all in `/etc/desk-gate/desk-gate.toml`. A change is written there, and your comments
and the rest of the file are left as they were. You can edit the file too: restart desk-gate
to have it read. For a config manager, `desk-gate config add` and `set` do nothing when it is
so already, so they can be run every time, and what others added is kept. The same goes for
`desk-gate config label`.

The `[labels]` section, for what you call your clients, comes last in the file: a setting typed
after its heading is taken for a label, and is an error.

The daemon runs as the `desk-gate` user and must be able to read the file: mode `0644`, or
group `desk-gate` and mode `0640`. A setting it doesn't know is an error that names the line,
so a misspelling is noticed.
[`desk-gate.toml.example`](../desk-gate.toml.example) has every setting with its default.

---

Still on 0.1, the bash script? See [moving from 0.1](upgrading-from-0.1.md).
