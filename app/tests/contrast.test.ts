import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { contrast, theme } from "../src/theme/contrast.ts";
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
  const tokens = theme(css);

  it("has every token the pairs name", () => {
    for (const pair of PAIRS) {
      expect(tokens.has(pair.foreground), pair.foreground).toBe(true);
      expect(tokens.has(pair.background), pair.background).toBe(true);
    }
  });

  it("meets WCAG 2.2 AA for every pair", () => {
    const failures: string[] = [];
    for (const pair of PAIRS) {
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
});
