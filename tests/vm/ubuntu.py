"""Ubuntu 26.04 LTS with GNOME on Wayland: how its image is built, and what
the scenarios need done there in Ubuntu's own way."""

import hashlib
import os
import subprocess
import time
import urllib.request

import machine
from machine import GuestError, wait_until

IMAGE = "ubuntu-26.04-server-cloudimg-amd64.img"
IMAGES = "https://cloud-images.ubuntu.com/releases/26.04/release/"
PACKAGE = "desk-gate-linux-x86_64.deb"
# The desk's own account, and a local one that is gated. The password is no
# secret: the guest is reachable from this machine's loopback only.
USER, PASSWORD, GATED_USER = "desk", "desk", "gated"
READY = "desk-gate-base: ready"

# Run once in the guest, as root, while the base image is built.
SETUP = f"""#!/bin/sh
set -eu
export DEBIAN_FRONTEND=noninteractive
# The cloud kernel has no graphics drivers.
apt-get -q update
apt-get -q install -y linux-image-generic ufw
apt-get -q install -y --no-install-recommends ubuntu-desktop-minimal
useradd --create-home {GATED_USER}

# Log the desk's account in at boot, without the first-login tour.
sed -i 's/^\\[daemon\\]$/[daemon]\\nAutomaticLoginEnable=true\\nAutomaticLogin={USER}/' /etc/gdm3/custom.conf
grep -q '^AutomaticLogin={USER}$' /etc/gdm3/custom.conf
install -d -o {USER} -g {USER} /home/{USER}/.config
echo yes > /home/{USER}/.config/gnome-initial-setup-done
chown {USER}:{USER} /home/{USER}/.config/gnome-initial-setup-done

# Nothing may update, or put the machine to sleep, in the middle of a run.
systemctl mask apt-daily.timer apt-daily-upgrade.timer unattended-upgrades.service \\
    sleep.target suspend.target hibernate.target hybrid-sleep.target
snap refresh --hold || true

# The firewall a person here would have, on, with both services let through.
ufw allow 22/tcp
ufw allow {machine.PORT}/tcp
ufw --force enable

systemctl enable vm-echo.service
systemctl set-default graphical.target
apt-get clean
touch /etc/cloud/cloud-init.disabled
sync
echo '{READY}' > /dev/ttyS0
"""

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


def user_data(public_key):
    files = [("/opt/vm-echo.py", ECHO), ("/etc/systemd/system/vm-echo.service", ECHO_UNIT), ("/opt/vm-setup.sh", SETUP)]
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


def recipe(public_key):
    """What the base image is made from: another recipe, or key, is another image."""
    return hashlib.sha256((IMAGE + user_data(public_key) + NETWORK).encode()).hexdigest()[:12]


def fetch(cache):
    path = os.path.join(cache, IMAGE)
    if not os.path.exists(path):
        print(f"fetching {IMAGE}", flush=True)
        with urllib.request.urlopen(IMAGES + "SHA256SUMS", timeout=60) as sums:
            wanted = next(l.split()[0] for l in sums.read().decode().splitlines() if l.endswith("*" + IMAGE))
        digest = hashlib.sha256()
        with urllib.request.urlopen(IMAGES + IMAGE, timeout=60) as body, open(path + ".part", "wb") as f:
            while block := body.read(1 << 20):
                digest.update(block)
                f.write(block)
        if digest.hexdigest() != wanted:
            raise GuestError(f"{IMAGE}: its SHA-256 is not the published one")
        os.rename(path + ".part", path)
    return path


def build(cache, work, key, show):
    """Makes the base image, unless this recipe's is there already."""
    with open(key + ".pub") as f:
        public_key = f.read().strip()
    base = os.path.join(cache, f"ubuntu-26.04-{recipe(public_key)}.qcow2")
    if os.path.exists(base):
        return base
    cloud = fetch(cache)
    print("building the Ubuntu desktop image (once; it downloads about 1 GB)", flush=True)
    seed = os.path.join(work, "seed")
    os.makedirs(seed)
    for name, text in (("user-data", user_data(public_key)), ("meta-data", "instance-id: desk-gate-vm\n"),
                       ("network-config", NETWORK)):
        with open(os.path.join(seed, name), "w") as f:
            f.write(text)
    part = base + ".part"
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


class Guest:
    """The guest as the scenarios see it."""

    name = "Ubuntu 26.04, GNOME on Wayland"
    user = USER

    def __init__(self, vm):
        self.vm = vm

    def versions(self):
        return self.vm.run("gnome-shell --version; systemctl --version | head -n 1; sudo nft --version; uname -r"
                           " | sed 's/^/Linux /'").replace("\n", ", ")

    def boot_id(self):
        return self.vm.run("cat /proc/sys/kernel/random/boot_id")

    # --- the desk ---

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
        time.sleep(5)  # GNOME ignores keys while it is still drawing itself

    def touch(self):
        """Real input that does nothing."""
        self.vm.press("shift")

    def lock(self):
        self.vm.press("meta_l", "l")
        if not wait_until(self.locked, 10):
            raise GuestError("Super+L did not lock the screen")

    def unlock(self):
        self.vm.press("ret")
        time.sleep(1.5)  # the clock slides away and the password box takes over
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
        self.vm.put(package, "/tmp/desk-gate.deb")
        self.vm.run("sudo DEBIAN_FRONTEND=noninteractive apt-get install -y --allow-downgrades /tmp/desk-gate.deb", 180)

    def remove(self):
        self.vm.run("sudo DEBIAN_FRONTEND=noninteractive apt-get remove -y desk-gate", 120)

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

    def agent_is_installed_program(self):
        """Whether the agent runs the program that is installed now, and not
        one since replaced or removed."""
        exe = self.vm.try_run(f"readlink /proc/{self.agent_pid()}/exe").stdout.strip()
        return exe == "/usr/bin/desk-gate"

    def local_client(self, user):
        """Whether `user`, in the guest, reaches the gated service."""
        client = (f"import socket; s = socket.create_connection((\"127.0.0.1\", {machine.PORT}), 3);"
                  " s.sendall(b\"x\"); raise SystemExit(s.recv(1) != b\"x\")")
        return self.vm.try_run(f"sudo -u {user} python3 -c '{client}'").returncode == 0

    def gated_user_command(self, command):
        return self.vm.try_run(f"cd / && sudo -u {GATED_USER} {command}")

    def firewall_on(self):
        rules = self.vm.run("sudo ufw status")
        return "Status: active" in rules and f"{machine.PORT}/tcp" in rules

    # --- power ---

    def reboot_to_login_screen(self):
        self.vm.run("sudo sed -i 's/^AutomaticLoginEnable=true/AutomaticLoginEnable=false/' /etc/gdm3/custom.conf")
        before = self.boot_id()
        self.vm.try_run("sudo systemctl reboot")
        time.sleep(3)
        self.vm.wait_for_ssh()
        if self.boot_id() == before:
            raise GuestError("the guest did not reboot")
        if not wait_until(lambda: "greeter" in self.vm.run("loginctl list-sessions --no-legend"), 60, every=1):
            raise GuestError("no login screen after the reboot")

    def log_in(self):
        self.vm.run("sudo sed -i 's/^AutomaticLoginEnable=false/AutomaticLoginEnable=true/' /etc/gdm3/custom.conf"
                    " && sudo systemctl restart gdm3")
        self.wait_for_desktop()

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
