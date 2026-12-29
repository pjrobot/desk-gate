#!/bin/sh
# Check the packages `mise run dist` made the way someone installing them
# would meet them: each one's checksum, then, for this machine's architecture,
# a real install and removal with the distribution's own package manager in a
# throwaway container of Debian, Fedora and Arch.
#
# In each container: a config that is already there is left alone and is not
# in the package's way; the program runs and reports the version in
# Cargo.toml; the units start /usr/bin/desk-gate; the daemon's user exists;
# and after removal the program is gone and the config is still there.
#
# If the tray app's packages are there too (`mise run dist-app`), they are
# installed beside desk-gate's by install.sh, as a person would, with this
# directory standing in for the releases page: every library the app links to
# must come with them, it must report the same version, and its menu entry must
# start it.
#
# The images are the distributions' current ones on purpose, not pinned: the
# question is whether the package installs on what people run today.
#
# Usage: scripts/check-packages.sh [DIR]     (default: target/dist)
#   CONTAINER  the container program (default: podman if there, else docker)
set -eu
cd "$(dirname "$0")/.."
dist="$(CDPATH='' cd -- "${1:-target/dist}" && pwd)"
version="$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)"
arch="$(uname -m)"

fail() {
    echo "check-packages: $*" >&2
    exit 1
}

checked=0
for package in "$dist"/desk-gate-linux-*.deb "$dist"/desk-gate-linux-*.rpm \
    "$dist"/desk-gate-linux-*.pkg.tar.zst "$dist"/desk-gate-tray-linux-*; do
    case "$package" in *"/desk-gate-tray-linux-*" | *.sha256) continue ;; esac
    [ -f "$package" ] || fail "no packages in $dist"
    (cd "$dist" && sha256sum -c "${package##*/}.sha256")
    checked=$((checked + 1))
done

container="${CONTAINER:-}"
if [ -z "$container" ]; then
    if command -v podman >/dev/null 2>&1; then
        container=podman
    elif command -v docker >/dev/null 2>&1; then
        container=docker
    else
        fail "neither podman nor docker is installed, so nothing can be installed anywhere"
    fi
fi

# Run inside each container, after the package manager's own commands are
# defined as install_package, remove_package and (Debian only) purge_package.
# shellcheck disable=SC2016 # expanded by the container's shell, not this one
inside='
set -eu
fail() { echo "  FAILED: $*" >&2; exit 1; }

mkdir -p /etc/desk-gate
echo "# mine" > /etc/desk-gate/desk-gate.toml
install_package
[ "$(cat /etc/desk-gate/desk-gate.toml)" = "# mine" ] || fail "the install changed a config that was already there"
said="$(/usr/bin/desk-gate --version)"
[ "$said" = "desk-gate $VERSION" ] || fail "--version says \"$said\", not $VERSION"
for unit in /usr/lib/systemd/system/desk-gate.service /usr/lib/systemd/user/desk-gate-agent.service; do
    [ -f "$unit" ] || fail "$unit is missing"
    if grep "^Exec" "$unit" | grep -v -x -F "ExecStartPre=+/usr/bin/install -d -g desk-gate -m 0775 /etc/desk-gate" |
        grep -q -v "=/usr/bin/desk-gate "; then
        fail "$unit starts something other than /usr/bin/desk-gate"
    fi
done
getent passwd desk-gate >/dev/null || fail "the desk-gate user was not created"
command -v nft >/dev/null || fail "nftables did not come with the package"
[ -f /usr/share/desk-gate/desk-gate.toml.example ] || fail "the example config is missing"

remove_package
[ ! -e /usr/bin/desk-gate ] || fail "removal left the program behind"
[ "$(cat /etc/desk-gate/desk-gate.toml)" = "# mine" ] || fail "removal touched the config"

# With no config there, an install writes one from the example.
rm -r /etc/desk-gate
install_package
# (Compared in the shell: a minimal image has neither cmp nor diff.)
[ "$(cat /etc/desk-gate/desk-gate.toml)" = "$(cat /usr/share/desk-gate/desk-gate.toml.example)" ] ||
    fail "a first install did not write the example as the config"
if command -v purge_package >/dev/null 2>&1; then
    purge_package
    [ ! -e /etc/desk-gate ] || fail "a purge left the config behind"
fi
'

