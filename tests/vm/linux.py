"""What every Linux guest has in common: building its image from the
distribution's cloud image, and working systemd, logind and desk-gate in it.
A distribution's own module says which image, which desktop and which package
manager."""

import hashlib
import json
import os
import re
import subprocess
import time
import urllib.request

import machine
from machine import GuestError, wait_until

# The desk's own account, and a local one that is gated. The password is no
# secret: the guest is reachable from this machine's loopback only.
USER, PASSWORD, GATED_USER = "desk", "desk", "gated"
READY = "desk-gate-base: ready"

# What the gated clients come for: it sends back what it is sent.
ECHO = f"""import socketserver

class Echo(socketserver.BaseRequestHandler):
    def handle(self):
        while data := self.request.recv(1024):
            self.request.sendall(data)

class Server(socketserver.ThreadingTCPServer):
    allow_reuse_address = daemon_threads = True

Server(("", {machine.PORT}), Echo).serve_forever()
"""

ECHO_UNIT = """[Unit]
Description=The service the VM tests gate
[Service]
ExecStart=/usr/bin/python3 /opt/vm-echo.py
DynamicUser=yes
[Install]
WantedBy=multi-user.target
"""

NETWORK = """version: 2
ethernets:
  gated:
    match: {macaddress: "%s"}
    dhcp4: true
  other:
    match: {macaddress: "%s"}
    dhcp4: true
    dhcp4-overrides: {route-metric: 500}
""" % machine.MACS


def indent(text, by=6):
    return "".join(" " * by + line if line.strip() else line for line in text.splitlines(keepends=True))


