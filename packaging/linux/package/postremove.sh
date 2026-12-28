#!/bin/sh
# Run by the package manager after desk-gate's files are removed. The config,
# the settings changed with `desk-gate config` and the daemon's user stay,
# except on a Debian purge, which removes both files as a purge is meant to.
set -e

if [ -d /run/systemd/system ]; then
    systemctl daemon-reload || true
fi
if [ "${1:-}" = purge ]; then
    rm -rf /etc/desk-gate /var/lib/desk-gate
fi
exit 0
