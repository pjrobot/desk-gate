#!/bin/sh
# Install desk-gate from the directory this script is in: an unpacked release
# tarball, or the same tree staged from a checkout by `mise run install`.
#
#   sudo ./install.sh                  into /usr/local and /etc
#   PREFIX=/opt/desk-gate ./install.sh the program, completions and docs elsewhere
#   DESTDIR=/tmp/stage ./install.sh    stage it, as yourself, to see what goes where
#
# What it does, all of it below: copies one program, two systemd units, one
# sysusers entry, three completion scripts, the example config and the
# licence into place, and writes a config if there is none (from desk-gate
# 0.1's desk-gate.conf if that is there, read as text and never run). It
# starts, stops, enables and reloads nothing, creates no user and removes
# nothing: it ends by printing the commands that do, for you to run.
#
# The units and the sysusers entry go under /etc whatever PREFIX is, because
# that is where systemd reads an administrator's own from.
set -eu

here="$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)"
prefix="${PREFIX:-/usr/local}"
root="${DESTDIR:-}"
etc="$root/etc"
bin="$here/desk-gate"

for file in desk-gate desk-gate.toml.example LICENSE systemd/desk-gate.service \
    systemd/desk-gate-agent.service systemd/ollama.service.d/desk-gate.conf \
    sysusers.d/desk-gate.conf completions/desk-gate.bash completions/_desk-gate \
    completions/desk-gate.fish; do
    if [ ! -f "$here/$file" ]; then
        echo "install.sh: $here/$file is missing: run this from an unpacked release tarball" >&2
        exit 1
    fi
done
if [ -z "$root" ] && [ "$(id -u)" != 0 ]; then
    echo "install.sh: installing into $prefix and /etc needs root: run it with sudo," >&2
    echo "or set DESTDIR to stage the files somewhere as yourself." >&2
    exit 1
fi

# What is there now, noted before anything is replaced.
old_script=""
if [ -f "$root$prefix/bin/desk-gate" ] &&
    [ "$(head -c 2 "$root$prefix/bin/desk-gate" 2>/dev/null)" = "#!" ]; then
    old_script=yes
fi
user_dropins=""
for dropin in "$etc/systemd/system/desk-gate.service.d"/*.conf; do
    [ -f "$dropin" ] || continue
    if grep -q '^[[:space:]]*User=' "$dropin"; then
        user_dropins="$user_dropins $dropin"
    fi
done
trial=""
for file in "$root$prefix/bin/desk-gate-rs" "$etc/systemd/system/desk-gate-rs.service" \
    "$etc/systemd/system/desk-gate-rs.service.d" \
    "$etc/systemd/user/desk-gate-rs-agent.service"; do
    [ -e "$file" ] && trial="$trial $file"
done

# Copied beside the target, then renamed over it: a program or unit that is
# in use is replaced whole, never written into.
put() {
    mode="$1" from="$2" to="$3"
    install -d "$(dirname "$to")"
    install -m "$mode" "$from" "$to.new"
    mv -f "$to.new" "$to"
}

# The units as shipped name /usr/local/bin/desk-gate; follow PREFIX.
put_unit() {
    from="$1" to="$2"
    install -d "$(dirname "$to")"
    sed "s|/usr/local/bin/desk-gate |$prefix/bin/desk-gate |" "$from" >"$to.new"
    chmod 0644 "$to.new"
    mv -f "$to.new" "$to"
}

share="$root$prefix/share"
put 0755 "$bin" "$root$prefix/bin/desk-gate"
put_unit "$here/systemd/desk-gate.service" "$etc/systemd/system/desk-gate.service"
put_unit "$here/systemd/desk-gate-agent.service" "$etc/systemd/user/desk-gate-agent.service"
put 0644 "$here/sysusers.d/desk-gate.conf" "$etc/sysusers.d/desk-gate.conf"
put 0644 "$here/completions/desk-gate.bash" "$share/bash-completion/completions/desk-gate"
put 0644 "$here/completions/_desk-gate" "$share/zsh/site-functions/_desk-gate"
put 0644 "$here/completions/desk-gate.fish" "$share/fish/vendor_completions.d/desk-gate.fish"
put 0644 "$here/desk-gate.toml.example" "$share/doc/desk-gate/desk-gate.toml.example"
put 0644 "$here/systemd/ollama.service.d/desk-gate.conf" \
    "$share/doc/desk-gate/ollama.service.d/desk-gate.conf"
put 0644 "$here/LICENSE" "$share/licenses/desk-gate/LICENSE"

# A config only if there is none. From desk-gate 0.1's, if there is one (read
# as text, never run, and left in place); otherwise the commented example.
install -d "$etc/desk-gate"
config="$etc/desk-gate/desk-gate.toml"
if [ -e "$config" ]; then
    config_note="kept as it was"
elif [ -e "$etc/desk-gate/desk-gate.conf" ]; then
    if ! "$bin" migrate-config --from "$etc/desk-gate/desk-gate.conf" --to "$config"; then
        echo >&2
        echo "install.sh: everything but the config is installed. Write $config by hand" >&2
        echo "(see $share/doc/desk-gate/desk-gate.toml.example), or fix the line named above and run:" >&2
        echo "  $prefix/bin/desk-gate migrate-config" >&2
        exit 1
    fi
    config_note="migrated from $etc/desk-gate/desk-gate.conf, which is left in place"
else
    install -m 0644 "$here/desk-gate.toml.example" "$config"
    config_note="new, from the example: say who to gate in it"
fi

cat <<NEXT

Installed $("$bin" --version 2>/dev/null || echo desk-gate) as $root$prefix/bin/desk-gate.
Config: $config ($config_note).
Nothing was started, stopped, enabled or reloaded.

Next (sudo where shown):

  sudoedit $config        # who to gate: sources, users, ports
  sudo systemd-sysusers                      # creates the desk-gate user
  sudo systemctl daemon-reload
  sudo systemctl enable --now desk-gate      # the daemon
  systemctl --user daemon-reload             # as yourself, no sudo
  systemctl --user enable --now desk-gate-agent   # as yourself, in your graphical session
  desk-gate status

The daemon runs as the desk-gate user and must be able to read the config:
mode 0644, or group desk-gate and mode 0640. Without the agent the gate still
opens on lock, logout and switching away, but never on idle.
For every user of this machine at once: sudo systemctl --global enable desk-gate-agent
NEXT

if [ -n "$old_script" ] || [ -n "$user_dropins" ]; then
    cat <<NEXT

Upgrading from desk-gate 0.1 (the bash script), which this replaced:

  - Restart the service to switch: sudo systemctl daemon-reload && sudo systemctl restart desk-gate
  - The daemon now runs as the desk-gate user, not as you. swayidle is no
    longer used: the agent above reports idle instead.
NEXT
    for dropin in $user_dropins; do
        cat <<NEXT
  - $dropin sets User=, which made 0.1 run as your
    user and would do the same to this daemon. Remove it before restarting:
      sudo rm $dropin
NEXT
    done
fi
if [ -n "$trial" ]; then
    cat <<NEXT

A trial install of the Rust version (desk-gate-rs) is still here. It shares
the firewall table with desk-gate.service, so stop it before starting that,
then remove it:

  systemctl --user stop desk-gate-rs-agent
  sudo systemctl stop desk-gate-rs
  sudo rm -r$trial
  sudo systemctl daemon-reload
NEXT
fi
