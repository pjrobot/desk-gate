import { describe, expect, it } from "vitest";
import type { OverrideView } from "./describe.ts";
import { isPreset, request, shortLength, shownLength } from "./length.ts";

const override = (until: number | null): OverrideView => ({
  mode: "allow",
  text: "",
  left: null,
  until,
  waiting: false,
});

describe("shownLength", () => {
  it("is what was picked while the gate is automatic", () => {
    expect(shownLength(null, { length: 1800, until: null })).toBe(1800);
  });

  it("is until I say for an override without an end, whatever was picked", () => {
    expect(shownLength(override(null), { length: 1800, until: null })).toBeNull();
  });

  it("knows an override this window asked for, a few seconds out", () => {
    expect(shownLength(override(10_003), { length: 3600, until: 10_000 })).toBe(3600);
  });

  it("does not guess the length of an override asked for elsewhere", () => {
    expect(shownLength(override(10_000), { length: 1800, until: null })).toBeUndefined();
    expect(shownLength(override(10_000), { length: 1800, until: 5000 })).toBeUndefined();
  });
});

describe("the names of lengths", () => {
  it.each([
    [45 * 60, "45m"],
    [2 * 3600, "2h"],
    [2 * 3600 + 15 * 60, "2h 15m"],
  ])("shortens %d seconds to %s", (seconds, text) => {
    expect(shortLength(seconds)).toBe(text);
  });

  it("knows the lengths that have a button", () => {
    expect(isPreset(1800)).toBe(true);
    expect(isPreset(null)).toBe(true);
    expect(isPreset(5400)).toBe(false);
  });

  it("says what a button asks for", () => {
    expect(request("allow", "30 minutes")).toBe("Allow for 30 minutes");
    expect(request("block", null)).toBe("Block until I say");
  });
});
