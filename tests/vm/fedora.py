"""Fedora 45 with GNOME, SELinux enforcing and firewalld on, as Fedora
Workstation has them."""

import linux
import machine


class Guest(linux.Gnome, linux.Dnf, linux.Guest):
    slug = "fedora-45"
    title = "Fedora 45"
    image = "Fedora-Cloud-Base-Generic-45-1.4.x86_64.qcow2"
    images = "https://dl.fedoraproject.org/pub/fedora/linux/releases/45/Cloud/x86_64/images/"
    sums = "Fedora-Cloud-45-1.4-x86_64-CHECKSUM"
    desktop_version = "gnome-shell --version; echo SELinux $(getenforce)"
    firewall_check = f"sudo firewall-cmd --state && sudo firewall-cmd --query-port={machine.PORT}/tcp"
    engine = "podman"
    engine_install = "sudo dnf install -y podman"
    setup = f"""
# The cloud image has the kernel without its graphics drivers.
dnf install -y kernel kernel-modules gdm gnome-shell gnome-terminal firewalld
dnf clean all
# ssh is let through already.
systemctl enable gdm.service firewalld.service
firewall-offline-cmd --add-port={machine.PORT}/tcp
grep -q '^SELINUX=enforcing' /etc/selinux/config
systemctl mask dnf-makecache.timer
"""
