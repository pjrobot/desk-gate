"""A throwaway QEMU virtual machine: started from an overlay on a base image,
reached over SSH, and driven through QMP as a person would drive it, with real
key presses.

The host is the gated client. The guest has two network cards, each on a
user-mode network of its own, so a connection forwarded through the first
reaches the guest from GATED and one through the second from UNGATED. Nothing
here needs root, and nothing listens beyond the host's loopback.
"""

import json
import os
import shlex
import socket
import subprocess
import time

GATED = "10.0.2.2"
UNGATED = "10.0.3.2"
MACS = ("52:54:00:de:5c:01", "52:54:00:de:5c:02")
PORT = 11434


class GuestError(Exception):
    """The guest did not do what a scenario needs before it can check anything."""


def wait_until(ready, seconds, every=0.25):
    """Whether `ready()` came true within `seconds`."""
    deadline = time.monotonic() + seconds
    while True:
        if ready():
            return True
        if time.monotonic() >= deadline:
            return False
        time.sleep(every)


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


class Held:
    """A connection to the guest's echo service, kept open."""

    def __init__(self, port):
        self.sock = socket.create_connection(("127.0.0.1", port), timeout=3)

    def echoes(self):
        # QEMU accepts the forwarded connection before it tries the guest, so
        # connecting proves nothing: only a byte that comes back does.
        try:
            self.sock.settimeout(3)
            self.sock.sendall(b"x")
            return self.sock.recv(1) == b"x"
        except OSError:
            return False

    def close(self):
        self.sock.close()


