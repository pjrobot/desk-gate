import { describe, expect, it } from "vitest";
import cases from "../../fixtures/reasons.json" with { type: "json" };
import { trayState } from "./describe.ts";
import { isSafety, parseReason, type Reason } from "./reason.ts";

/** What each reason in the fixture is read as. The shell's tests keep the fixture complete. */
const EXPECTED: Readonly<Record<string, Reason>> = {
  "unable to read available memory": { kind: "memory_unreadable" },
  "available memory below 8192 MiB": { kind: "memory_low", floorMib: 8192 },
  "GPU reset cooldown": { kind: "gpu_cooldown" },
  override: { kind: "override", until: null },
  "override until 19:30": { kind: "override", until: "19:30" },
  "unable to read session state": { kind: "session_unreadable" },
  "no graphical session": { kind: "no_session" },
  "session locked": { kind: "locked" },
  "session 3 not in the foreground": { kind: "background", session: "3" },
  "idle for 10+ min": { kind: "idle", minutes: 10 },
  "session 3 in use": { kind: "in_use", session: "3" },
  "watcher stopped": { kind: "stopped" },
  "a reason from a newer daemon": { kind: "other", text: "a reason from a newer daemon" },
};

describe("parseReason", () => {
  it.each(cases)("reads '$reason'", ({ reason }) => {
    expect(EXPECTED[reason], `no expectation for '${reason}'`).toBeDefined();
    expect(parseReason(reason)).toEqual(EXPECTED[reason]);
  });

  it("reads session ids that are not numbers", () => {
    expect(parseReason("session c2 in use")).toEqual({ kind: "in_use", session: "c2" });
    expect(parseReason("session c2 not in the foreground")).toEqual({
      kind: "background",
      session: "c2",
    });
  });

  it("does not take a near miss for a known reason", () => {
    for (const text of ["Override", "override until", "session locked ", "idle for ten+ min", ""]) {
      expect(parseReason(text)).toEqual({ kind: "other", text });
    }
    expect(parseReason("constructor").kind).toBe("other");
  });
});

describe("the safety rules", () => {
  it("are the memory floor and the GPU cooldown, and nothing else", () => {
    const safety = cases.map((c) => c.reason).filter((reason) => isSafety(parseReason(reason)));
    expect(safety).toEqual([
      "unable to read available memory",
      "available memory below 8192 MiB",
      "GPU reset cooldown",
    ]);
  });
});

describe("trayState", () => {
  // The shell's tests check the tray against the same file.
  it.each(cases)("is $tray for $verdict, '$reason'", ({ verdict, reason, tray }) => {
    expect(trayState(verdict, reason)).toBe(tray);
  });
});
