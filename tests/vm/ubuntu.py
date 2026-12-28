"""Ubuntu 26.04 LTS with its own GNOME session, and ufw on."""

import linux
import machine


class Guest(linux.Gnome, linux.Apt, linux.Guest):
    slug = "ubuntu-26.04"
    title = "Ubuntu 26.04"
    image = "ubuntu-26.04-server-cloudimg-amd64.img"
    images = "https://cloud-images.ubuntu.com/releases/26.04/release/"
    sums = "SHA256SUMS"
    gdm_conf = "/etc/gdm3/custom.conf"
    firewall_check = f"sudo ufw status | grep -q 'Status: active' && sudo ufw status | grep -q '^{machine.PORT}/tcp'"
    setup = f"""
export DEBIAN_FRONTEND=noninteractive
apt-get -q update
# The cloud kernel has no graphics drivers.
apt-get -q install -y linux-image-generic ufw
apt-get -q install -y --no-install-recommends ubuntu-desktop-minimal
apt-get clean
# Nothing may update in the middle of a run.
systemctl mask apt-daily.timer apt-daily-upgrade.timer unattended-upgrades.service
snap refresh --hold || true
ufw allow 22/tcp
ufw allow {machine.PORT}/tcp
ufw --force enable
"""