class Machine:
    def __init__(self, disk, work, key, user, extra=(), show=False, memory="6G", cpus=4,
                 disk_device="virtio-blk-pci", network_device="virtio-net-pci", display_device="virtio-vga", cpu="host"):
        self.work, self.key, self.user = work, key, user
        self.ssh_port, self.gated_port, self.ungated_port = free_port(), free_port(), free_port()
        self.serial = os.path.join(work, "serial.log")
        self.qmp_path = os.path.join(work, "qmp")
        self.qmp = None
        forward = "hostfwd=tcp:127.0.0.1:{}-:{}".format
        argv = [
            "qemu-system-x86_64", "-machine", "q35,accel=kvm", "-cpu", cpu,
            "-m", memory, "-smp", str(cpus),
            "-drive", f"file={disk},if=none,id=disk,format=qcow2,discard=unmap,cache=unsafe",
            "-device", f"{disk_device},drive=disk,bootindex=1",
            "-netdev", f"user,id=gated,net=10.0.2.0/24,{forward(self.gated_port, PORT)}",
            "-device", f"{network_device},netdev=gated,mac={MACS[0]}",
            "-netdev", f"user,id=other,net=10.0.3.0/24,{forward(self.ungated_port, PORT)},{forward(self.ssh_port, 22)}",
            "-device", f"{network_device},netdev=other,mac={MACS[1]}",
            "-device", display_device, "-device", "virtio-rng-pci",
            "-device", "qemu-xhci", "-device", "usb-kbd", "-device", "usb-tablet",
            "-display", "gtk" if show else "none",
            "-serial", f"file:{self.serial}",
            "-qmp", f"unix:{self.qmp_path},server=on,wait=off",
            # A second one, for a look from outside while a run is going on.
            "-qmp", f"unix:{os.path.join(work, 'watch')},server=on,wait=off",
            *extra,
        ]
        self.log = open(os.path.join(work, "qemu.log"), "w")
        self.process = subprocess.Popen(argv, stdin=subprocess.DEVNULL, stdout=self.log, stderr=self.log)

    # --- QMP ---------------------------------------------------------------

    def command(self, execute, **arguments):
        if self.qmp is None:
            if not wait_until(lambda: os.path.exists(self.qmp_path) or self.process.poll() is not None, 10):
                raise GuestError("QEMU opened no control socket")
            if self.process.poll() is not None:
                raise GuestError(f"QEMU ended at once: see {self.log.name}")
            s = socket.socket(socket.AF_UNIX)
            s.settimeout(30)
            s.connect(self.qmp_path)
            self.qmp = s.makefile("rw")
            json.loads(self.qmp.readline())
            self.command("qmp_capabilities")
        self.qmp.write(json.dumps({"execute": execute, "arguments": arguments}) + "\n")
        self.qmp.flush()
        while True:
            line = self.qmp.readline()
            if not line:
                raise GuestError(f"QEMU went away during {execute}")
            answer = json.loads(line)
            if "error" in answer:
                raise GuestError(f"{execute}: {answer['error']['desc']}")
            if "return" in answer:
                return answer["return"]

    def press(self, *keys):
        """Presses the keys together, by QEMU's names for them (`meta_l`, `l`)."""
        self.command("send-key", keys=[{"type": "qcode", "data": k} for k in keys])
        time.sleep(0.15)

    def type(self, letters):
        for letter in letters:
            self.press(letter)

    def click(self, x, y):
        """Clicks at a place on the screen, given as fractions of its size."""
        move = [{"type": "abs", "data": {"axis": axis, "value": round(at * 0x7FFF)}} for axis, at in (("x", x), ("y", y))]
        self.command("input-send-event", events=move)
        for down in (True, False):
            time.sleep(0.15)
            self.command("input-send-event", events=[{"type": "btn", "data": {"button": "left", "down": down}}])

    def screenshot(self, path):
        self.command("screendump", filename=path, format="png")

    # --- SSH ---------------------------------------------------------------

    def ssh_argv(self, command=None, user=None):
        argv = [
            "ssh", "-F", "none", "-i", self.key, "-p", str(self.ssh_port),
            "-o", "IdentitiesOnly=yes", "-o", "BatchMode=yes", "-o", "ConnectTimeout=5",
            "-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null", "-o", "LogLevel=ERROR",
            f"{user or self.user}@127.0.0.1",
        ]
        return argv + ([command] if command else [])

    def try_run(self, command, timeout=60, user=None):
        """Runs a shell command in the guest and returns the finished process."""
        try:
            return subprocess.run(self.ssh_argv(command, user), capture_output=True, text=True, errors="replace",
                                  stdin=subprocess.DEVNULL, timeout=timeout)
        except subprocess.TimeoutExpired:
            return subprocess.CompletedProcess(command, 255, "", f"no answer in {timeout} s")

    def run(self, command, timeout=60):
        """Runs a shell command that must work, and returns what it printed."""
        done = self.try_run(command, timeout)
        if done.returncode != 0:
            raise GuestError(f"`{command}` failed ({done.returncode}): {(done.stderr or done.stdout).strip()[-600:]}")
        return done.stdout.strip()

    def put(self, source, target):
        with open(source, "rb") as f:
            subprocess.run(self.ssh_argv(f"cat > {shlex.quote(target)}"), stdin=f, check=True, timeout=120)

    def wait_for_ssh(self, seconds=180):
        def up():
            if self.process.poll() is not None:
                raise GuestError(f"QEMU ended: see {self.log.name}")
            return self.try_run("exit 0", timeout=10).returncode == 0

        if not wait_until(up, seconds, every=1):
            raise GuestError(f"no SSH after {seconds} s: see {self.serial}")

    # --- the gated service -------------------------------------------------

    def reaches(self, port):
        try:
            held = Held(port)
        except OSError:
            return False
        try:
            return held.echoes()
        finally:
            held.close()

    def gated_in(self):
        return self.reaches(self.gated_port)

    def ungated_in(self):
        return self.reaches(self.ungated_port)

    def stop(self):
        """Pulls the plug: the overlay is thrown away."""
        if self.process.poll() is None:
            self.process.terminate()
            try:
                self.process.wait(10)
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait()
        self.log.close()
