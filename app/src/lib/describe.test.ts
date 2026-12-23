import { expect, it, describe as suite } from "vitest";
import sent from "../../fixtures/app-state.json" with { type: "json" };
import reasons from "../../fixtures/reasons.json" with { type: "json" };
import { describe, describeChange, parseClients } from "./describe.ts";
import type { Zone } from "./format.ts";
import type { AppState, Gate, Status } from "./protocol.ts";
import { GATES, NOW, SCENE_NAMES, scene } from "./scenes.ts";

const UTC: Zone = { locale: "en-GB", timeZone: "UTC" };
const view = (gate: Gate | null, now = NOW) => describe(gate, now, UTC);

function withStatus(change: Partial<Status>): Gate {
  return { ...GATES.in_use, status: { ...GATES.in_use.status, ...change } };
}

suite("a verdict", () => {
  it("says the desk is in use, for how long, and offers the overrides", () => {
    expect(view(GATES.in_use)).toEqual({
      icon: "blocked",
      tone: "blocked",
      headline: "Clients are blocked",
      explanation: "The desktop is in use (session 3).",
      duration: "Blocked for 12 minutes, since 18:08",
      override: null,
      safety: null,
      gated: { addresses: ["192.0.2.10", "2001:db8::10"], users: ["ci-runner"] },
      help: null,
      canOverride: true,
      canGoAutomatic: false,
      statusLine:
        "desk-gate: clients (192.0.2.10 2001:db8::10 ci-runner) blocked since Mon 18:08 - session 3 in use",
    });
  });

  it.each([
    [GATES.locked, "Clients are allowed", "The session is locked."],
    [GATES.idle, "Clients are allowed", "The desktop has been idle for 10 minutes or more."],
    [GATES.background, "Clients are allowed", "Session 3 is not the one on screen."],
    [GATES.no_session, "Clients are allowed", "Nobody is logged in to a graphical session."],
    [
      GATES.session_unreadable,
      "Clients are blocked",
      "The daemon could not read the session's state, so it blocks to be safe.",
    ],
    [
      GATES.stopped,
      "Clients are blocked",
      "The daemon has stopped, and closed the gate as it went.",
    ],
    [GATES.unknown_reason, "Clients are blocked", "a reason from a newer daemon"],
  ])("explains %#", (gate, headline, explanation) => {
    const shown = view(gate);
    expect(shown.headline).toBe(headline);
    expect(shown.explanation).toBe(explanation);
    expect(shown.tone).toBe(gate.status.verdict);
    expect(shown.safety).toBeNull();
    expect(shown.override).toBeNull();
    expect(shown.canGoAutomatic).toBe(false);
  });

  it("words how long it has held for a moment, an afternoon and days", () => {
    expect(view(GATES.locked).duration).toBe("Allowed for less than a minute, since 18:19");
    expect(view(GATES.idle).duration).toBe("Allowed for 1 hour 35 minutes, since 16:45");
    expect(view(GATES.no_session).duration).toBe("Allowed for 3 days, since Fri 18:20");
  });

  it("does not count backwards when the daemon's clock is ahead of the app's", () => {
    expect(view(withStatus({ since: NOW + 30 })).duration).toBe(
      "Blocked for less than a minute, since 18:20",
    );
  });

  it("has something to say for every reason the daemon can give", () => {
    for (const { verdict, reason } of reasons) {
      const shown = view(withStatus({ verdict, reason }));
      expect(shown.explanation, reason).not.toBe("");
      expect(shown.help, reason).toBeNull();
      expect(shown.canOverride, reason).toBe(true);
      if (reason !== "a reason from a newer daemon") {
        expect(shown.explanation, reason).not.toBe(reason);
      }
    }
  });
});

