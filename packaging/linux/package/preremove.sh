#!/bin/sh
# Run by the package manager before desk-gate's files are removed. On an
# upgrade it does nothing: the install script restarts the daemon afterwards.
# On a removal it stops the daemon and takes desk-gate's table out of the
# firewall, so nobody is left gated by a program that is no longer there.
set -e

# dpkg says "upgrade", rpm passes the number of versions that will remain
# (1 on an upgrade). pacman runs this on a removal only.
case "${1:-}" in
    upgrade | failed-upgrade | deconfigure | 1) exit 0 ;;
esac

if [ -d /run/systemd/system ]; then
    systemctl disable --now desk-gate.service >/dev/null 2>&1 || true
    systemctl --global disable desk-gate-agent.service >/dev/null 2>&1 || true
fi
if command -v nft >/dev/null 2>&1; then
    nft delete table inet desk_gate 2>/dev/null || true
fi
exit 0
