#!/bin/sh
# Build the .deb, .rpm and Arch packages for one architecture from the tree a
# release tarball holds (scripts/dist.sh), so a package and the tarball carry
# the same program, units and completions. What goes where is
# packaging/linux/nfpm.yaml. Needs nfpm (scripts/install-ci-tools.sh).
#
# Usage: scripts/package.sh TREE ARCH OUTDIR
#   TREE  a directory scripts/dist.sh made
#   ARCH  as `uname -m` prints it: x86_64, aarch64
#
# Makes OUTDIR/desk-gate-linux-ARCH.deb, .rpm and .pkg.tar.zst, with a
# SHA-256 file beside each. Like the tarball, the names carry no version, so
# releases/latest/download/desk-gate-linux-$(uname -m).deb always works.
set -eu
[ $# -eq 3 ] || { echo "usage: $0 TREE ARCH OUTDIR" >&2; exit 2; }
tree="$(CDPATH='' cd -- "$1" && pwd)" arch="$2"
out="$(CDPATH='' cd -- "$3" && pwd)"
cd "$(dirname "$0")/.."
command -v nfpm >/dev/null || { echo "$0: nfpm is not installed" >&2; exit 1; }

case "$arch" in
    x86_64) pkg_arch=amd64 ;;
    aarch64) pkg_arch=arm64 ;;
    *) echo "$0: $arch: not an architecture this is packaged for" >&2; exit 1 ;;
esac
version="$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)"
[ -n "$version" ] || { echo "$0: no version in Cargo.toml" >&2; exit 1; }

# A copy of the tree with the units naming /usr/bin, where a package puts the
# program. The tree itself keeps /usr/local/bin for install.sh.
stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
cp -R "$tree/." "$stage/"
cp -R packaging/linux/package "$stage/package"
config="$PWD/packaging/linux/nfpm.yaml"
# The one other line: it gives the daemon its config's directory.
prepare="ExecStartPre=+/usr/bin/install -d -g desk-gate -m 0775 /etc/desk-gate"
for unit in desk-gate.service desk-gate-agent.service; do
    sed "s|/usr/local/bin/desk-gate |/usr/bin/desk-gate |" "$tree/systemd/$unit" \
        >"$stage/systemd/$unit"
    if grep '^Exec' "$stage/systemd/$unit" | grep -v -x -F "$prepare" | grep -q -v '=/usr/bin/desk-gate '; then
        echo "$0: $unit starts something other than /usr/bin/desk-gate after rewriting" >&2
        exit 1
    fi
done

# The same bytes from the same commit, as for the tarball.
SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct 2>/dev/null || echo 0)}"
export SOURCE_DATE_EPOCH
find "$stage" -exec touch -h -d "@$SOURCE_DATE_EPOCH" {} +

# 0.2.0-rc.1 is older than 0.2.0, and each format says so its own way: dpkg
# and rpm with a tilde, pacman (which allows no hyphen) by a letter straight
# after the number.
case "$version" in
    *-*) tilde="${version%%-*}~${version#*-}" arch_version="${version%%-*}${version#*-}" ;;
    *) tilde="$version" arch_version="$version" ;;
esac

for format in deb:deb rpm:rpm archlinux:pkg.tar.zst; do
    packager="${format%%:*}"
    pkg_version="$tilde"
    [ "$packager" != archlinux ] || pkg_version="$arch_version"
    file="desk-gate-linux-$arch.${format#*:}"
    (cd "$stage" && PKG_VERSION="$pkg_version" PKG_ARCH="$pkg_arch" \
        nfpm package --config "$config" --packager "$packager" --target "$out/$file" >/dev/null)
    (cd "$out" && sha256sum "$file" >"$file.sha256")
    echo "$out/$file"
done
