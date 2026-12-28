#!/bin/sh
# Remove what install.sh installed, under the same PREFIX and DESTDIR. It
# leaves /etc/desk-gate (your config), /var/lib/desk-gate (what was changed
# with `desk-gate config`) and the desk-gate user, and it stops nothing: while desk-gate.service is running it refuses, and says what to
# run first.
#
#   sudo ./uninstall.sh
set -eu

prefix="${PREFIX:-/usr/local}"
root="${DESTDIR:-}"
etc="$root/etc"
share="$root$prefix/share"

if [ -z "$root" ] && [ "$(id -u)" != 0 ]; then
    echo "uninstall.sh: removing files from $prefix and /etc needs root: run it with sudo." >&2
    exit 1
fi
if [ -z "$root" ] && command -v systemctl >/dev/null 2>&1 &&
    systemctl is-active --quiet desk-gate.service 2>/dev/null; then
    echo "uninstall.sh: desk-gate.service is running. Stop it first:" >&2
    echo "  systemctl --user disable --now desk-gate-agent   # as yourself" >&2
    echo "  sudo systemctl disable --now desk-gate" >&2
    exit 1
fi

rm -f "$root$prefix/bin/desk-gate" \
    "$etc/systemd/system/desk-gate.service" \
    "$etc/systemd/user/desk-gate-agent.service" \
    "$etc/sysusers.d/desk-gate.conf" \
    "$share/bash-completion/completions/desk-gate" \
    "$share/zsh/site-functions/_desk-gate" \
    "$share/fish/vendor_completions.d/desk-gate.fish" \
    "$share/doc/desk-gate/desk-gate.toml.example" \
    "$share/doc/desk-gate/ollama.service.d/desk-gate.conf" \
    "$share/licenses/desk-gate/LICENSE"
for dir in "$share/doc/desk-gate/ollama.service.d" "$share/doc/desk-gate" \
    "$share/licenses/desk-gate"; do
    rmdir "$dir" 2>/dev/null || true
done

cat <<NEXT
Removed desk-gate's program, units, sysusers entry, completions and docs.
Left in place: $etc/desk-gate (your config), /var/lib/desk-gate (what was
changed with desk-gate config) and the desk-gate user.

To finish (sudo where shown):

  sudo systemctl daemon-reload
  systemctl --user daemon-reload
  sudo nft delete table inet desk_gate       # if the firewall table is still loaded
  sudo userdel desk-gate                     # optional: the daemon's user
  sudo rm -r $etc/desk-gate                  # optional: your config
  sudo rm -rf /var/lib/desk-gate             # optional: what desk-gate config changed
NEXT
