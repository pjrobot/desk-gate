"""What a release must do on a real desktop. The same list for every guest:
what differs between them is behind the Guest class."""

import json
import time

import machine
from machine import GuestError, Held, wait_until

POLL, TTL, DRAIN = 5, 20, 12
CONFIG = f"""ports = [{machine.PORT}]
sources = ["{machine.GATED}"]
users = ["gated"]
idle_minutes = 1
poll_seconds = {POLL}
open_ttl = {TTL}
drain_seconds = {DRAIN}
min_mem_available_mib = 256
mem_resume_margin_mib = 64"""
# A lock, an unlock or input wakes the daemon at once. Well under POLL, so that
# a change noticed only by polling fails.
AT_ONCE = 3


class Run:
    def __init__(self, guest, package, version, previous):
        self.guest, self.vm = guest, guest.vm
        self.package, self.version, self.previous = package, version, previous
        self.failures = []

    def check(self, what, ok, detail=""):
        print(("ok   " if ok else "FAIL ") + what + (f"  [{detail}]" if detail and not ok else ""), flush=True)
        if not ok:
            self.failures.append(what)

    def status(self):
        try:
            return json.loads(self.vm.try_run("desk-gate status --json").stdout)
        except ValueError:
            return {}

    def reason(self):
        return str(self.status().get("reason"))

    def becomes(self, what, let_in, seconds):
        """Checks that the gated client is let in, or refused, within `seconds`."""
        ok = wait_until(lambda: self.vm.gated_in() == let_in, seconds)
        self.check(what, ok, "" if ok else f"after {seconds} s: {self.status()}")

    def in_use(self):
        self.guest.in_use()
        if not wait_until(lambda: "in use" in self.reason(), 10):
            raise GuestError(f"the daemon does not see the desk in use: {self.status()}")

    def firewall_untouched(self):
        if self.guest.firewall_check:  # not every distribution turns one on
            self.check("the machine's own firewall is still on", self.guest.firewall_on())

    def all(self):
        for scenario in (self.installs, self.locks, self.idles, self.overrides, self.fails_closed,
                         self.reboots, self.uninstalls, self.upgrades):
            print(f"\n{scenario.__doc__}", flush=True)
            began = time.monotonic()
            try:
                scenario()
            except GuestError as error:
                self.check(f"{scenario.__name__}: it could be carried out", False, str(error))
            print(f"     ({time.monotonic() - began:.0f} s)", flush=True)
        return self.failures

    def installs(self):
        """A first install"""
        self.check("before it, the client gets in", self.vm.gated_in())
        self.guest.install(self.package)
        said = self.vm.run("desk-gate --version")
        self.check(f"the program is {self.version}", said == f"desk-gate {self.version}", said)
        self.check("nothing is started by the install", not self.status().get("running"))
        self.guest.configure(CONFIG)
        self.guest.start()
        self.in_use()
        self.becomes("with the desk in use, the gated client is refused", False, AT_ONCE)
        self.check("a client that isn't listed gets in", self.vm.ungated_in())
        if self.guest.gates_accounts:
            self.check("a gated local account is refused", not self.guest.local_client("gated"))
            self.check("the desk's own account gets in", self.guest.local_client(self.guest.user))

    def locks(self):
        """Lock and unlock, with the keyboard"""
        self.in_use()
        self.guest.lock()
        self.becomes("locked: the client is let in at once", True, AT_ONCE)
        self.check("the reason is the lock", self.reason() == "session locked", self.reason())
        if self.guest.gates_accounts:
            self.check("so is the gated local account", self.guest.local_client("gated"))
        open_since_lock = Held(self.vm.gated_port)
        other = Held(self.vm.ungated_port)
        self.check("a connection is open", open_since_lock.echoes() and other.echoes())
        self.guest.unlock()
        unlocked = time.monotonic()
        self.becomes("unlocked: a new connection is refused at once", False, AT_ONCE)
        self.check("the open one still works", open_since_lock.echoes())
        time.sleep(max(0, unlocked + DRAIN / 2 - time.monotonic()))
        self.check("and still does half way through the drain", open_since_lock.echoes())
        cut = wait_until(lambda: not open_since_lock.echoes(), DRAIN + POLL)
        self.check("it is cut after the drain", cut)
        self.check("the unlisted client's connection is not", other.echoes())
        open_since_lock.close()
        other.close()

    def idles(self):
        """Idle, and back"""
        self.in_use()
        self.guest.touch()
        time.sleep(40)
        self.check("not idle yet: the client is refused", not self.vm.gated_in(), self.reason())
        self.becomes("after a minute without input it is let in", True, 20 + POLL + 5)
        self.check("the reason is idleness", self.reason() == "idle for 1+ min", self.reason())
        self.check("the screen did not lock by itself", not self.guest.locked())
        self.guest.touch()
        self.becomes("one key press: refused at once", False, AT_ONCE)

    def overrides(self):
        """allow, block and auto"""
        self.in_use()
        self.vm.run("desk-gate allow 5min")
        self.becomes("allow: let in with the desk in use", True, AT_ONCE)
        self.vm.run("desk-gate auto")
        self.becomes("auto: refused again", False, AT_ONCE)
        denied = self.guest.gated_user_command("desk-gate allow")
        self.check("a gated account may not allow itself in",
                   denied.returncode != 0 and not self.vm.gated_in(), denied.stdout + denied.stderr)
        self.guest.lock()
        self.becomes("locked: let in", True, AT_ONCE)
        self.vm.run("desk-gate block")
        self.becomes("block: refused although locked", False, AT_ONCE)
        self.vm.run("desk-gate auto")
        self.becomes("auto: let in again", True, AT_ONCE)

    def fails_closed(self):
        """A daemon that dies or hangs"""
        self.in_use()
        self.guest.lock()
        self.becomes("locked: let in", True, AT_ONCE)
        before = self.guest.daemon_pid()
        self.guest.signal_daemon("KILL")
        self.becomes("killed: the gate shuts", False, AT_ONCE)
        self.becomes("the service comes back and lets the client in", True, 20)
        self.check("it is a new process", self.guest.daemon_pid() not in (0, before))
        if not self.guest.shuts_when_frozen:
            print("note: a frozen daemon is not tried: here the gate would stay open", flush=True)
            return
        self.guest.signal_daemon("STOP")
        try:
            self.becomes("hung: the gate shuts when the allow runs out", False, TTL + 3)
        finally:
            self.guest.signal_daemon("CONT")
        self.becomes("going again: let in", True, POLL + AT_ONCE)

    def reboots(self):
        """A reboot"""
        self.guest.reboot_to_login_screen()
        up = wait_until(lambda: self.status().get("running"), 30)
        self.check("the service started by itself", up)
        self.becomes("at the login screen the client is let in", True, POLL + AT_ONCE)
        self.check("the reason is that nobody is logged in", self.reason() == "no graphical session", self.reason())
        self.firewall_untouched()
        self.guest.log_in()
        self.becomes("logged in: refused", False, POLL + AT_ONCE)

    def uninstalls(self):
        """Uninstall"""
        self.in_use()
        self.guest.remove()
        left = self.guest.left_behind()
        self.check("nothing is left behind", not left, ", ".join(left))
        if self.guest.agent_pid():
            print("note: the session's agent goes on running, to no effect, until logout", flush=True)
        self.check("the config is kept", self.guest.config() == CONFIG)
        self.check("the client gets in, desk in use or not", self.vm.gated_in())
        self.firewall_untouched()

    def upgrades(self):
        """An upgrade from the previous release"""
        if not self.previous:
            print("SKIPPED: no previous release was given (--previous)", flush=True)
            return
        self.guest.install(self.previous)
        self.guest.start()
        # The agent of the install that was just removed is still running.
        self.guest.restart_agent()
        self.in_use()
        old = self.vm.run("desk-gate --version")
        self.check("the old version runs", self.status().get("running") and old != f"desk-gate {self.version}", old)
        before, old_agent = self.guest.daemon_pid(), self.guest.agent_pid()
        self.check("and so does its agent", old_agent and self.guest.agent_is_installed_program())
        self.guest.install(self.package)
        said = self.vm.run("desk-gate --version")
        self.check(f"the program is {self.version}", said == f"desk-gate {self.version}", said)
        if hasattr(self.guest, "products"):
            # Windows can keep two versions side by side, and removing one
            # would then take the service from the other.
            products = self.guest.products()
            self.check("it is installed once, not beside the old version", len(products) == 1, str(products))
        restarted = wait_until(lambda: self.guest.daemon_pid() not in (0, before), 15)
        self.check("the daemon was restarted", restarted)
        replaced = wait_until(lambda: self.guest.agent_pid() not in (0, old_agent)
                              and self.guest.agent_is_installed_program(), 30)
        self.check("the agent is replaced by the new version's", replaced)
        self.check("the config is untouched", self.guest.config() == CONFIG)
        self.in_use()
        self.becomes("in use: refused", False, AT_ONCE)
        self.guest.lock()
        self.becomes("locked: let in at once", True, AT_ONCE)
