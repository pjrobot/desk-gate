import { describe, expect, it } from "vitest";
import {
  customSeconds,
  elapsed,
  hhmm,
  moment,
  nextTimeOfDay,
  remaining,
  span,
  type Zone,
} from "./format.ts";

const UTC: Zone = { locale: "en-GB", timeZone: "UTC" };
/** Mon 21 Dec 2026, 09:12 UTC. */
const NOW = 1_797_844_320;
const MIN = 60;
const HOUR = 3600;
const DAY = 86_400;

describe("elapsed", () => {
  it.each([
    [0, "less than a minute"],
    [59, "less than a minute"],
    [60, "1 minute"],
    [12 * MIN + 30, "12 minutes"],
    [HOUR, "1 hour"],
    [HOUR + 5 * MIN, "1 hour 5 minutes"],
    [2 * HOUR + MIN, "2 hours 1 minute"],
    [DAY, "1 day"],
    [3 * DAY + 2 * HOUR + 10 * MIN, "3 days 2 hours"],
  ])("%i seconds is %s", (seconds, words) => {
    expect(elapsed(seconds)).toBe(words);
  });
});

describe("remaining", () => {
  it.each([
    [-5, "ending now"],
    [0, "ending now"],
    [20, "less than a minute left"],
    [60, "1 minute left"],
    [61, "2 minutes left"],
    [42 * MIN, "42 minutes left"],
    [HOUR + 1, "1 hour 1 minute left"],
    [4 * HOUR, "4 hours left"],
  ])("%i seconds is %s", (seconds, words) => {
    expect(remaining(seconds)).toBe(words);
  });
});

describe("span", () => {
  it("names the lengths the window offers", () => {
    expect([30 * MIN, HOUR, 4 * HOUR].map(span)).toEqual(["30 minutes", "1 hour", "4 hours"]);
  });
});

describe("moment", () => {
  it("is a bare time on the same day, on the 24-hour clock", () => {
    expect(hhmm(NOW, UTC)).toBe("09:12");
    expect(moment(NOW + 10 * HOUR, NOW, UTC)).toBe("19:12");
    expect(moment(NOW - 9 * HOUR - 12 * MIN, NOW, UTC)).toBe("00:00");
  });

  it("names the day when it is another one", () => {
    expect(moment(NOW + DAY, NOW, UTC)).toBe("tomorrow 09:12");
    expect(moment(NOW - 10 * HOUR, NOW, UTC)).toBe("yesterday 23:12");
    expect(moment(NOW - 3 * DAY, NOW, UTC)).toBe("Fri 09:12");
    expect(moment(NOW + 6 * DAY, NOW, UTC)).toBe("Sun 09:12");
    expect(moment(NOW - 20 * DAY, NOW, UTC)).toBe("1 Dec 09:12");
  });

  it("goes by the zone's day, not UTC's", () => {
    const tokyo: Zone = { locale: "en-GB", timeZone: "Asia/Tokyo" };
    // 09:12 UTC is 18:12 in Tokyo; seven hours on is the next day there.
    expect(moment(NOW, NOW, tokyo)).toBe("18:12");
    expect(moment(NOW + 7 * HOUR, NOW, tokyo)).toBe("tomorrow 01:12");
  });
});

describe("nextTimeOfDay", () => {
  it("is later today when the time is still to come", () => {
    expect(nextTimeOfDay("19:30", NOW, UTC)).toBe(NOW + 10 * HOUR + 18 * MIN);
  });

  it("is tomorrow when the time has passed", () => {
    expect(nextTimeOfDay("09:00", NOW, UTC)).toBe(NOW + DAY - 12 * MIN);
  });

  it("is now when the minute is this one", () => {
    expect(nextTimeOfDay("09:12", NOW + 30, UTC)).toBe(NOW);
  });

  it("reads the time in the zone", () => {
    expect(nextTimeOfDay("18:30", NOW, { timeZone: "Asia/Tokyo" })).toBe(NOW + 18 * MIN);
  });

  it("is null for what is not a time", () => {
    expect(nextTimeOfDay("soon", NOW, UTC)).toBeNull();
    expect(nextTimeOfDay("24:00", NOW, UTC)).toBeNull();
    expect(nextTimeOfDay("9:30", NOW, UTC)).toBeNull();
  });
});

describe("customSeconds", () => {
  it("adds hours and minutes, and takes an empty field as nothing", () => {
    expect(customSeconds("2", "15")).toEqual({ seconds: 8100 });
    expect(customSeconds("", " 90 ")).toEqual({ seconds: 5400 });
    expect(customSeconds("168", "")).toEqual({ seconds: 7 * DAY });
  });

  it.each(["abc", "1.5", "-3", "1e3"])("turns down '%s'", (typed) => {
    expect(customSeconds(typed, "0")).toEqual({ error: "Enter whole numbers." });
    expect(customSeconds("0", typed)).toEqual({ error: "Enter whole numbers." });
  });

  it("turns down nothing and too much", () => {
    expect(customSeconds("", "")).toEqual({ error: "Enter at least 1 minute." });
    expect(customSeconds("168", "1")).toHaveProperty("error");
    expect(customSeconds("99999999999999999999", "0")).toHaveProperty("error");
  });
});
