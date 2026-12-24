import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { art, runs, SIZE, TRAY_STATES } from "./icon-art.ts";
import { trayPng } from "./png.ts";

const flat = (state: (typeof TRAY_STATES)[number]) =>
  art(state)
    .map((row) => row.map((ink) => ink ?? ".").join(","))
    .join("\n");

describe("the state icons", () => {
  it.each(TRAY_STATES)("%s fills the grid", (state) => {
    const grid = art(state);
    expect(grid).toHaveLength(SIZE);
    for (const row of grid) expect(row).toHaveLength(SIZE);
  });

  it("differ in shape, not only in colour", () => {
    // With every ink but the outline made the same, no two states are the same picture.
    const shapes = TRAY_STATES.map((state) =>
      art(state)
        .map((row) => row.map((ink) => (ink === "outline" ? "#" : ink ? "o" : ".")).join(""))
        .join("\n"),
    );
    expect(new Set(shapes).size).toBe(TRAY_STATES.length);
  });

  it("are drawn as runs that cover exactly their pixels", () => {
    for (const state of TRAY_STATES) {
      const grid = art(state);
      const painted = grid.map((row) => row.map(() => "."));
      for (const run of runs(grid)) {
        for (let x = run.x; x < run.x + run.width; x++) {
          const row = painted[run.y];
          if (row) row[x] = run.ink;
        }
      }
      expect(painted.map((row) => row.join(",")).join("\n")).toBe(flat(state));
    }
  });

  // The tray shows the committed PNGs. `pnpm icons` writes them from the art.
  it.each(TRAY_STATES)("%s.png is what the art draws", (state) => {
    const committed = readFileSync(
      new URL(`../../src-tauri/icons/tray/${state}.png`, import.meta.url),
    );
    expect(committed.equals(trayPng(art(state))), "run `pnpm icons`").toBe(true);
  });
});
