import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { blocks, contrast, DARK_CHOSEN, DARK_SYSTEM, themes } from "../src/theme/contrast.ts";
import { PAIRS } from "../src/theme/pairs.ts";

const css = readFileSync(new URL("../src/styles/tokens.css", import.meta.url), "utf8");

describe("the contrast maths", () => {
  it("gives black on white 21:1 and a colour on itself 1:1", () => {
    expect(contrast("#000000", "#ffffff")).toBeCloseTo(21, 5);
    expect(contrast("#777777", "#777777")).toBe(1);
  });

  it("matches a published value", () => {
    // #767676 on white is the usual example of the lightest grey that passes AA.
    expect(contrast("#767676", "#ffffff")).toBeCloseTo(4.54, 2);
  });
});

describe("the token stylesheet", () => {
  it("writes the dark theme the same way for the system's setting and for a chosen one", () => {
    const all = blocks(css);
    expect(Object.fromEntries(all.get(DARK_SYSTEM) ?? [])).toEqual(
      Object.fromEntries(all.get(DARK_CHOSEN) ?? []),
    );
  });

  it("names only tokens that exist in the pairs", () => {
    const light = themes(css).get("light");
    for (const pair of PAIRS) {
      expect(light?.has(pair.foreground), pair.foreground).toBe(true);
      expect(light?.has(pair.background), pair.background).toBe(true);
    }
  });

  for (const [theme, tokens] of themes(css)) {
    it(`meets WCAG 2.2 AA for every pair in the ${theme} theme`, () => {
      const failures: string[] = [];
      for (const pair of PAIRS) {
        if (pair.only && !theme.startsWith(pair.only)) continue;
        const foreground = tokens.get(pair.foreground) ?? "";
        const background = tokens.get(pair.background) ?? "";
        const ratio = contrast(foreground, background);
        if (ratio < pair.minimum) {
          failures.push(
            `--${pair.foreground} (${foreground}) on --${pair.background} (${background}): ` +
              `${ratio.toFixed(2)}:1, needs ${pair.minimum}:1 (${pair.note})`,
          );
        }
      }
      expect(failures).toEqual([]);
    });
  }
});