class Guest:
    """The guest as the scenarios see it. A subclass takes a desktop (Gnome or
    Plasma) and a package manager (Apt, Dnf or Pacman), and fills these in."""

    slug = title = desktop = None
    image = None  # the cloud image's file name
    images = None  # the address it is under
    sums = None  # the file of checksums there
    setup = ""  # shell, run once as root to turn the cloud image into a desktop
    firewall_check = None  # shell that succeeds while the distribution's firewall is on
    user = USER
    gates_accounts = True
    engine = None  # what runs containers: docker or podman
    engine_install = None  # shell that installs it
    has_app = False  # the tray app is a package of its own
    shuts_when_frozen = True  # the allow is the kernel's, and runs out by itself

    def __init__(self, vm):
        self.vm = vm

    @staticmethod
    def machine(disk, work, key, show):
        return machine.Machine(disk, work, key, USER, show=show)

    # --- the image ---

    @classmethod
    def user_data(cls, public_key):
        setup = f"""#!/bin/sh
set -eu
useradd --create-home {GATED_USER}
{cls.setup.strip()}
{cls.desktop_setup.strip()}
# Nothing may put the machine to sleep in the middle of a run.
systemctl mask sleep.target suspend.target hibernate.target hybrid-sleep.target
systemctl enable vm-echo.service
systemctl set-default graphical.target
touch /etc/cloud/cloud-init.disabled
sync
echo '{READY}' > /dev/ttyS0
"""
        files = (("/opt/vm-echo.py", ECHO), ("/etc/systemd/system/vm-echo.service", ECHO_UNIT),
                 ("/opt/vm-setup.sh", setup))
        return f"""#cloud-config
hostname: desk
# A login prompt there would take the console from the setup script and kill it.
bootcmd:
  - systemctl mask serial-getty@ttyS0.service
users:
  - name: {USER}
    plain_text_passwd: {PASSWORD}
    lock_passwd: false
    shell: /bin/bash
    sudo: "ALL=(ALL) NOPASSWD:ALL"
    ssh_authorized_keys: ["{public_key}"]
write_files:
""" + "".join(f"  - path: {path}\n    content: |\n{indent(text)}" for path, text in files) + """
runcmd:
  - [sh, -c, "sh -x /opt/vm-setup.sh > /dev/ttyS0 2>&1"]
power_state: {mode: poweroff, timeout: 60}
"""

    @classmethod
    def fetch(cls, cache):
        """The distribution's cloud image, checked against its published checksum."""
        path = os.path.join(cache, cls.image)
        if os.path.exists(path):
            return path
        print(f"fetching {cls.image}", flush=True)
        with urllib.request.urlopen(cls.images + cls.sums, timeout=60) as body:
            lines = [line for line in body.read().decode().splitlines() if cls.image in re.split(r"[\s()*]+", line)]
        wanted = next((m.group(0) for m in (re.search(r"\b[0-9a-f]{64,128}\b", line) for line in lines) if m), None)
        if not wanted:
            raise GuestError(f"{cls.images}{cls.sums} has no checksum for {cls.image}")
        digest = hashlib.new({64: "sha256", 128: "sha512"}[len(wanted)])
        with urllib.request.urlopen(cls.images + cls.image, timeout=60) as body, open(path + ".part", "wb") as f:
            while block := body.read(1 << 20):
                digest.update(block)
                f.write(block)
        if digest.hexdigest() != wanted:
            raise GuestError(f"{cls.image}: its checksum is not the published one")
        os.rename(path + ".part", path)
        return path

    @classmethod
    def build(cls, cache, work, key, show, rebuild=False, iso=None):
        """Makes the base image, unless there is one made from the same recipe
        and key. A rebuild also fetches the cloud image again."""
        with open(key + ".pub") as f:
            data = cls.user_data(f.read().strip())
        recipe = hashlib.sha256((cls.image + data + NETWORK).encode()).hexdigest()[:12]
        base = os.path.join(cache, f"{cls.slug}-{recipe}.qcow2")
        if rebuild:
            for old in (base, os.path.join(cache, cls.image)):
                if os.path.exists(old):
                    os.remove(old)
        if os.path.exists(base):
            return base
        cloud = cls.fetch(cache)
        print(f"building the {cls.title} image (once; it downloads a desktop)", flush=True)
        seed = os.path.join(work, "seed")
        os.makedirs(seed)
        for name, text in (("user-data", data), ("meta-data", "instance-id: desk-gate-vm\n"),
                           ("network-config", NETWORK)):
            with open(os.path.join(seed, name), "w") as f:
                f.write(text)
        part = os.path.join(work, "base.qcow2")
        subprocess.run(["qemu-img", "convert", "-O", "qcow2", cloud, part], check=True)
        subprocess.run(["qemu-img", "resize", "-q", part, "24G"], check=True)
        vm = machine.Machine(part, work, key, USER, show=show, extra=(
            "-drive", f"driver=vvfat,dir={seed},label=CIDATA,if=virtio,read-only=on",
        ))
        try:
            vm.process.wait(30 * 60)
        except subprocess.TimeoutExpired:
            raise GuestError(f"the image was not ready after 30 minutes: see {vm.serial}") from None
        finally:
            vm.stop()
        with open(vm.serial, errors="replace") as f:
            if not any(line.strip() == READY for line in f):
                raise GuestError(f"setting the image up failed: see {vm.serial}")
        os.rename(part, base)
        return base

    # --- the desk ---

    def versions(self):
        return self.vm.run(f"{self.desktop_version}; systemctl --version | head -n 1; sudo nft --version;"
                           " uname -r | sed 's/^/Linux /'").replace("\n", ", ")

    def boot_id(self):
        return self.vm.run("cat /proc/sys/kernel/random/boot_id")

    def session(self):
        """The desk's graphical session, or None."""
        found = self.vm.try_run(f"loginctl show-user {USER} -p Display --value").stdout.strip()
        return found or None

    def locked(self):
        return self.vm.run(f"loginctl show-session {self.session()} -p LockedHint --value") == "yes"

    def wait_for_desktop(self, seconds=120):
        up = "systemctl --user is-active --quiet graphical-session.target"
        if not wait_until(lambda: self.session() and self.vm.try_run(up).returncode == 0, seconds, every=1):
            raise GuestError(f"no desktop after {seconds} s")
        kind = self.vm.run(f"loginctl show-session {self.session()} -p Type --value")
        if kind != "wayland":
            raise GuestError(f"the desktop's session is {kind}, not wayland")
        time.sleep(5)  # keys are ignored while the desktop is still drawing itself

    def touch(self):
        """Real input that does nothing."""
        self.vm.press("shift")

    def lock(self):
        self.vm.press("meta_l", "l")
        if not wait_until(self.locked, 10):
            raise GuestError("Super+L did not lock the screen")

    def unlock(self):
        self.wake_lock_screen()
        self.vm.type(PASSWORD)
        self.vm.press("ret")
        if not wait_until(lambda: not self.locked(), 10):
            raise GuestError("the password did not unlock the screen")

    def in_use(self):
        """Puts the desk in use, whatever it was doing."""
        self.touch()
        if self.locked():
            self.unlock()

    # --- the package ---

    def install(self, package):
        target = "/tmp/" + self.package
        self.vm.put(package, target)
        self.vm.run(self.install_command.format(target), 180)

    def remove(self):
        self.vm.run(self.remove_command, 120)

    # --- the tray app ---

    def install_app(self, package):
        target = "/tmp/" + self.app_package
        self.vm.put(package, target)
        self.vm.run(self.install_command.format(target), 300)

    def remove_app(self):
        self.vm.run(self.remove_app_command, 120)

    def app_installed(self):
        return self.vm.try_run("test -e /usr/bin/desk-gate-tray").returncode == 0

    def app_pid(self):
        """The app's process, or 0."""
        found = self.vm.try_run("pgrep -x -o desk-gate-tray").stdout.strip()  # 14 letters: not cut short
        return int(found or 0)

    def open_app(self):
        """Opens the app as a person does: the desktop's search, and Enter."""
        self.vm.press("esc")
        self.vm.press("esc")
        self.vm.press("meta_l")
        time.sleep(2)
        for key in ("d", "e", "s", "k", "minus", "g", "a", "t", "e"):
            self.vm.press(key)
        time.sleep(3)
        self.vm.press("ret")

    def quit_app(self):
        self.vm.run("pkill -x desk-gate-tray")

    def in_tray(self):
        """Whether the desktop's tray has taken the app's icon; None where the
        desktop has no tray."""
        found = self.vm.try_run("busctl --user --json=short get-property org.kde.StatusNotifierWatcher"
                                " /StatusNotifierWatcher org.kde.StatusNotifierWatcher RegisteredStatusNotifierItems")
        if found.returncode != 0:
            return None
        owner = self.vm.try_run(f"busctl --user --json=short call org.freedesktop.DBus /org/freedesktop/DBus"
                                f" org.freedesktop.DBus GetNameOwner s {self.tray_name()}").stdout
        names = [self.tray_name()] + (json.loads(owner)["data"] if owner else [])
        return any(item.startswith(name) for item in json.loads(found.stdout)["data"] for name in names)

    def tray_name(self):
        return f"org.kde.StatusNotifierItem-{self.app_pid()}-1"

    def choose(self, label):
        """Chooses from the tray icon's menu, by sending the app what a tray
        sends it for a click."""
        menu = f"busctl --user --json=short call {self.tray_name()} /MenuBar com.canonical.dbusmenu"
        layout = json.loads(self.vm.run(f"{menu} GetLayout iias 0 -- -1 0"))["data"][1]
        rows = {row["data"][1].get("label", {}).get("data"): row["data"][0] for row in layout[2]}
        if label not in rows:
            raise GuestError(f"the tray menu has no '{label}': {list(rows)}")
        self.vm.run(f"{menu} Event isvu {rows[label]} clicked s '' 0")

    # --- the config ---

    def configure(self, text):
        self.vm.run(f"sudo tee /etc/desk-gate/desk-gate.toml >/dev/null <<'END'\n{text}\nEND")

    def config(self):
        return self.vm.run("cat /etc/desk-gate/desk-gate.toml")

    def start(self):
        self.vm.run("sudo systemctl enable --now desk-gate && systemctl --user daemon-reload"
                    " && systemctl --user enable --now desk-gate-agent")

    def left_behind(self):
        """What is still there of a desk-gate that was removed."""
        looks = {
            "the program": "test -e /usr/bin/desk-gate",
            "the daemon": "systemctl is-active --quiet desk-gate",
            "its unit": "systemctl cat desk-gate",
            "the firewall table": "sudo nft list table inet desk_gate",
        }
        return [what for what, look in looks.items() if self.vm.try_run(look).returncode == 0]

    # --- the daemon and the agent ---

    def daemon_pid(self):
        return int(self.vm.run("systemctl show desk-gate -p MainPID --value"))

    def signal_daemon(self, name):
        self.vm.run(f"sudo kill -{name} {self.daemon_pid()}")

    def restart_agent(self):
        self.vm.run("systemctl --user restart desk-gate-agent")

    def agent_pid(self):
        return int(self.vm.run("systemctl --user show desk-gate-agent -p MainPID --value"))

    def agent_state(self):
        """What systemd says of the agent's unit: running, failed, auto-restart, ..."""
        return self.vm.run("systemctl --user show desk-gate-agent -p SubState --value")

    def agent_is_installed_program(self):
        """Whether the agent runs the program that is installed now, and not
        one since replaced or removed."""
        exe = self.vm.try_run(f"readlink /proc/{self.agent_pid()}/exe").stdout.strip()
        return exe == "/usr/bin/desk-gate"

    def local_client(self, user):
        """Whether `user`, in the guest, reaches the gated service."""
        client = (f"import socket; s = socket.create_connection((\"127.0.0.1\", {machine.PORT}), 3);"
                  " s.sendall(b\"x\"); raise SystemExit(s.recv(1) != b\"x\")")
        return self.vm.try_run(f"cd / && sudo -u {user} python3 -c '{client}'").returncode == 0

    def gated_user_command(self, command):
        return self.vm.try_run(f"cd / && sudo -u {GATED_USER} {command}")

    def serve_from_container(self):
        """Puts the gated service in a container, which listens on another
        port than the one it is published at."""
        self.vm.run(self.engine_install, 300)
        self.vm.run("sudo systemctl stop vm-echo")
        self.vm.run(f"sudo {self.engine} run -d --name echo -p {machine.PORT}:5000 docker.io/library/busybox"
                    " nc -lk -p 5000 -e cat", 180)

    def serve_from_the_machine(self):
        self.vm.run(f"sudo {self.engine} rm -f echo; sudo systemctl start vm-echo", 60)

    def firewall_on(self):
        return self.vm.try_run(self.firewall_check).returncode == 0

    # --- power ---

    def reboot_to_login_screen(self):
        self.vm.run(self.autologin_off)
        before = self.boot_id()
        self.vm.try_run("sudo systemctl reboot")
        time.sleep(3)
        self.vm.wait_for_ssh()
        if self.boot_id() == before:
            raise GuestError("the guest did not reboot")
        if not wait_until(lambda: "greeter" in self.vm.run("loginctl list-sessions --no-legend"), 60, every=1):
            raise GuestError("no login screen after the reboot")

    def log_in(self):
        self.vm.run(f"{self.autologin_on} && sudo systemctl restart display-manager")
        self.wait_for_desktop()

    def log_in_anew(self):
        """Ends the session and starts another."""
        self.vm.run(f"{self.autologin_off} && sudo systemctl stop display-manager")
        # A desktop that is still closing keeps the next one from starting.
        closing = "systemctl --user is-active --quiet graphical-session.target || systemctl --user list-jobs --no-legend | grep -q ."
        if not wait_until(lambda: self.vm.try_run(closing).returncode != 0, 60, every=1):
            raise GuestError("the old session did not end")
        self.log_in()

    def save_logs(self, directory):
        for name, command in (
            ("desk-gate.log", "sudo journalctl -u desk-gate --no-pager"),
            ("agent.log", "sudo journalctl _SYSTEMD_USER_UNIT=desk-gate-agent.service --no-pager"),
            ("journal.log", "sudo journalctl --no-pager"),
            ("state.txt", "desk-gate status; desk-gate probe 2; loginctl; sudo nft list ruleset"),
        ):
            with open(os.path.join(directory, name), "w") as f:
                done = self.vm.try_run(command)
                f.write(done.stdout + done.stderr)


