#!/bin/sh
# Install the pinned shellcheck, trufflehog, cargo-deny and nfpm into DIR
# (DIR/bin goes on PATH).
# Shared by the Forgejo workflow and the GitHub mirror's, so both test against
# the same versions. Renovate bumps the pins through renovate.json.
#
# Usage: scripts/install-ci-tools.sh DIR

set -eu
dir="${1:?usage: $0 DIR}"

# renovate: datasource=github-releases depName=koalaman/shellcheck
SHELLCHECK_VERSION="v0.12.0"
# renovate: datasource=github-releases depName=trufflesecurity/trufflehog
TRUFFLEHOG_VERSION="v3.100.2"
# renovate: datasource=github-releases depName=EmbarkStudios/cargo-deny
CARGO_DENY_VERSION="0.22.3"
# renovate: datasource=github-releases depName=goreleaser/nfpm
NFPM_VERSION="v2.49.2"

# ShellCheck ships only as .tar.xz, and a slim runner image may lack xz.
if ! command -v xz >/dev/null; then
    sudo=""
    [ "$(id -u)" = 0 ] || sudo=sudo
    $sudo apt-get update -qq && $sudo apt-get install -y -qq xz-utils
fi

tmp="$(mktemp -d)"
mkdir -p "$dir/bin"
curl -fsSL --retry 3 \
    "https://github.com/koalaman/shellcheck/releases/download/${SHELLCHECK_VERSION}/shellcheck-${SHELLCHECK_VERSION}.linux.x86_64.tar.xz" |
    tar -xJ -C "$tmp"
install -m 0755 "$tmp/shellcheck-${SHELLCHECK_VERSION}/shellcheck" "$dir/bin/shellcheck"
curl -fsSL --retry 3 \
    "https://github.com/trufflesecurity/trufflehog/releases/download/${TRUFFLEHOG_VERSION}/trufflehog_${TRUFFLEHOG_VERSION#v}_linux_amd64.tar.gz" |
    tar -xz -C "$dir/bin" trufflehog
# cargo-deny publishes a checksum beside each archive: the bare digest.
deny="cargo-deny-${CARGO_DENY_VERSION}-x86_64-unknown-linux-musl"
deny_url="https://github.com/EmbarkStudios/cargo-deny/releases/download/${CARGO_DENY_VERSION}/${deny}.tar.gz"
curl -fsSL --retry 3 --retry-max-time 120 -o "$tmp/$deny.tar.gz" "$deny_url"
curl -fsSL --retry 3 --retry-max-time 120 -o "$tmp/$deny.tar.gz.sha256" "$deny_url.sha256"
echo "$(cat "$tmp/$deny.tar.gz.sha256")  $tmp/$deny.tar.gz" | sha256sum -c -
tar -xzf "$tmp/$deny.tar.gz" -C "$tmp"
install -m 0755 "$tmp/$deny/cargo-deny" "$dir/bin/cargo-deny"
# nfpm publishes one checksums.txt for all its archives.
nfpm="nfpm_${NFPM_VERSION#v}_Linux_x86_64.tar.gz"
nfpm_url="https://github.com/goreleaser/nfpm/releases/download/${NFPM_VERSION}"
curl -fsSL --retry 3 --retry-max-time 120 -o "$tmp/$nfpm" "$nfpm_url/$nfpm"
curl -fsSL --retry 3 --retry-max-time 120 -o "$tmp/nfpm-checksums.txt" "$nfpm_url/checksums.txt"
(cd "$tmp" && grep " $nfpm\$" nfpm-checksums.txt | sha256sum -c -)
tar -xzf "$tmp/$nfpm" -C "$dir/bin" nfpm

"$dir/bin/shellcheck" --version
"$dir/bin/trufflehog" --version
"$dir/bin/cargo-deny" --version
"$dir/bin/nfpm" --version
