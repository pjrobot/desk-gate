#!/usr/bin/env python3
"""The packet-level test of the daemon. Run by tests/netns/run, inside a
user + network namespace; see there for what it needs.

It checks what unit tests can't: that nft accepts the ruleset, that the rules
refuse, count and reset the right connections and nobody else's, that the gate shuts
by itself when the daemon is killed, that SOCK_DESTROY cuts connections at the
drain deadline, that ports published for a container are gated too, that the daemon tells peers apart by uid, that it tells
systemd it is ready only once the table is loaded, and that a stop arriving in
the middle of a firewall update is still a clean stop.
"""

import ctypes
import json
import os
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time

PORT = 11434
V4 = "192.0.2.10"
V6 = "2001:db8::10"
GATED_UID = 2000
OTHER_UID = 2001
POLL, TTL, DRAIN = 1, 3, 4
LATER = "192.0.2.77"  # gated only once the daemon runs
# Another machine, and a container this one publishes ports of, each in a
# network namespace of its own.
FAR4, FAR6 = "198.51.100.10", "2001:db8:1::10"  # gated
STRANGER4 = "198.51.100.11"  # the same machine's other address, not gated
HOST4, HOST6 = "198.51.100.1", "2001:db8:1::1"
BOX4, BOX6 = "203.0.113.2", "2001:db8:2::2"
MAPPED, INSIDE = 8080, 5000  # a listed port, and the unlisted one it reaches in the container
UNLISTED = 9090  # reaches the container's PORT, and is not one of the gated ports

NFT = shutil.which("nft", path="/usr/sbin:/usr/bin:/sbin") or "nft"
failures = []


def check(what, ok, detail=""):
    print(("ok   " if ok else "FAIL ") + what + (f"  [{detail}]" if detail and not ok else ""), flush=True)
    if not ok:
        failures.append(what)


def slow_nft(work):
    """Puts a stand-in over nft, in this mount namespace only: while
    `<work>/slow` exists it waits two seconds before doing what it was asked,
    and says it has started in `<work>/slow-started`. Returns the two paths."""
    real = os.path.join(work, "nft-real")
    wrapper = os.path.join(work, "nft-wrapper")
    slow, started = os.path.join(work, "slow"), os.path.join(work, "slow-started")
    shutil.copy2(os.path.realpath(NFT), real)
    # The daemon starts nft with an empty environment: every path is spelt out.
    with open(wrapper, "w") as f:
        f.write(f"#!/bin/sh\nif [ -e '{slow}' ]; then : >'{started}'; {shutil.which('sleep')} 2; fi\nexec '{real}' \"$@\"\n")
    os.chmod(wrapper, 0o755)
    libc = ctypes.CDLL(None, use_errno=True)
    MS_BIND = 4096
    if libc.mount(wrapper.encode(), os.path.realpath(NFT).encode(), None, MS_BIND, None) != 0:
        raise OSError(ctypes.get_errno(), "can't bind the stand-in over nft")
    return slow, started


def wait_for(path, seconds=5):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        if os.path.exists(path):
            return True
        time.sleep(0.01)
    return False


def sh(*argv, **kwargs):
    return subprocess.run(argv, check=True, capture_output=True, text=True, **kwargs)


class Server:
    """Listens on every address, IPv4 and IPv6, and keeps what it accepts."""

    def __init__(self):
        self.accepted = []
        self.listener = socket.socket(socket.AF_INET6, socket.SOCK_STREAM)
        self.listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self.listener.setsockopt(socket.IPPROTO_IPV6, socket.IPV6_V6ONLY, 0)
        self.listener.bind(("::", PORT))
        self.listener.listen(64)
        threading.Thread(target=self.accept, daemon=True).start()

    def accept(self):
        while True:
            connection, peer = self.listener.accept()
            self.accepted.append((connection, peer))

    def end_of(self, client):
        """The server's end of the connection `client` made."""
        port = client.getsockname()[1]
        deadline = time.monotonic() + 2
        while time.monotonic() < deadline:
            for connection, peer in self.accepted:
                if peer[1] == port:
                    return connection
            time.sleep(0.02)
        raise AssertionError("the server never accepted that connection")


