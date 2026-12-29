"""Arch Linux with KDE Plasma: the newest of everything, as of the day its
image was built (`--rebuild` makes a new one). Arch turns no firewall on by
itself, so there is none."""

import linux


class Guest(linux.Plasma, linux.Pacman, linux.Guest):
    slug = "arch"
    title = "Arch Linux"
    image = "Arch-Linux-x86_64-cloudimg.qcow2"
    images = "https://geo.mirror.pkgbuild.com/images/latest/"
    sums = "Arch-Linux-x86_64-cloudimg.qcow2.SHA256"
    setup = """
pacman -Sy --noconfirm --noprogressbar archlinux-keyring
pacman -Su --noconfirm --noprogressbar
pacman -S --noconfirm --noprogressbar --needed plasma-desktop sddm python
pacman -Scc --noconfirm
"""
