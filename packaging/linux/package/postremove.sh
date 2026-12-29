#!/bin/sh
# Run by the package manager after desk-gate's files are removed. The config
# and the daemon's user stay, except on a Debian purge, which removes the
# config as a purge is meant to.
set -e

if [ -d /run/systemd/system ]; then
    systemctl daemon-reload || true
fi
if [ "${1:-}" = purge ]; then
    rm -rf /etc/desk-gate
fi
exit 0