suite("an override", () => {
  it("says which way, until when and how long is left", () => {
    const shown = view(GATES.override_allow);
    expect(shown.icon).toBe("override_allow");
    expect(shown.headline).toBe("Clients are allowed");
    expect(shown.explanation).toBe(
      "An override is letting clients in, whether or not the desk is in use.",
    );
    expect(shown.override).toEqual({
      mode: "allow",
      text: "Clients are allowed until 19:02",
      left: "42 minutes left",
      waiting: false,
    });
    expect(shown.canGoAutomatic).toBe(true);
  });

  it("counts down as time passes", () => {
    expect(view(GATES.override_allow, NOW + 41 * 60 + 30).override?.left).toBe(
      "less than a minute left",
    );
    expect(view(GATES.override_allow, NOW + 43 * 60).override?.left).toBe("ending now");
  });

  it("without an end lasts until the person says", () => {
    expect(view(GATES.override_allow_open).override).toEqual({
      mode: "allow",
      text: "Clients are allowed until you say otherwise",
      left: null,
      waiting: false,
    });
    const block = view(GATES.override_block);
    expect(block.icon).toBe("override_block");
    expect(block.explanation).toBe(
      "An override is keeping clients out, even while the desk is free.",
    );
    expect(block.override?.text).toBe("Clients are blocked until you say otherwise");
  });

  it("names the day when it ends on another one", () => {
    const long = withStatus({
      verdict: "allowed",
      reason: "override until 18:20",
      override: { mode: "allow", until: NOW + 2 * 86_400 },
    });
    expect(view(long).override).toMatchObject({
      text: "Clients are allowed until Wed 18:20",
      left: "2 days left",
    });
  });

  it("from a daemon that gives only a time of day ends at the next such time", () => {
    expect(view(GATES.override_legacy).override).toEqual({
      mode: "allow",
      text: "Clients are allowed until 19:02",
      left: "42 minutes left",
      waiting: false,
    });
    const tomorrow = withStatus({ verdict: "blocked", reason: "override until 09:00" });
    expect(view(tomorrow).override).toMatchObject({
      mode: "block",
      text: "Clients are blocked until tomorrow 09:00",
    });
  });

  it("takes the status's word over the reason's", () => {
    const shown = view(
      withStatus({
        verdict: "allowed",
        reason: "override until 19:02",
        override: { mode: "allow", until: NOW + 6 * 3600 },
      }),
    );
    expect(shown.override?.text).toBe("Clients are allowed until tomorrow 00:20");
  });
});

suite("a safety rule", () => {
  it("is told apart from an ordinary block", () => {
    for (const gate of [GATES.memory_low, GATES.memory_unreadable, GATES.gpu_cooldown]) {
      const shown = view(gate);
      expect(shown.icon).toBe("safety");
      expect(shown.tone).toBe("safety");
      expect(shown.headline).toBe("Clients are blocked by a safety rule");
    }
  });

  it("says that an allow would not get past it", () => {
    const shown = view(GATES.memory_low);
    expect(shown.explanation).toBe("Available memory is below the floor of 8192 MiB.");
    expect(shown.safety).toEqual({
      title: "Safety rules come first",
      body: "The memory floor and the GPU cooldown come before any override, so an allow will not open the gate while this lasts.",
    });
    expect(shown.override).toBeNull();
    // An older daemon may be holding an override it cannot report.
    expect(shown.canGoAutomatic).toBe(true);
  });

  it("gives the cooldown's times", () => {
    expect(view(GATES.gpu_cooldown).explanation).toBe(
      "The GPU was reset at 18:08. Clients stay out until 18:38 (19 minutes left), and a new fault extends that.",
    );
    expect(view(withStatus({ reason: "GPU reset cooldown" })).explanation).toBe(
      "The GPU was reset recently. Clients stay out until the cooldown ends.",
    );
  });

  it("explains an allow that is waiting behind it", () => {
    const shown = view(GATES.gpu_cooldown_waiting);
    expect(shown.headline).toBe("Clients are blocked by a safety rule");
    expect(shown.override).toEqual({
      mode: "allow",
      text: "An allow is set until 22:20",
      left: "4 hours left",
      waiting: true,
    });
    expect(shown.safety).toEqual({
      title: "Your allow is waiting",
      body: "The memory floor and the GPU cooldown come before any override. Clients are let in when this clears, if the allow has not run out by then.",
    });
  });

  it("does not call a block held with it waiting", () => {
    const shown = view(
      withStatus({ reason: "available memory below 8192 MiB", override: { mode: "block" } }),
    );
    expect(shown.override).toMatchObject({ waiting: false, text: /^Clients are blocked/ });
    expect(shown.safety?.title).toBe("Safety rules come first");
  });
});

