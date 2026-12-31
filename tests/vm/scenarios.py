"""What a release must do on a real desktop. The same list for every guest:
what differs between them is behind the Guest class."""

import json
import os
import re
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
    def __init__(self, guest, package, version, previous, app=None, work=None):
        self.guest, self.vm = guest, guest.vm
        self.package, self.version, self.previous = package, version, previous
        self.app_package, self.work = app, work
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

    def all(self, only=()):
        scenarios = (self.installs, self.locks, self.idles, self.overrides, self.settings, self.memory,
                     self.containers, self.app, self.fails_closed,
                     self.reboots, self.uninstalls, self.upgrades)
        for scenario in scenarios:
            if only and scenario.__name__ not in only:
                continue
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
        # A guest that has just started may take a moment to answer.
        self.check("before it, the client gets in", wait_until(self.vm.gated_in, 30))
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

    def settings(self):
        """Settings changed while the daemon runs"""
        self.in_use()
        before = self.guest.daemon_pid()
        self.check("a client nobody listed gets in", self.vm.ungated_in())
        self.vm.run(f"desk-gate config add sources {machine.UNGATED}")
        refused = wait_until(lambda: not self.vm.ungated_in(), AT_ONCE)
        self.check("added: refused at once", refused)
        self.check("the client of the config file still is", not self.vm.gated_in())
        self.guest.lock()
        self.check("locked: it is let in", wait_until(self.vm.ungated_in, AT_ONCE))
        self.guest.unlock()
        self.check("unlocked: refused", wait_until(lambda: not self.vm.ungated_in(), AT_ONCE))
        denied = self.guest.gated_user_command("desk-gate config add ports 9")
        self.check("a gated account may change nothing", denied.returncode != 0, denied.stdout + denied.stderr)
        if not self.guest.gates_accounts:
            refused = self.vm.try_run("desk-gate config add users gated")
            self.check("a user can't be added where none is gated",
                       refused.returncode != 0 and "can't be gated" in refused.stderr, refused.stdout + refused.stderr)
        self.vm.run("desk-gate config set idle_minutes 5")
        self.check("the change is in the config file, under what was there",
                   self.guest.config() != CONFIG and "idle_minutes = 5" in self.guest.config(), self.guest.config())
        self.vm.run("desk-gate config set idle_minutes 1")
        self.vm.run(f"desk-gate config remove sources {machine.UNGATED}")
        self.check("removed: it gets in again", wait_until(self.vm.ungated_in, AT_ONCE))
        self.check("the daemon was not restarted", self.guest.daemon_pid() == before)
        self.check("all put back, the config file reads as it did", self.guest.config() == CONFIG, self.guest.config())

    def memory(self):
        """The memory floor: too high, off, and the machine's own"""
        def floor(value):
            self.vm.run(f"desk-gate config set min_mem_available_mib {value}")

        self.in_use()
        self.guest.lock()
        self.becomes("locked: let in", True, AT_ONCE)
        floor(65536)  # more than any guest has
        self.becomes("a floor above what is available: refused although locked", False, AT_ONCE)
        self.check("the reason is the floor", self.reason() == "available memory below 65536 MiB", self.reason())
        floor(0)
        self.becomes("a floor of 0 is off: let in at once", True, AT_ONCE)
        floor("default")
        said = self.vm.run("desk-gate config get min_mem_available_mib")
        probed = re.search(r"installed memory: (\d+) MiB \(automatic floor: (\d+) MiB\)", self.vm.run("desk-gate probe"))
        expected = probed and min(max((int(probed[1]) + 2048) // 4096, 2), 8) * 1024
        self.check("the default follows from the installed memory",
                   probed and said == probed[2] == str(expected), f"{said}, {probed and probed[0]}")
        print(f"     ({probed and probed[0]})", flush=True)
        self.check("and no number is left in the file", "#min_mem_available_mib" in self.guest.config(), self.guest.config())
        floor(256)
        self.check("put back, the config file reads as it did", self.guest.config() == CONFIG, self.guest.config())
        self.guest.unlock()
        self.becomes("unlocked: refused", False, AT_ONCE)

    def containers(self):
        """The service in a container, with its port published"""
        if not self.guest.engine:
            print("     (no container engine in this guest)", flush=True)
            return
        self.guest.serve_from_container()
        try:
            self.check("a client that isn't listed gets in", wait_until(self.vm.ungated_in, 30))
            self.in_use()
            self.becomes("in use: the gated client is refused", False, AT_ONCE)
            self.vm.run("desk-gate allow")
            self.becomes("allowed: it is let in", True, AT_ONCE)
            held, other = Held(self.vm.gated_port), Held(self.vm.ungated_port)
            self.check("a connection is open", held.echoes() and other.echoes())
            self.vm.run("desk-gate auto")
            self.becomes("in use again: a new connection is refused", False, AT_ONCE)
            self.check("the open one drains", held.echoes())
            time.sleep(DRAIN + POLL + 2)
            self.check("after the drain time it is cut", not held.echoes())
            self.check("the unlisted client's is not", other.echoes())
        finally:
            self.guest.serve_from_the_machine()

    def picture(self, name):
        """Keeps a picture of the screen, for a person to look at."""
        if self.work:
            self.vm.screenshot(os.path.join(self.work, f"{name}.png"))

    def app(self):
        """The tray app"""
        guest = self.guest
        if not (self.app_package or guest.has_app):
            print("SKIPPED: the tray app's package is not there (`mise run dist-app`)", flush=True)
            return
        self.in_use()
        if self.app_package:
            guest.install_app(self.app_package)
            self.in_use()  # it can take longer than idle_minutes
        self.becomes("installed: still refused", False, AT_ONCE)
        time.sleep(10)  # a desktop takes a few seconds to notice a new menu entry
        guest.open_app()
        self.check("it opens from the desktop's own search", wait_until(guest.app_pid, 15))
        time.sleep(4)  # the window draws, and takes the keyboard
        self.picture("app-open")
        # By keyboard, in the order the window has them: Allow, Automatic, Block.
        self.vm.press("tab")
        self.vm.press("spc")
        self.becomes("Allow in the window: let in with the desk in use", True, AT_ONCE)
        self.check("for the half hour it offers", "override until" in self.reason(), self.reason())
        self.picture("app-allowed")
        self.vm.press("tab")
        self.vm.press("spc")
        self.becomes("Automatic in the window: refused again", False, AT_ONCE)
        self.edits_in_the_app()
        if guest.has_app:
            print("note: here the icon in the tray and its menu are not tried", flush=True)
            guest.quit_app()
            self.starts_at_login()
            return
        tray = guest.in_tray()
        if tray is None:
            print("note: this desktop has no tray, so there is no icon", flush=True)
        else:
            self.check("its icon is in the tray", tray)
        guest.choose("Allow for 30 minutes")
        self.becomes("Allow in the tray's menu: let in", True, AT_ONCE)
        guest.choose("Back to automatic")
        self.becomes("Back to automatic: refused", False, AT_ONCE)
        guest.lock()
        guest.choose("Block until I say")
        self.becomes("Block: refused although locked", False, AT_ONCE)
        guest.choose("Back to automatic")
        self.becomes("automatic again: let in", True, AT_ONCE)
        guest.unlock()
        guest.choose("Quit")
        self.check("Quit ends it", wait_until(lambda: not guest.app_pid(), 5))
        self.starts_at_login()
        guest.remove_app()
        self.check("removed, it leaves desk-gate running", not guest.app_installed() and self.status().get("running"))

    def edits_in_the_app(self):
        """Gates a client in the window and takes it out again. The focus is on Automatic."""
        guest = self.guest
        self.check("before: a client nobody listed gets in", self.vm.ungated_in())
        for _ in range(7):  # Block, the five lengths, and the row that leads to the page
            self.vm.press("tab")
        self.vm.press("spc")
        time.sleep(1)
        self.vm.press("tab")  # from Back to the field
        for letter in machine.UNGATED:
            self.vm.press("dot" if letter == "." else letter)
        self.vm.press("ret")
        self.check("added in the window: refused at once",
                   wait_until(lambda: not self.vm.ungated_in(), AT_ONCE))
        self.picture("app-added")
        for _ in range(3):  # Add, the button of the config file's own client, and this one's
            self.vm.press("tab")
        self.vm.press("spc")
        self.check("removed in the window: it gets in", wait_until(self.vm.ungated_in, AT_ONCE))
        self.check("the config file reads as it did", guest.config() == CONFIG, guest.config())
        self.picture("app-removed")

    def starts_at_login(self):
        """Logs in anew, turns starting at login off in the window, and logs in once more."""
        guest = self.guest
        guest.log_in_anew()
        self.check("it starts by itself at login", wait_until(guest.app_pid, 60))
        time.sleep(4)
        self.picture("app-at-login")
        guest.open_app()
        time.sleep(4)
        for _ in range(11):  # the switch, the five lengths, and the three rows; the last is Settings
            self.vm.press("tab")
        self.vm.press("spc")
        time.sleep(1)
        self.vm.press("tab")  # from Back to the tick box
        self.vm.press("spc")
        time.sleep(1)
        self.picture("app-login-off")
        guest.quit_app()
        guest.log_in_anew()
        time.sleep(30)  # longer than it took above
        self.check("turned off in the window, it does not", not guest.app_pid())
        self.in_use()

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
        stopped = wait_until(lambda: not self.guest.agent_pid(), 30)
        self.check("the session's agent stopped after uninstall", stopped)
        # Between two tries it has no process either, so ask systemd as well.
        state = self.guest.agent_state()
        self.check("systemd does not try to start it again", state != "auto-restart", state)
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
        # Not one left over from the install that was just removed.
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
