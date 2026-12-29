#!/bin/sh
# Build desk-gate's Windows installer (an MSI) around the desk-gate.exe and
# desk-gate-tray.exe built on Windows. nfpm writes the MSI itself, so this runs on Linux, with the
# same pinned nfpm that makes the Linux packages
# (scripts/install-ci-tools.sh). What goes where is
# packaging/windows/nfpm.yaml.
#
# Usage: scripts/package-msi.sh EXE TRAY_EXE OUTDIR
#
# Makes OUTDIR/desk-gate-windows-x86_64.msi and its SHA-256 beside it. Like
# the other release files, the name carries no version.
set -eu
[ $# -eq 3 ] || { echo "usage: $0 EXE TRAY_EXE OUTDIR" >&2; exit 2; }
exe="$(CDPATH='' cd -- "$(dirname -- "$1")" && pwd)/$(basename -- "$1")"
tray="$(CDPATH='' cd -- "$(dirname -- "$2")" && pwd)/$(basename -- "$2")"
for file in "$exe" "$tray"; do
    [ -f "$file" ] || { echo "$0: $file: no such file" >&2; exit 1; }
done
out="$(CDPATH='' cd -- "$3" && pwd)"
cd "$(dirname "$0")/.."
command -v nfpm >/dev/null || { echo "$0: nfpm is not installed" >&2; exit 1; }

version="$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)"
[ -n "$version" ] || { echo "$0: no version in Cargo.toml" >&2; exit 1; }

stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
install -m 0644 "$exe" "$stage/desk-gate.exe"
install -m 0644 "$tray" "$stage/desk-gate-tray.exe"
install -m 0644 LICENSE "$stage/LICENSE.txt"
install -m 0644 packaging/windows/desk-gate.toml.example "$stage/"
mkdir "$stage/package"
# Windows runs the scripts, and wants its own line endings whatever the
# checkout has.
for script in packaging/windows/package/*.cmd; do
    sed 's/\r$//; s/$/\r/' "$script" >"$stage/package/$(basename "$script")"
done
config="$PWD/packaging/windows/nfpm.yaml"

file="desk-gate-windows-x86_64.msi"
(cd "$stage" && PKG_VERSION="$version" PKG_MSI_VERSION="${version%%-*}" \
    nfpm package --config "$config" --packager msi --target "$out/$file" >/dev/null)
(cd "$out" && sha256sum "$file" >"$file.sha256")
echo "$out/$file"
