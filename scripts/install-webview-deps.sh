#!/bin/sh
# Install what the tray app's shell compiles and links against on Debian or
# Ubuntu: WebKitGTK, the tray's indicator library, and a C toolchain. LLVM is for
# llvm-rc, which compiles the app's Windows resources in lint-windows. Shared by
# the Forgejo workflow and the GitHub mirror's, which both run it in the
# container their `app` job pins. The packages come from that image's own
# distribution, so the image's tag is what pins their versions.
#
# Usage: scripts/install-webview-deps.sh

set -eu

sudo=""
[ "$(id -u)" = 0 ] || sudo=sudo
export DEBIAN_FRONTEND=noninteractive
$sudo apt-get update -qq
$sudo apt-get install -y -qq --no-install-recommends \
    build-essential ca-certificates curl llvm pkg-config \
    libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev

pkg-config --modversion webkit2gtk-4.1 ayatana-appindicator3-0.1
