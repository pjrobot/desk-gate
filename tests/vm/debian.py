"""Debian 13 with KDE Plasma: the oldest systemd, nftables and Plasma here.
Debian turns no firewall on by itself, so there is none."""

import linux


class Guest(linux.Plasma, linux.Apt, linux.Guest):
    slug = "debian-13"
    title = "Debian 13"
    image = "debian-13-generic-amd64.qcow2"
    images = "https://cloud.debian.org/images/cloud/trixie/latest/"
    sums = "SHA512SUMS"
    desktop_version = "dpkg-query -W plasma-workspace"
    engine = "docker"
    engine_install = "sudo apt-get -q update && sudo DEBIAN_FRONTEND=noninteractive apt-get -q install -y docker.io"
    setup = """
export DEBIAN_FRONTEND=noninteractive
apt-get -q update
apt-get -q install -y kde-plasma-desktop sddm
apt-get clean
# Nothing may update in the middle of a run.
systemctl mask apt-daily.timer apt-daily-upgrade.timer
"""
