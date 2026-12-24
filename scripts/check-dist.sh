#!/bin/sh
# Check what `mise run dist` made, as someone downloading it would use it:
# each tarball's checksum, that the program inside is a static binary for the
# architecture its name says, and, for this machine's architecture, that it
# runs, reports the version in Cargo.toml, and installs into and uninstalls
# from a scratch DESTDIR.
#
# Usage: scripts/check-dist.sh [DIR]     (default: target/dist)
set -eu
cd "$(dirname "$0")/.."
dist="$(CDPATH='' cd -- "${1:-target/dist}" && pwd)"
version="$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

fail() {
    echo "check-dist: $*" >&2
    exit 1
}

checked=0
for tarball in "$dist"/desk-gate-linux-*.tar.gz; do
    [ -f "$tarball" ] || fail "no tarballs in $dist"
    arch="${tarball##*/desk-gate-linux-}"
    arch="${arch%.tar.gz}"
    (cd "$dist" && sha256sum -c "${tarball##*/}.sha256")

    mkdir "$tmp/$arch"
    tar -xzf "$tarball" -C "$tmp/$arch"
    tree="$tmp/$arch/desk-gate-$version-linux-$arch"
    [ -x "$tree/desk-gate" ] || fail "$tarball: no desk-gate-$version-linux-$arch/desk-gate in it"

    # e_machine, bytes 18 and 19 of the ELF header.
    machine="$(od -An -tx1 -j18 -N2 "$tree/desk-gate" | tr -d ' \n')"
    case "$arch:$machine" in
        x86_64:3e00 | aarch64:b700) ;;
        *) fail "$tarball: the program is not an $arch one (e_machine $machine)" ;;
    esac
    # A static binary asks for no dynamic loader.
    if grep -a -q -e '/ld-musl-' -e '/ld-linux' "$tree/desk-gate"; then
        fail "$tarball: the program names a dynamic loader, so it is not static"
    fi

    if [ "$arch" = "$(uname -m)" ]; then
        said="$("$tree/desk-gate" --version)"
        [ "$said" = "desk-gate $version" ] || fail "$tarball: --version says '$said', not $version"
        DESTDIR="$tmp/root-$arch" "$tree/install.sh" >/dev/null
        [ "$("$tmp/root-$arch/usr/local/bin/desk-gate" --version)" = "$said" ] ||
            fail "$tarball: the installed program does not run"
        DESTDIR="$tmp/root-$arch" "$tree/uninstall.sh" >/dev/null
        [ ! -e "$tmp/root-$arch/usr/local/bin/desk-gate" ] ||
            fail "$tarball: uninstall.sh left the program behind"
        echo "$arch: static, runs as $said, installs and uninstalls"
    else
        echo "$arch: static (not run: this machine is $(uname -m))"
    fi
    checked=$((checked + 1))
done
echo "check-dist: $checked tarball(s) ok"
