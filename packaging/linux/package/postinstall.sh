#!/bin/sh
# Run by the package manager after desk-gate's files are in place, on a first
# install and on every upgrade.
#
# It creates the daemon's user, writes a config if there is none, and restarts
# the daemon if it was already running, so an upgrade takes effect. It enables
# and starts nothing: on a first install it prints the commands that do.
set -e

config=/etc/desk-gate/desk-gate.toml
fresh=""

if command -v systemd-sysusers >/dev/null 2>&1; then
    systemd-sysusers /usr/lib/sysusers.d/desk-gate.conf || true
fi

if [ ! -e "$config" ]; then
    install -d -m 0755 /etc/desk-gate
    install -m 0644 /usr/share/desk-gate/desk-gate.toml.example "$config"
    fresh=yes
fi

# Only where systemd is running: not in a container or an image being built.
if [ -d /run/systemd/system ]; then
    systemctl daemon-reload || true
    systemctl try-restart desk-gate.service || true
fi

# The tarball's install.sh puts its units in /etc/systemd, where they win
# over this package's.
for unit in /etc/systemd/system/desk-gate.service /etc/systemd/user/desk-gate-agent.service; do
    if [ -e "$unit" ]; then
        echo "desk-gate: $unit is from an earlier install and overrides this package's unit."
        echo "desk-gate: remove that install (its uninstall.sh), then: systemctl daemon-reload"
    fi
done

if [ -n "$fresh" ]; then
    cat <<NEXT

desk-gate is installed, and nothing is started yet. Next:

  sudoedit $config        # who to gate: sources, users, ports
  sudo systemctl enable --now desk-gate
  systemctl --user enable --now desk-gate-agent   # as yourself, in your graphical session
  desk-gate status
NEXT
fi
exit 0