# The same for the tray app, with prepare and remove_app.
# shellcheck disable=SC2016
inside_app='
set -eu
fail() { echo "  FAILED: $*" >&2; exit 1; }
prepare
DESK_GATE_RELEASES=file:///releases sh /install.sh --yes
said="$(/usr/bin/desk-gate-tray --version)" || fail "the app does not start: $(ldd /usr/bin/desk-gate-tray | grep "not found")"
[ "$said" = "desk-gate-tray $VERSION" ] || fail "--version says \"$said\", not $VERSION"
entry=/usr/share/applications/desk-gate-tray.desktop
grep -q "^Exec=/usr/bin/desk-gate-tray$" "$entry" || fail "$entry does not start the app"
grep -q "^Exec=/usr/bin/desk-gate-tray --hidden$" /etc/xdg/autostart/desk-gate-tray.desktop || fail "it does not start at login"
for size in 32 128 256 512; do
    [ -s "/usr/share/icons/hicolor/${size}x$size/apps/desk-gate-tray.png" ] || fail "the $size pixel icon is missing"
done
remove_app
[ ! -e /usr/bin/desk-gate-tray ] && [ ! -e "$entry" ] || fail "removal left the app behind"
[ -x /usr/bin/desk-gate ] || fail "removing the app removed desk-gate"
'

try() {
    name="$1" image="$2" file="$3" commands="$4"
    [ -f "$dist/$file" ] || fail "$dist/$file is missing"
    echo "$name ($image):"
    "$container" run --rm -e "VERSION=$version" -v "$dist:/dist:ro" "$image" \
        sh -c "$commands $inside" >"$dist/check-$name.log" 2>&1 || {
        tail -n 40 "$dist/check-$name.log" >&2
        fail "$name: see above"
    }
    rm -f "$dist/check-$name.log"
    echo "  installs over an existing config, runs as desk-gate $version, removes cleanly"
}

try debian docker.io/library/debian:stable-slim "desk-gate-linux-$arch.deb" "
install_package() { apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends /dist/desk-gate-linux-$arch.deb; }
remove_package() { apt-get remove -y -qq desk-gate; }
purge_package() { apt-get purge -y -qq desk-gate; }
"
try fedora registry.fedoraproject.org/fedora:latest "desk-gate-linux-$arch.rpm" "
install_package() { dnf install -y -q /dist/desk-gate-linux-$arch.rpm; }
remove_package() { dnf remove -y -q desk-gate; }
"
try arch docker.io/library/archlinux:latest "desk-gate-linux-$arch.pkg.tar.zst" "
install_package() { pacman -Sy --noconfirm >/dev/null && pacman -U --noconfirm /dist/desk-gate-linux-$arch.pkg.tar.zst; }
remove_package() { pacman -R --noconfirm desk-gate; }
"

if [ -f "$dist/desk-gate-tray-linux-$arch.deb" ]; then
    try_app() {
        name="$1-app" image="$2" commands="$3"
        echo "$name ($image):"
        "$container" run --rm -e "VERSION=$version" -v "$dist:/releases/latest/download:ro" \
            -v "$PWD/install.sh:/install.sh:ro" "$image" sh -c "$commands $inside_app" >"$dist/check-$name.log" 2>&1 || {
            tail -n 40 "$dist/check-$name.log" >&2
            fail "$name: see above"
        }
        rm -f "$dist/check-$name.log"
        echo "  install.sh installs it beside desk-gate, it runs as $version, removes cleanly"
    }
    try_app debian docker.io/library/debian:stable-slim "
prepare() { apt-get update -qq && apt-get install -y -qq --no-install-recommends curl ca-certificates; }
remove_app() { apt-get remove -y -qq desk-gate-tray; }
"
    try_app fedora registry.fedoraproject.org/fedora:latest "
prepare() { :; }
remove_app() { dnf remove -y -q desk-gate-tray; }
"
    try_app arch docker.io/library/archlinux:latest "
prepare() { pacman -Sy --noconfirm >/dev/null; }
remove_app() { pacman -R --noconfirm desk-gate-tray; }
"
    try_app opensuse registry.opensuse.org/opensuse/tumbleweed:latest "
prepare() { zypper -q -n refresh; }
remove_app() { zypper -n remove desk-gate-tray; }
"
fi
echo "check-packages: $checked package(s) have their checksum; $arch installed on each distribution above"
