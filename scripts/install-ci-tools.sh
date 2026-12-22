#!/bin/sh
# Install the pinned shellcheck, bats and trufflehog into DIR (DIR/bin goes on PATH).
# Shared by the Forgejo workflow and the GitHub mirror's, so both test against
# the same versions. Renovate bumps the pins through renovate.json.
#
# Usage: scripts/install-ci-tools.sh DIR

set -eu
dir="${1:?usage: $0 DIR}"

# renovate: datasource=github-releases depName=koalaman/shellcheck
SHELLCHECK_VERSION="v0.12.0"
# renovate: datasource=github-releases depName=bats-core/bats-core
BATS_VERSION="v1.14.0"
# renovate: datasource=github-releases depName=trufflesecurity/trufflehog
TRUFFLEHOG_VERSION="v3.100.2"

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
    "https://github.com/bats-core/bats-core/archive/refs/tags/${BATS_VERSION}.tar.gz" |
    tar -xz -C "$tmp"
"$tmp/bats-core-${BATS_VERSION#v}/install.sh" "$dir"
curl -fsSL --retry 3 \
    "https://github.com/trufflesecurity/trufflehog/releases/download/${TRUFFLEHOG_VERSION}/trufflehog_${TRUFFLEHOG_VERSION#v}_linux_amd64.tar.gz" |
    tar -xz -C "$dir/bin" trufflehog

"$dir/bin/shellcheck" --version
"$dir/bin/bats" --version
"$dir/bin/trufflehog" --version