class Gnome:
    """GNOME, started by GDM."""

    desktop = "GNOME on Wayland"
    desktop_version = "gnome-shell --version"
    gdm_conf = "/etc/gdm/custom.conf"

    def __init_subclass__(cls, **kwargs):
        super().__init_subclass__(**kwargs)
        conf = cls.gdm_conf
        # The desk's account is logged in at boot, without the first-login tour.
        cls.desktop_setup = f"""
sed -i 's/^\\[daemon\\]$/[daemon]\\nAutomaticLoginEnable=true\\nAutomaticLogin={USER}/' {conf}
grep -q '^AutomaticLogin={USER}$' {conf}
install -d -o {USER} -g {USER} /home/{USER}/.config
echo yes > /home/{USER}/.config/gnome-initial-setup-done
chown {USER}:{USER} /home/{USER}/.config/gnome-initial-setup-done
"""
        cls.autologin_off = f"sudo sed -i 's/^AutomaticLoginEnable=true/AutomaticLoginEnable=false/' {conf}"
        cls.autologin_on = f"sudo sed -i 's/^AutomaticLoginEnable=false/AutomaticLoginEnable=true/' {conf}"

    def wake_lock_screen(self):
        self.vm.press("ret")
        time.sleep(1.5)  # the clock slides away and the password box takes over


