import { describe, expect, it } from "vitest";
import { PERMISSIVE, permitted, TOOLS_ONLY } from "./licenses.ts";

describe("permitted", () => {
  it("accepts a permissive licence", () => {
    expect(permitted("MIT", PERMISSIVE)).toBe(true);
  });

  it("accepts a choice when one alternative is allowed", () => {
    expect(permitted("GPL-3.0-only OR MIT", PERMISSIVE)).toBe(true);
    expect(permitted("Apache-2.0 OR MIT", PERMISSIVE)).toBe(true);
  });

  it("needs every part of a conjunction", () => {
    expect(permitted("MIT AND BSD-3-Clause", PERMISSIVE)).toBe(true);
    expect(permitted("MIT AND GPL-3.0-only", PERMISSIVE)).toBe(false);
  });

  it.each([
    "GPL-2.0-only",
    "GPL-3.0-or-later",
    "AGPL-3.0-only",
    "LGPL-2.1-or-later",
    "EUPL-1.2",
    "CC-BY-SA-4.0",
  ])("refuses the copyleft licence %s", (licence) => {
    expect(permitted(licence, [...PERMISSIVE, ...TOOLS_ONLY])).toBe(false);
  });

  it("keeps MPL-2.0 to the tools", () => {
    expect(permitted("MPL-2.0", PERMISSIVE)).toBe(false);
    expect(permitted("MPL-2.0", [...PERMISSIVE, ...TOOLS_ONLY])).toBe(true);
  });

  it.each(["Unknown", "UNLICENSED", "SEE LICENSE IN LICENSE.txt", "(MIT OR Apache-2.0)", ""])(
    "refuses what it cannot read: %j",
    (licence) => {
      expect(permitted(licence, PERMISSIVE)).toBe(false);
    },
  );
});