suite("no verdict", () => {
  it("before the first answer says only that it is asking", () => {
    const shown = view(null);
    expect(shown.headline).toBe("Asking the daemon…");
    expect(shown.canOverride).toBe(false);
    expect(shown.help).toBeNull();
    expect(shown.gated).toBeNull();
  });

  it("says how to start a daemon that is not running", () => {
    const shown = view(GATES.not_running);
    expect(shown.icon).toBe("unreachable");
    expect(shown.tone).toBe("unknown");
    expect(shown.headline).toBe("The desk-gate daemon is not running");
    expect(shown.help?.steps.map((step) => step.command)).toEqual([
      "sudo systemctl start desk-gate",
      "journalctl -u desk-gate -e",
      "/run/desk-gate/desk-gate.sock",
    ]);
    expect(shown.duration).toBeNull();
    expect(shown.canOverride).toBe(false);
    expect(shown.canGoAutomatic).toBe(false);
    expect(shown.statusLine).toMatch(/^desk-gate: watcher not running; clients blocked/);
  });

  it("says what to check when the socket may not be opened", () => {
    const shown = view(GATES.not_permitted);
    expect(shown.headline).toBe("This account may not reach the daemon");
    expect(shown.help?.steps[0]?.command).toBe("ls -l /run/desk-gate/desk-gate.sock");
    expect(shown.canOverride).toBe(false);
  });

  it("passes on what went wrong when the daemon does not answer", () => {
    const shown = view(GATES.failed);
    expect(shown.headline).toBe("The daemon is not answering");
    expect(shown.help?.detail).toBe("the daemon did not answer in time");
  });

  it("knows a daemon that has only just started", () => {
    const shown = view(GATES.starting);
    expect(shown.headline).toBe("The daemon is starting");
    expect(shown.help).toEqual({ steps: [], detail: "no state yet" });
  });

  it("shows any other refusal as the daemon worded it", () => {
    const shown = view({
      kind: "refused",
      message: "too many connections",
      statusLine: "desk-gate: too many connections",
    });
    expect(shown.headline).toBe("The daemon gave no verdict");
    expect(shown.help?.detail).toBe("too many connections");
  });
});

suite("who is gated", () => {
  it("tells addresses from users", () => {
    expect(parseClients("192.0.2.10 2001:db8::10 ::ffff:192.0.2.7 ci-runner 947 a.b")).toEqual({
      addresses: ["192.0.2.10", "2001:db8::10", "::ffff:192.0.2.7"],
      users: ["ci-runner", "947", "a.b"],
    });
  });

  it("may be nobody", () => {
    expect(parseClients("")).toEqual({ addresses: [], users: [] });
    expect(view(GATES.nothing_gated).gated).toEqual({ addresses: [], users: [] });
  });
});

suite("the list of changes", () => {
  it("gives each change its time, picture and words", () => {
    const { history } = scene("override_allow");
    expect(history.map((change) => describeChange(change, NOW, UTC))).toEqual([
      { at: "18:19", icon: "override_allow", text: "Allowed: override until 19:02" },
      { at: "18:08", icon: "blocked", text: "Blocked: session 3 in use" },
      { at: "17:09", icon: "allowed", text: "Allowed: session locked" },
      { at: "15:20", icon: "blocked", text: "Blocked: session 3 in use" },
      { at: "yesterday 16:20", icon: "allowed", text: "Allowed: idle for 10+ min" },
    ]);
  });

  it("words the looks that found no verdict", () => {
    const words = (gate: Gate) => describeChange({ at: NOW, gate }, NOW, UTC).text;
    expect(words(GATES.not_running)).toBe("Daemon not running");
    expect(words(GATES.not_permitted)).toBe("Daemon not reachable from this account");
    expect(words(GATES.failed)).toBe("Daemon not answering: the daemon did not answer in time");
    expect(words(GATES.starting)).toBe("No verdict: no state yet");
  });
});

suite("every scene", () => {
  it.each(SCENE_NAMES)("%s can be described", (name) => {
    const { gate, history } = scene(name);
    const shown = view(gate);
    expect(shown.headline).not.toBe("");
    // Something is always offered or explained.
    expect(shown.canOverride || shown.help !== null || gate === null).toBe(true);
    for (const change of history) expect(describeChange(change, NOW, UTC).text).not.toBe("");
  });
});

suite("what the shell sends", () => {
  // fixtures/app-state.json is written by the shell's own tests, from its real types.
  const state = sent as AppState;
  const at = state.checkedAt;

  it("is read as the shell means it", () => {
    expect(view(state.gate, at)).toMatchObject({
      icon: "safety",
      headline: "Clients are blocked by a safety rule",
      explanation:
        "The GPU was reset at 09:11. Clients stay out until 09:41 (30 minutes left), and a new fault extends that.",
      duration: "Blocked for less than a minute, since 09:11",
      override: { mode: "allow", text: "An allow is set until 10:12", waiting: true },
      safety: { title: "Your allow is waiting" },
      gated: { addresses: ["192.0.2.10"], users: ["ci-runner"] },
      statusLine:
        "desk-gate: clients (192.0.2.10 ci-runner) blocked since Mon 09:11 - GPU reset cooldown",
    });
  });

  it("has a history the window can list", () => {
    expect(state.history.map((change) => describeChange(change, at, UTC))).toEqual([
      { at: "09:12", icon: "safety", text: "Blocked: GPU reset cooldown" },
      { at: "09:11", icon: "unreachable", text: "No verdict: no state yet" },
      { at: "09:10", icon: "unreachable", text: "Daemon not running" },
    ]);
  });
});
