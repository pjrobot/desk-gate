#!/bin/sh
# Assemble what a release ships for one architecture: the directory an
# install is made from, and with --archive the tarball of it and its SHA-256.
# The release workflow, CI and `mise run install` all go through this, so
# what is tested is what is shipped.
#
# Usage: scripts/dist.sh [--archive] BINARY ARCH OUTDIR
#   BINARY  a built desk-gate (for a release: the static musl one)
#   ARCH    as `uname -m` prints it: x86_64, aarch64
#
# Makes OUTDIR/desk-gate-VERSION-linux-ARCH/ and, with --archive,
# OUTDIR/desk-gate-linux-ARCH.tar.gz and OUTDIR/desk-gate-linux-ARCH.tar.gz.sha256.
# The archive's name carries no version, so that
# releases/latest/download/desk-gate-linux-$(uname -m).tar.gz always works.
set -eu

archive=""
if [ "${1:-}" = "--archive" ]; then
    archive=yes
    shift
fi
[ $# -eq 3 ] || { echo "usage: $0 [--archive] BINARY ARCH OUTDIR" >&2; exit 2; }
binary="$1" arch="$2" out="$3"
[ -f "$binary" ] || { echo "$0: $binary: no such file (build it first)" >&2; exit 1; }
cd "$(dirname "$0")/.."

version="$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)"
[ -n "$version" ] || { echo "$0: no version in Cargo.toml" >&2; exit 1; }
name="desk-gate-$version-linux-$arch"
tree="$out/$name"

rm -rf "$tree"
install -d "$tree/systemd/ollama.service.d" "$tree/sysusers.d" "$tree/completions"
install -m 0755 "$binary" "$tree/desk-gate"
install -m 0755 packaging/linux/install.sh packaging/linux/uninstall.sh "$tree/"
install -m 0644 LICENSE README.md CHANGELOG.md desk-gate.toml.example "$tree/"
install -m 0644 packaging/linux/desk-gate.service packaging/linux/desk-gate-agent.service \
    "$tree/systemd/"
install -m 0644 packaging/linux/ollama.service.d/desk-gate.conf "$tree/systemd/ollama.service.d/"
install -m 0644 packaging/linux/sysusers.d/desk-gate.conf "$tree/sysusers.d/"
install -m 0644 packaging/completions/desk-gate.bash packaging/completions/_desk-gate \
    packaging/completions/desk-gate.fish "$tree/completions/"

if [ -n "$archive" ]; then
    tarball="desk-gate-linux-$arch.tar.gz"
    # The same bytes from the same commit: sorted, owned by root, and dated
    # by the commit (or by SOURCE_DATE_EPOCH).
    epoch="${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct 2>/dev/null || echo 0)}"
    tar -C "$out" --sort=name --owner=0 --group=0 --numeric-owner --mtime="@$epoch" \
        -cf - "$name" | gzip -n -9 >"$out/$tarball"
    (cd "$out" && sha256sum "$tarball" >"$tarball.sha256")
    echo "$out/$tarball"
else
    echo "$tree"
fi
