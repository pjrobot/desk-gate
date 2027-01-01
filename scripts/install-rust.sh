#!/bin/sh
# Install rustup into DIR (DIR/rustup, DIR/cargo) at a pinned, checksummed
# version, and with it the toolchain rust-toolchain.toml names, the two
# musl targets the release binaries are built for, and the Windows target that
# mise-tasks/lint-windows checks. Shared by the
# Forgejo workflow and the GitHub mirror's. The caller puts DIR/cargo/bin on
# PATH and exports RUSTUP_HOME and CARGO_HOME for the steps that follow.
# Renovate bumps the pin through renovate.json.
#
# Usage: scripts/install-rust.sh DIR

set -eu
dir="${1:?usage: $0 DIR}"
cd "$(dirname "$0")/.."

# renovate: datasource=github-tags depName=rust-lang/rustup
RUSTUP_VERSION="1.29.4"

channel="$(sed -n 's/^channel = "\(.*\)"$/\1/p' rust-toolchain.toml)"
[ -n "$channel" ] || { echo "no channel in rust-toolchain.toml" >&2; exit 1; }

export RUSTUP_HOME="$dir/rustup" CARGO_HOME="$dir/cargo"
mkdir -p "$dir"
tmp="$(mktemp -d)"
base="https://static.rust-lang.org/rustup/archive/${RUSTUP_VERSION}/x86_64-unknown-linux-gnu"
curl -fsSL --retry 3 --retry-max-time 120 -o "$tmp/rustup-init" "$base/rustup-init"
curl -fsSL --retry 3 --retry-max-time 120 -o "$tmp/rustup-init.sha256" "$base/rustup-init.sha256"
# The checksum file names the binary as ./rustup-init.
(cd "$tmp" && sha256sum -c rustup-init.sha256)
chmod +x "$tmp/rustup-init"
"$tmp/rustup-init" -y --no-modify-path --profile minimal --default-toolchain "$channel" \
    --component clippy --component rustfmt \
    --target x86_64-unknown-linux-musl --target aarch64-unknown-linux-musl \
    --target x86_64-pc-windows-msvc

"$CARGO_HOME/bin/cargo" --version
"$CARGO_HOME/bin/cargo" clippy --version
"$CARGO_HOME/bin/cargo" fmt --version