def connect(source, to):
    """A connection from `source` to the server at `to`, or the error."""
    family = socket.AF_INET6 if ":" in to else socket.AF_INET
    client = socket.socket(family, socket.SOCK_STREAM)
    client.settimeout(3)
    try:
        client.bind((source, 0))
        client.connect((to, PORT))
        return client
    except OSError as error:
        client.close()
        return error


def refused(result):
    return isinstance(result, ConnectionRefusedError)


def alive(a, b):
    """Whether a byte gets from socket `a` to socket `b`."""
    try:
        a.settimeout(2)
        b.settimeout(2)
        a.sendall(b"x")
        return b.recv(1) == b"x"
    except OSError:
        return False


def dead_without_a_word(sock):
    """Whether `sock` has been reset although nothing was sent on it."""
    sock.setblocking(False)
    try:
        return sock.recv(1) == b""
    except BlockingIOError:
        return False
    except OSError:
        return True


def dies_on_send(sock):
    """Whether sending on `sock` gets it reset."""
    sock.settimeout(2)
    try:
        sock.sendall(b"x")
        time.sleep(0.3)
        time.sleep(0.3)
        sock.setblocking(False)
        return sock.recv(1) == b""
    except BlockingIOError:
        return False
    except OSError:
        return True


AS_USER = r"""
import json, socket, sys
mode = sys.argv[1]
if mode == "ask":
    s = socket.socket(socket.AF_UNIX)
    s.connect("desk-gate.sock")
    s.sendall((sys.argv[2] + "\n").encode())
    print(s.makefile().readline().strip(), flush=True)
else:
    s = socket.socket()
    s.settimeout(3)
    try:
        s.connect((sys.argv[3] if len(sys.argv) > 3 else "127.0.0.1", int(sys.argv[2])))
    except OSError as e:
        print(type(e).__name__, flush=True)
        sys.exit()
    print("connected", flush=True)
    for line in sys.stdin:
        try:
            if line.strip() == "send":
                s.sendall(b"x"); __import__("time").sleep(0.3); s.sendall(b"x")
                __import__("time").sleep(0.3)
            if True:
                s.setblocking(False)
                try:
                    print("dead" if s.recv(1) == b"" else "alive", flush=True)
                except BlockingIOError:
                    print("alive", flush=True)
                s.settimeout(3)
        except OSError:
            print("dead", flush=True)
"""


def as_user(uid, *argv, cwd=None):
    return subprocess.Popen(
        ["setpriv", f"--reuid={uid}", f"--regid={uid}", "--clear-groups", "/usr/bin/env", "python3", "-c", AS_USER, *argv],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        text=True,
        cwd=cwd,
    )


def user_connect(uid):
    """(process, first line): a held connection from `uid`, or why not."""
    process = as_user(uid, "connect", str(PORT))
    return process, process.stdout.readline().strip()


def user_says(process, command):
    process.stdin.write(command + "\n")
    process.stdin.flush()
    return process.stdout.readline().strip()


def ask_as(uid, run, request):
    process = as_user(uid, "ask", json.dumps(request), cwd=run)
    out, _ = process.communicate(timeout=10)
    return json.loads(out)


PEER = r"""
import json, socket, sys, threading, time
held = {}
def serve(port):
    l = socket.socket(socket.AF_INET6); l.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    l.bind(("::", port)); l.listen(64)
    def echo(c):
        try:
            while (b := c.recv(1)): c.sendall(b)
        except OSError: pass
    def accept():
        while True: threading.Thread(target=echo, args=(l.accept()[0],), daemon=True).start()
    threading.Thread(target=accept, daemon=True).start()
def connect(name, source, to, port):
    s = socket.socket(socket.AF_INET6 if ":" in to else socket.AF_INET); s.settimeout(3)
    try: s.bind((source, 0)); s.connect((to, port))
    except OSError as e: return type(e).__name__
    held[name] = s; return "connected"
def echoes(name):
    try: held[name].sendall(b"x"); return held[name].recv(1) == b"x"
    except OSError: return False
print("ready", flush=True)
for line in sys.stdin:
    what, *args = json.loads(line)
    print(json.dumps({"serve": serve, "connect": connect, "echoes": echoes}[what](*args)), flush=True)
"""


