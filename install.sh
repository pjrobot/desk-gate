#!/bin/sh
# Install desk-gate and its tray app on Linux, from the packages of its latest
# release:
#
#   curl -fsSLO https://github.com/pjrobot/desk-gate/releases/latest/download/install.sh
#   sh install.sh
#
# Run it as yourself. It works out which package this system takes (.deb, .rpm
# or Arch), downloads that and its checksum, checks one against the other, and
# hands them to the package manager with sudo, which asks before it installs.
# It changes nothing else, and starts nothing: at the end it prints what to do
# next. Run it again to upgrade.
#
#   --no-app       only desk-gate, for a machine you do not sit at
#   --version V    that release (0.2.0), and not the latest
#   --download DIR only download and check the packages, into DIR
#   --yes          do not let the package manager ask
set -eu

main() {
    app=yes version="" only="" yes=""
    while [ $# -gt 0 ]; do
        case "$1" in
            --no-app) app="" ;;
            --yes) yes=yes ;;
            --version) version="${2:?--version needs a version after it}"; shift ;;
            --download) only="${2:?--download needs a directory after it}"; shift ;;
            -h | --help) sed -n '2,/^set -eu/{/^#/s/^# \{0,1\}//p;}' "$0"; exit 0 ;;
            *) stop "unexpected argument '$1' (--help lists them)" ;;
        esac
        shift
    done

    [ "$(uname -s)" = Linux ] ||
        stop "this is for Linux; for Windows see https://github.com/pjrobot/desk-gate/blob/main/docs/windows.md"
    arch="$(uname -m)"
    case "$arch" in
        x86_64) ;;
        aarch64)
            [ -z "$app" ] || echo "install.sh: there is no package of the tray app for aarch64 yet; installing desk-gate alone"
            app="" ;;
        *) stop "there is no package for $arch" ;;
    esac
    # Which package manager, and not which distribution: that also covers the
    # ones derived from these.
    if has apt-get && has dpkg; then kind=deb
    elif has dnf; then kind=rpm with=dnf
    elif has zypper; then kind=rpm with=zypper
    elif has pacman; then kind=pkg.tar.zst
    else
        stop "this system has none of apt, dnf, zypper and pacman; use the tarball: https://github.com/pjrobot/desk-gate/blob/main/docs/installing.md"
    fi
    has sha256sum || stop "sha256sum is not installed"

    base="${DESK_GATE_RELEASES:-https://github.com/pjrobot/desk-gate/releases}"
    if [ -n "$version" ]; then from="$base/download/v${version#v}"; else from="$base/latest/download"; fi

    if [ -n "$only" ]; then
        mkdir -p "$only"
        dir="$(CDPATH='' cd -- "$only" && pwd)"
    else
        dir="$(mktemp -d)"
        trap 'rm -rf "$dir"' EXIT
        chmod 755 "$dir" # apt reads the package as a user of its own
    fi
    set -- "desk-gate-linux-$arch.$kind"
    [ -z "$app" ] || set -- "$@" "desk-gate-tray-linux-$arch.$kind"
    for file in "$@"; do
        echo "downloading $file"
        fetch "$from/$file" "$dir/$file"
        fetch "$from/$file.sha256" "$dir/$file.sha256"
        (cd "$dir" && sha256sum -c --quiet "$file.sha256") || stop "$file is not what its checksum says; nothing was installed"
    done
    if [ -n "$only" ]; then
        echo "downloaded and checked, in $dir"
        return
    fi
    count=$#
    while [ "$count" -gt 0 ]; do
        set -- "$@" "$dir/$1"
        shift
        count=$((count - 1))
    done

    sudo=""
    if [ "$(id -u)" != 0 ]; then
        has sudo || stop "sudo is not installed: run this as root"
        sudo=sudo
    fi
    # Standard input is this script when it is piped into sh, and the package
    # manager's question needs a person.
    if [ -z "$yes" ] && ! [ -t 0 ]; then
        if (: </dev/tty) 2>/dev/null; then exec </dev/tty
        else stop "nobody is here to answer the package manager; add --yes"
        fi
    fi
    # What is left empty must vanish, so these are not quoted.
    # shellcheck disable=SC2086
    case "$kind" in
        deb) $sudo apt-get install ${yes:+-y} "$@" ;;
        rpm)
            if [ "$with" = dnf ]; then $sudo dnf install ${yes:+-y} "$@"
            else $sudo zypper ${yes:+--non-interactive} install --allow-unsigned-rpm "$@"
            fi ;;
        *) $sudo pacman -U ${yes:+--noconfirm} "$@" ;;
    esac

    cat <<NEXT

desk-gate is installed. If this is the first time:

  1. sudo systemctl enable --now desk-gate
  2. systemctl --user enable --now desk-gate-agent
  3. Say who to gate, by address: desk-gate config add sources 192.0.2.20
NEXT
    [ -z "$app" ] || echo "  4. Open desk-gate from your applications menu"
}

has() { command -v "$1" >/dev/null 2>&1; }

stop() {
    echo "install.sh: $*" >&2
    exit 1
}

fetch() {
    if has curl; then curl -fsSL --retry 2 -o "$2" "$1"
    elif has wget; then wget -q -O "$2" "$1"
    else stop "neither curl nor wget is installed"
    fi || stop "could not download $1"
}

# On the last line, so that a download cut short runs nothing.
main "$@"
