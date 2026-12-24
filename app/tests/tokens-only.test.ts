import { readdirSync, readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

/**
 * Components take every colour, size, corner and gap from the tokens, through Tailwind's
 * utilities. These are the ways a raw value gets in.
 */
const RAW: readonly [RegExp, string][] = [
  [/#[0-9a-f]{3,8}\b/i, "a hex colour"],
  [/\b(?:rgb|hsl|oklch|oklab)a?\(/, "a colour function"],
  [/-\[[^\]]+\]/, "an arbitrary Tailwind value"],
  [/\bstyle=/, "an inline style"],
  [/\b\d+(?:\.\d+)?(?:px|rem|em)\b/, "a raw length"],
  [/\bdark:/, "a dark: variant (the tokens change with the theme instead)"],
];

const src = new URL("../src/", import.meta.url);
const files = [
  "App.tsx",
  "main.tsx",
  ...readdirSync(new URL("components/", src)).map((name) => `components/${name}`),
];

describe("components", () => {
  it("are all looked at", () => {
    expect(files.length).toBeGreaterThan(8);
  });

  for (const file of files) {
    it(`${file} has no raw values`, () => {
      const found: string[] = [];
      readFileSync(new URL(file, src), "utf8")
        .split("\n")
        .forEach((line, index) => {
          for (const [pattern, what] of RAW) {
            if (pattern.test(line)) found.push(`line ${index + 1}: ${what}: ${line.trim()}`);
          }
        });
      expect(found).toEqual([]);
    });
  }
});