class Peer:
    """A process in a network namespace of its own, joined to this one by a
    veth pair, that connects or serves when asked."""

    def __init__(self, link, ours, theirs):
        self.process = subprocess.Popen(["unshare", "--net", "python3", "-c", PEER], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        self.process.stdout.readline()
        pid = str(self.process.pid)
        there = ["nsenter", f"--net=/proc/{pid}/ns/net", "ip"]
        sh("ip", "link", "add", link, "type", "veth", "peer", "name", "eth0", "netns", pid)
        for address in ours:
            sh("ip", "addr", "add", address, "dev", link, *(["nodad"] if ":" in address else []))
        sh("ip", "link", "set", link, "up")
        for address in theirs:
            sh(*there, "addr", "add", address, "dev", "eth0", *(["nodad"] if ":" in address else []))
        sh(*there, "link", "set", "eth0", "up")
        sh(*there, "link", "set", "lo", "up")
        for address in ours:
            sh(*there, "route", "add", "default", "via", address.split("/")[0])

    def ask(self, *what):
        self.process.stdin.write(json.dumps(what) + "\n")
        self.process.stdin.flush()
        return json.loads(self.process.stdout.readline())

    def end(self):
        self.process.kill()
        self.process.wait()


def publish():
    """The container's ports on this machine, as Docker and Podman publish
    them: the destination is rewritten, and the packets are forwarded."""
    for family in ("ipv4", "ipv6"):
        with open(f"/proc/sys/net/{family}/{'ip_forward' if family == 'ipv4' else 'conf/all/forwarding'}", "w") as f:
            f.write("1")
    rules = "table inet published {\n"
    for chain, hook in (("prerouting", "prerouting"), ("output", "output")):
        rules += f" chain {chain} {{ type nat hook {hook} priority dstnat;\n"
        for port, inside in ((PORT, PORT), (MAPPED, INSIDE), (UNLISTED, PORT)):
            rules += f"  ip daddr {HOST4} tcp dport {port} dnat ip to {BOX4}:{inside}\n"
            rules += f"  ip6 daddr {HOST6} tcp dport {port} dnat ip6 to [{BOX6}]:{inside}\n"
        rules += " }\n"
    sh(NFT, "-f", "-", input=rules + "}\n")


class Gate:
    def __init__(self, binary, work):
        self.binary = binary
        self.run = os.path.join(work, "run")
        self.meminfo = os.path.join(work, "meminfo")
        self.log_path = os.path.join(work, "daemon.log")
        self.config = config = os.path.join(work, "desk-gate.toml")
        os.mkdir(self.run)
        os.chmod(self.run, 0o755)
        with open(config, "w") as f:
            f.write(
                f'ports = [{PORT}, {MAPPED}]\nsources = ["{V4}", "{V6}", "{FAR4}", "{FAR6}"]\nusers = ["{GATED_UID}"]\n'
                f"poll_seconds = {POLL}\nopen_ttl = {TTL}\ndrain_seconds = {DRAIN}\n"
                # The real kernel log is read; a real fault must not decide this test.
                "gpu_reset_cooldown_minutes = 0\nheartbeat_minutes = 0\n"
                "min_mem_available_mib = 1000\nmem_resume_margin_mib = 0\n"
            )
        self.env = dict(os.environ, DESK_GATE_RUN=self.run, DESK_GATE_CONFIG=config, DESK_GATE_MEMINFO=self.meminfo)
        self.memory(True)
        self.process = None

    def memory(self, plenty):
        with open(self.meminfo + ".tmp", "w") as f:
            f.write(f"MemAvailable: {4096000 if plenty else 1024} kB\n")
        os.rename(self.meminfo + ".tmp", self.meminfo)

    def cli(self, *argv):
        return subprocess.run([self.binary, *argv], env=self.env, capture_output=True, text=True)

    def start(self):
        # So that waiting for a state waits for this daemon's, not the last one's.
        try:
            os.remove(os.path.join(self.run, "state"))
        except FileNotFoundError:
            pass
        # Its own process group, so a test can signal the daemon and its
        # children together, as systemd's default KillMode does.
        self.process = subprocess.Popen([self.binary, "daemon"], env=self.env, stdout=open(self.log_path, "a"), stderr=subprocess.STDOUT, start_new_session=True)

    def state(self):
        try:
            with open(os.path.join(self.run, "state")) as f:
                return f.read().strip()
        except OSError:
            return ""

    def wait_state(self, prefix, seconds=6):
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            if self.state().startswith(prefix):
                return True
            time.sleep(0.05)
        return False

    def log(self):
        with open(self.log_path) as f:
            return f.read()


def refusals(gate):
    """{(client, port): (times, seconds since the last)} as the daemon tells
    a user who is nobody to it."""
    time.sleep(1.1)  # a reading is good for a second
    answer = ask_as(OTHER_UID, gate.run, {"cmd": "refusals"})
    now = time.time()
    return {(one.get("address", one.get("uid")), one["port"]): (one["times"], now - one["last"])
            for one in answer.get("refusals", {"refused": []})["refused"]}


def main():
    binary = sys.argv[1]
    sh("ip", "link", "set", "lo", "up")
    sh("ip", "addr", "add", f"{V4}/32", "dev", "lo")
    sh("ip", "-6", "addr", "add", f"{V6}/128", "dev", "lo", "nodad")
    work = tempfile.mkdtemp(prefix="desk-gate-netns.")
    gate = Gate(binary, work)
    server = Server()

    print("# the table, loaded blocked (no daemon yet)")
    loaded = gate.cli("load")
    check("nft accepts the ruleset", loaded.returncode == 0, loaded.stderr)
    check("a second load replaces the table", gate.cli("load").returncode == 0)
    check("a gated IPv4 address is refused", refused(connect(V4, "127.0.0.1")))
    check("a gated IPv6 address is refused", refused(connect(V6, "::1")))
    process, said = user_connect(GATED_UID)
    check("a gated user is refused", said == "ConnectionRefusedError", said)
    local = connect("127.0.0.1", "127.0.0.1")
    check("an address that isn't gated connects", isinstance(local, socket.socket), str(local))
    local6 = connect("::1", "::1")
    check("an IPv6 address that isn't gated connects", isinstance(local6, socket.socket), str(local6))
    other, said = user_connect(OTHER_UID)
    check("a user that isn't gated connects", said == "connected", said)
    refused_root = subprocess.run(
        ["setpriv", "--reuid=0", "--regid=0", "--clear-groups", "/usr/bin/env", "python3", "-c",
         "import os,sys; os.execve(sys.argv[1], [sys.argv[1], 'daemon'], os.environ)", binary],
        env=gate.env, capture_output=True, text=True)
    # Root in the namespace may not be able to read the binary under a private
    # home directory; then this says nothing either way.
    if "Permission denied" in refused_root.stderr:
        print("skip the daemon refuses to run as root (the binary is not readable by other users here)")
    else:
        check("the daemon refuses to run as root", refused_root.returncode == 1 and "not root" in refused_root.stderr, refused_root.stderr)

    print("# the daemon, allowing")
    with open(os.path.join(gate.run, "override"), "w") as f:
        f.write("allow 0\n")
    gate.start()
    check("the daemon starts and allows on the override", gate.wait_state("allowed "), gate.state() + gate.log())
    check("the state file reads 'allowed <since> override'", gate.state().split(" ", 2)[2:] == ["override"], gate.state())
    status = gate.cli("status")
    check("status reports it", status.returncode == 0 and "allowed since" in status.stdout and status.stdout.rstrip().endswith("- override"), status.stdout + status.stderr)
    c4 = connect(V4, "127.0.0.1")
    c6 = connect(V6, "::1")
    cu, said = user_connect(GATED_UID)
    check("open: the gated IPv4 address connects", isinstance(c4, socket.socket), str(c4))
    check("open: the gated IPv6 address connects", isinstance(c6, socket.socket), str(c6))
    check("open: the gated user connects", said == "connected", said)
    s4, s6 = server.end_of(c4), server.end_of(c6)
    time.sleep(TTL + 1.5)
    check("open: still open after the allow would have expired (it is renewed)", isinstance(connect(V4, "127.0.0.1"), socket.socket))

    print("# who may steer the daemon (SO_PEERCRED)")
    answer = ask_as(GATED_UID, gate.run, {"cmd": "override", "mode": "allow"})
    check("a gated user may not override", answer["ok"] is False and "gated user" in answer["error"], str(answer))
    answer = ask_as(GATED_UID, gate.run, {"cmd": "idle", "idle": True})
    check("a gated user's idle report is refused", answer["ok"] is False, str(answer))
    answer = ask_as(OTHER_UID, gate.run, {"cmd": "auto"})
    check("a user who is not at the desk may not override", answer["ok"] is False and "user at the desk" in answer["error"], str(answer))
    answer = ask_as(OTHER_UID, gate.run, {"cmd": "idle", "idle": True})
    check("their idle report is refused too", answer["ok"] is False, str(answer))
    answer = ask_as(GATED_UID, gate.run, {"cmd": "status"})
    check("anyone may ask for the status", answer["ok"] is True and answer["status"]["verdict"] == "allowed", str(answer))
    answer = ask_as(0, gate.run, {"cmd": "override", "mode": "allow"})
    check("root may override", answer["ok"] is True, str(answer))

    counted = refusals(gate)
    check("nobody is counted as refused while the gate has been open", counted == {}, str(counted))

    print("# a block: refused at once, cut after the drain")
    gate.memory(False)
    check("low memory blocks despite the allow override", gate.wait_state("blocked "), gate.state())
    blocked_at = time.monotonic()
    check("the reason is the memory floor", gate.state().endswith("available memory below 1000 MiB"), gate.state())
    check("blocked: a new connection from the gated IPv4 address is refused", refused(connect(V4, "127.0.0.1")))
    check("blocked: a new connection from the gated IPv6 address is refused", refused(connect(V6, "::1")))
    check("blocked: a new connection from the gated user is refused", user_connect(GATED_UID)[1] == "ConnectionRefusedError")
    check("draining: the established IPv4 connection still works", alive(c4, s4) and alive(s4, c4))
    refused(connect(V4, "127.0.0.1"))
    connect("127.0.0.1", "127.0.0.1")
    counted = refusals(gate)
    check("each refusal is counted, by client and port, and nobody else is",
          {client: times for client, (times, _) in counted.items()} == {(V4, PORT): 2, (V6, PORT): 1, (GATED_UID, PORT): 1}, str(counted))
    check("and dated", all(-1 <= ago <= 5 for _, ago in counted.values()), str(counted))
    check("draining: the established IPv6 connection still works", alive(c6, s6) and alive(s6, c6))
    check("draining: the gated user's established connection still works", user_says(cu, "peek") == "alive")
    time.sleep(max(0, blocked_at + DRAIN + POLL + 1.5 - time.monotonic()))
    check("after the drain the IPv4 connection is destroyed, client end, unprompted", dead_without_a_word(c4))
    check("after the drain the IPv4 connection is destroyed, server end, unprompted", dead_without_a_word(s4))
    check("after the drain the IPv6 connection is destroyed, both ends", dead_without_a_word(c6) and dead_without_a_word(s6))
    check("after the drain the gated user's connection is destroyed", user_says(cu, "peek") == "dead")
    check("nobody else's connection was touched", alive(local, server.end_of(local)) and alive(local6, server.end_of(local6)) and user_says(other, "send") == "alive")
    check("the daemon found nothing left open", "connection(s) open to the gated ports" not in gate.log(), gate.log())

    print("# fail closed: the daemon is killed while open")
    gate.memory(True)
    check("memory back: allowed again", gate.wait_state("allowed "), gate.state())
    time.sleep(POLL + 0.5)  # one more renewal, so the timings below start from a known point
    k4 = connect(V4, "127.0.0.1")
    k6 = connect(V6, "::1")
    ku, said = user_connect(GATED_UID)
    check("open again: all three connect", isinstance(k4, socket.socket) and isinstance(k6, socket.socket) and said == "connected")
    ks4, ks6 = server.end_of(k4), server.end_of(k6)
    gate.process.send_signal(signal.SIGKILL)
    gate.process.wait()
    killed_at = time.monotonic()
    check("just killed: still open (the allow has not expired yet)", isinstance(connect(V4, "127.0.0.1"), socket.socket))
    time.sleep(max(0, killed_at + TTL + 0.5 - time.monotonic()))
    check("allow expired: the gated IPv4 address is refused, with no daemon", refused(connect(V4, "127.0.0.1")))
    check("allow expired: the gated IPv6 address is refused", refused(connect(V6, "::1")))
    check("allow expired: the gated user is refused", user_connect(GATED_UID)[1] == "ConnectionRefusedError")
    check("allow expired: established connections are still draining", alive(k4, ks4) and alive(ks6, k6) and user_says(ku, "peek") == "alive")
    time.sleep(max(0, killed_at + TTL + DRAIN + 1 - time.monotonic()))
    check("drain expired: nothing was destroyed (there is no daemon to do it)", not dead_without_a_word(k4) and not dead_without_a_word(ks6))
    check("drain expired: the IPv4 client is reset when it sends", dies_on_send(k4))
    check("drain expired: the server is reset when it sends to the IPv6 client", dies_on_send(ks6))
    check("drain expired: the gated user is reset when it sends", user_says(ku, "send") == "dead")
    check("still nobody else's connection was touched", alive(local, server.end_of(local)) and alive(server.end_of(local6), local6) and user_says(other, "send") == "alive")
    check("ExecStopPost's `close` works on the table", gate.cli("close").returncode == 0)

    print("# `close` meets a table that is not this version's, then none")
    sh(NFT, "delete", "table", "inet", "desk_gate")
    sh(NFT, "add", "table", "inet", "desk_gate")
    sh(NFT, "add", "set", "inet", "desk_gate", "gated", "{ type ipv4_addr; }")
    closed = gate.cli("close")
    check("`close` succeeds against another version's table", closed.returncode == 0, closed.stderr)
    check("and says it reloaded it", "reloading it blocked" in closed.stderr, closed.stderr)
    listed = subprocess.run([NFT, "list", "table", "inet", "desk_gate"], capture_output=True, text=True)
    check("the table is this version's now", "set drain" in listed.stdout and "set gated4" in listed.stdout, listed.stdout)
    check("and the gated address is refused", refused(connect(V4, "127.0.0.1")))
    sh(NFT, "delete", "table", "inet", "desk_gate")
    closed = gate.cli("close")
    check("`close` succeeds with no table at all", closed.returncode == 0, closed.stderr)
    check("and leaves the gated address refused", refused(connect(V4, "127.0.0.1")))

    print("# the table is removed from under the daemon")
    gate.start()
    check("restarted: allowed", gate.wait_state("allowed "), gate.state())
    sh(NFT, "delete", "table", "inet", "desk_gate")
    time.sleep(POLL * 2 + 0.5)
    listed = subprocess.run([NFT, "list", "table", "inet", "desk_gate"], capture_output=True, text=True)
    check("the daemon reloads the table", listed.returncode == 0 and "reloading it blocked" in gate.log(), gate.log())
    check("and opens it again", "tcp timeout" in listed.stdout and isinstance(connect(V4, "127.0.0.1"), socket.socket), listed.stdout)

    print("# the sets that count are full: refusing does not depend on them")
    gate.memory(False)
    check("blocked for that", gate.wait_state("blocked "), gate.state())
    shown = sh(NFT, "list", "table", "inet", "desk_gate").stdout
    sh(NFT, "-f", "-", input="delete table inet desk_gate\n" + shown.replace("size 65535", "size 1"))
    refused(connect(V4, "127.0.0.1"))
    far_port = socket.socket()
    far_port.settimeout(3)
    far_port.bind((V4, 0))
    try:
        far_port.connect(("127.0.0.1", MAPPED))
        said = "connected"
    except OSError as error:
        said = type(error).__name__
    check("a client there is no room to count is refused", said == "ConnectionRefusedError" and refused(connect(V4, "127.0.0.1")), said)
    counted = refusals(gate)
    check("and only the first was counted", {key for key in counted if key[0] == V4} == {(V4, PORT)}, str(counted))
    check("the table is put back", gate.cli("load").returncode == 0)
    gate.memory(True)
    check("allowed after that again", gate.wait_state("allowed "), gate.state())

    print("# another client is gated while the daemon runs")
    sh("ip", "addr", "add", f"{LATER}/32", "dev", "lo")
    gate.memory(False)
    check("blocked again", gate.wait_state("blocked "), gate.state())
    time.sleep(DRAIN + POLL + 0.5)  # past the drain, so only the new client has time left
    later = connect(LATER, "127.0.0.1")
    check("an address nobody gated connects", isinstance(later, socket.socket), str(later))
    add = {"cmd": "add", "list": "sources", "value": LATER}
    with open(gate.config) as file:
        written = file.read()
    answer = ask_as(OTHER_UID, gate.run, add)
    check("a user who is not at the desk may not add a client", answer["ok"] is False, str(answer))
    answer = ask_as(GATED_UID, gate.run, add)
    check("nor may a gated user", answer["ok"] is False and "gated user" in answer["error"], str(answer))
    check("and it still connects", isinstance(connect(LATER, "127.0.0.1"), socket.socket))
    answer = ask_as(0, gate.run, add)
    added_at = time.monotonic()
    check("root may", answer["ok"] is True, str(answer))
    check("the new client is refused at once", refused(connect(LATER, "127.0.0.1")))
    check("the others still are", refused(connect(V4, "127.0.0.1")) and refused(connect(V6, "::1")))
    check("its established connection gets the drain time", alive(later, server.end_of(later)))
    time.sleep(max(0, added_at + DRAIN + POLL + 1.5 - time.monotonic()))
    check("and is then destroyed", dead_without_a_word(later))
    check("`load` knows the new client too", gate.cli("load").returncode == 0 and refused(connect(LATER, "127.0.0.1")))
    answer = ask_as(OTHER_UID, gate.run, dict(add, cmd="remove"))
    check("a user who is not at the desk may not remove it either", answer["ok"] is False, str(answer))
    answer = ask_as(0, gate.run, dict(add, cmd="remove"))
    check("root removes it, and it connects", answer["ok"] is True and isinstance(connect(LATER, "127.0.0.1"), socket.socket), str(answer))
    with open(gate.config) as file:
        check("the config file is as it was", file.read() == written, "")
    gate.memory(True)
    check("allowed again", gate.wait_state("allowed "), gate.state())
    check("the gate opens for the clients that are left", isinstance(connect(V4, "127.0.0.1"), socket.socket))

    print("# ports published for a container, reached from another machine")
    far = Peer("far", [f"{HOST4}/24", f"{HOST6}/64"], [f"{FAR4}/24", f"{STRANGER4}/24", f"{FAR6}/64"])
    box = Peer("box", ["203.0.113.1/24", "2001:db8:2::1/64"], [f"{BOX4}/24", f"{BOX6}/64"])
    box.ask("serve", PORT)
    box.ask("serve", INSIDE)
    publish()
    check("open: the gated machine reaches the container over IPv4", far.ask("connect", "far4", FAR4, HOST4, PORT) == "connected")
    check("open: and over IPv6", far.ask("connect", "far6", FAR6, HOST6, PORT) == "connected")
    check("open: and at a port mapped to another", far.ask("connect", "mapped", FAR4, HOST4, MAPPED) == "connected")
    check("a machine that isn't gated connects", far.ask("connect", "stranger", STRANGER4, HOST4, PORT) == "connected")
    check("and so does the gated one at a port that isn't listed", far.ask("connect", "unlisted", FAR4, HOST4, UNLISTED) == "connected")
    gate.memory(False)
    check("blocked", gate.wait_state("blocked "), gate.state())
    blocked_at = time.monotonic()
    for what, to in (("the gated machine is refused over IPv4", (FAR4, HOST4, PORT)),
                     ("and over IPv6", (FAR6, HOST6, PORT)),
                     ("and at a port mapped to another", (FAR4, HOST4, MAPPED))):
        said = far.ask("connect", "x", *to)
        check(f"blocked: {what}", said == "ConnectionRefusedError", said)
    said = far.ask("connect", "x", STRANGER4, HOST4, PORT)
    check("blocked: a machine that isn't gated still connects", said == "connected", said)
    said = far.ask("connect", "x", FAR4, HOST4, UNLISTED)
    check("blocked: the gated one still does at a port that isn't listed", said == "connected", said)
    said = far.ask("connect", "x", FAR4, BOX4, PORT)
    check("blocked: what this machine only routes is left alone", said == "connected", said)
    said = as_user(GATED_UID, "connect", str(MAPPED), HOST4).stdout.readline().strip()
    check("blocked: a gated user is refused at a mapped port", said == "ConnectionRefusedError", said)
    said = as_user(OTHER_UID, "connect", str(MAPPED), HOST4).stdout.readline().strip()
    check("blocked: another user is not", said == "connected", said)
    counted = refusals(gate)
    check("the refusals are counted at the port that was asked for",
          {client: times for client, (times, _) in counted.items() if client[0] in (FAR4, FAR6, GATED_UID, STRANGER4)}
          == {(FAR4, PORT): 1, (FAR6, PORT): 1, (FAR4, MAPPED): 1, (GATED_UID, MAPPED): 1}, str(counted))
    check("draining: the established connections still work", all(far.ask("echoes", name) for name in ("far4", "far6", "mapped")))
    time.sleep(max(0, blocked_at + DRAIN + POLL + 1.5 - time.monotonic()))
    check("after the drain they are cut", not any(far.ask("echoes", name) for name in ("far4", "far6", "mapped")))
    check("and nobody else's are", far.ask("echoes", "stranger") and far.ask("echoes", "unlisted"))
    far.end()
    box.end()
    sh(NFT, "delete", "table", "inet", "published")
    gate.memory(True)
    check("allowed after that", gate.wait_state("allowed "), gate.state())

    print("# stopping")
    t4 = connect(V4, "127.0.0.1")
    gate.process.send_signal(signal.SIGTERM)
    check("the daemon exits cleanly on SIGTERM", gate.process.wait(timeout=5) == 0)
    check("the state file reads 'blocked <since> watcher stopped'", gate.state().startswith("blocked ") and gate.state().endswith(" watcher stopped"), gate.state())
    check("stopped: a new connection is refused at once", refused(connect(V4, "127.0.0.1")))
    check("stopped: an established one keeps its drain time", isinstance(t4, socket.socket) and alive(t4, server.end_of(t4)))
    stopped = gate.cli("status")
    check("status says the watcher is not running", stopped.returncode == 1 and "watcher not running; clients blocked" in stopped.stdout, stopped.stdout)

    print("# readiness: systemd is told once the table is loaded, not before")
    sh(NFT, "delete", "table", "inet", "desk_gate")
    notify_path = os.path.join(work, "notify")
    notify = socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM)
    notify.bind(notify_path)
    notify.settimeout(6)
    gate.env["NOTIFY_SOCKET"] = notify_path
    gate.start()
    try:
        said = notify.recv(256).decode()
    except OSError as error:
        said = repr(error)
    listed = subprocess.run([NFT, "list", "table", "inet", "desk_gate"], capture_output=True, text=True)
    check("the daemon says READY=1", said == "READY=1", said)
    check("ready: the table is loaded", listed.returncode == 0, listed.stderr)
    check("ready: the first verdict is in the state file", gate.state() != "", gate.state())
    ready = gate.cli("status")
    check("ready: the socket answers", ready.returncode == 0, ready.stdout + ready.stderr)

    def stopped_cleanly(how):
        check(f"{how}: the daemon exits cleanly", gate.process.wait(timeout=10) == 0)
        check(f"{how}: no failed update is logged", "could not be updated" not in gate.log().split("# mark\n")[-1], gate.log())
        check(f"{how}: the state file reads 'watcher stopped'", gate.state().startswith("blocked ") and gate.state().endswith(" watcher stopped"), gate.state())
        opened = subprocess.run([NFT, "list", "set", "inet", "desk_gate", "open"], capture_output=True, text=True)
        check(f"{how}: the table is there and shut", opened.returncode == 0 and "elements" not in opened.stdout, opened.stdout + opened.stderr)
        check(f"{how}: a new connection is refused", refused(connect(V4, "127.0.0.1")))

    def mark():
        with open(gate.log_path, "a") as f:
            f.write("# mark\n")

    print("# a stop in the middle of a firewall update")
    slow, started = slow_nft(work)
    check("allowed, and renewing every second", gate.wait_state("allowed "), gate.state())
    mark()
    open(slow, "w").close()
    check("an update is under way", wait_for(started))
    # systemd's default: the stop signal goes to every process of the unit.
    os.killpg(gate.process.pid, signal.SIGTERM)
    os.remove(slow)
    try:
        said = notify.recv(256).decode()
    except OSError as error:
        said = repr(error)
    check("the daemon says STOPPING=1", said == "STOPPING=1", said)
    stopped_cleanly("signalled with its children")

    gate.start()
    notify.recv(256)
    check("restarted: allowed", gate.wait_state("allowed "), gate.state())
    mark()
    os.remove(started)
    open(slow, "w").close()
    check("an update is under way again", wait_for(started))
    # The unit's KillMode=mixed: only the daemon itself is signalled.
    gate.process.send_signal(signal.SIGTERM)
    stopped_cleanly("signalled alone")
    os.remove(slow)
    notify.close()

    print("# the daemon's log")
    print(gate.log())
    shutil.rmtree(work, ignore_errors=True)
    if failures:
        print(f"{len(failures)} FAILED:")
        for failure in failures:
            print("  " + failure)
        sys.exit(1)
    print("all passed")


main()
