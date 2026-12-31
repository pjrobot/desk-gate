#!/bin/sh
# Build the tray app's .deb, .rpm and Arch packages around a program that
# `mise-tasks/dist-app` built. What goes where is packaging/linux/tray/nfpm.yaml.
# Needs nfpm (scripts/install-ci-tools.sh) and objdump.
#
# Usage: scripts/package-tray.sh PROGRAM ARCH OUTDIR
#   ARCH  as `uname -m` prints it: x86_64, aarch64
#
# Makes OUTDIR/desk-gate-tray-linux-ARCH.deb, .rpm and .pkg.tar.zst, with a
# SHA-256 file beside each. Like desk-gate's own, the names carry no version.
set -eu
[ $# -eq 3 ] || { echo "usage: $0 PROGRAM ARCH OUTDIR" >&2; exit 2; }
program="$(CDPATH='' cd -- "$(dirname -- "$1")" && pwd)/$(basename -- "$1")" arch="$2"
[ -f "$program" ] || { echo "$0: $1: no such file" >&2; exit 1; }
out="$(CDPATH='' cd -- "$3" && pwd)"
cd "$(dirname "$0")/.."
command -v nfpm >/dev/null || { echo "$0: nfpm is not installed" >&2; exit 1; }

case "$arch" in
    x86_64) pkg_arch=amd64 ;;
    aarch64) pkg_arch=arm64 ;;
    *) echo "$0: $arch: not an architecture this is packaged for" >&2; exit 1 ;;
esac
version_in() { sed -n 's/^version = "\(.*\)"$/\1/p' "$1" | head -n 1; }
version="$(version_in Cargo.toml)"
[ -n "$version" ] || { echo "$0: no version in Cargo.toml" >&2; exit 1; }
# The two are released together, under one version.
[ "$(version_in app/src-tauri/Cargo.toml)" = "$version" ] || {
    echo "$0: app/src-tauri/Cargo.toml and Cargo.toml have different versions" >&2
    exit 1
}
glibc="$(objdump -T "$program" | sed -n 's/.*(\{0,1\}GLIBC_\([0-9.]*\).*/\1/p' | sort -Vu | tail -n 1)"
[ -n "$glibc" ] || { echo "$0: $program: can't tell which glibc it needs" >&2; exit 1; }

stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
mkdir "$stage/icons"
cp "$program" "$stage/desk-gate-tray"
cp packaging/linux/tray/desk-gate-tray.desktop packaging/linux/tray/autostart.desktop LICENSE "$stage/"
for icon in 32x32 128x128 128x128@2x icon; do
    cp "app/src-tauri/icons/$icon.png" "$stage/icons/"
done
config="$PWD/packaging/linux/tray/nfpm.yaml"

SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct 2>/dev/null || echo 0)}"
export SOURCE_DATE_EPOCH
find "$stage" -exec touch -h -d "@$SOURCE_DATE_EPOCH" {} +

# A release candidate sorts before its release: see scripts/package.sh.
case "$version" in
    *-*) tilde="${version%%-*}~${version#*-}" arch_version="${version%%-*}${version#*-}" ;;
    *) tilde="$version" arch_version="$version" ;;
esac

for format in deb:deb rpm:rpm archlinux:pkg.tar.zst; do
    packager="${format%%:*}"
    pkg_version="$tilde"
    [ "$packager" != archlinux ] || pkg_version="$arch_version"
    file="desk-gate-tray-linux-$arch.${format#*:}"
    (cd "$stage" && PKG_VERSION="$pkg_version" PKG_ARCH="$pkg_arch" PKG_GLIBC="$glibc" \
        nfpm package --config "$config" --packager "$packager" --target "$out/$file" >/dev/null)
    (cd "$out" && sha256sum "$file" >"$file.sha256")
    echo "$out/$file"
done