class Plasma:
    """KDE Plasma, started by SDDM."""

    desktop = "KDE Plasma on Wayland"
    desktop_version = "QT_QPA_PLATFORM=offscreen plasmashell --version"
    autologin_conf = "/etc/sddm.conf.d/vm-autologin.conf"
    desktop_setup = f"""
test -e /usr/share/wayland-sessions/plasma.desktop
mkdir -p /etc/sddm.conf.d
printf '[Autologin]\\nUser={USER}\\nSession=plasma\\n' > {autologin_conf}
systemctl enable sddm.service
"""
    autologin_off = f"sudo mv {autologin_conf} /root/vm-autologin.conf"
    autologin_on = f"sudo mv /root/vm-autologin.conf {autologin_conf}"

    def wake_lock_screen(self):
        time.sleep(2)  # the lock screen is a program of its own, and has to start
        self.vm.press("ctrl")  # not Enter, which would try an empty password
        time.sleep(1)


class Apt:
    package = "desk-gate-linux-x86_64.deb"
    app_package = "desk-gate-tray-linux-x86_64.deb"
    install_command = "sudo DEBIAN_FRONTEND=noninteractive apt-get install -y {}"
    remove_command = "sudo DEBIAN_FRONTEND=noninteractive apt-get remove -y desk-gate"
    remove_app_command = remove_command + "-tray"


class Dnf:
    package = "desk-gate-linux-x86_64.rpm"
    app_package = "desk-gate-tray-linux-x86_64.rpm"
    install_command = "sudo dnf install -y {}"
    remove_command = "sudo dnf remove -y desk-gate"
    remove_app_command = remove_command + "-tray"


class Pacman:
    package = "desk-gate-linux-x86_64.pkg.tar.zst"
    app_package = "desk-gate-tray-linux-x86_64.pkg.tar.zst"
    install_command = "sudo pacman -U --noconfirm {}"
    remove_command = "sudo pacman -R --noconfirm desk-gate"
    remove_app_command = remove_command + "-tray"
