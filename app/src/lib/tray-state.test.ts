import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { TRAY_STATES } from "./tray-state.ts";

const read = (path: string) => readFileSync(new URL(path, import.meta.url));
const css = read("../styles/app.css").toString();

describe("the state icons", () => {
  it.each(TRAY_STATES)("%s has a drawing the window can colour", (state) => {
    const svg = read(`../icons/${state}.svg`).toString();
    // One colour, named once: everything painted follows it. White and black are the masks'.
    expect(svg.match(/#[0-9a-f]{6}/gi)).toHaveLength(1);
    expect(svg).toContain('fill="currentColor"');
    expect(css).toContain(`url("../icons/${state}.svg")`);
  });

  it("differ in shape, not only in colour", () => {
    const shapes = TRAY_STATES.map((state) =>
      read(`../icons/${state}.svg`)
        .toString()
        .replace(/#[0-9a-f]{6}/i, ""),
    );
    expect(new Set(shapes).size).toBe(TRAY_STATES.length);
  });

  it.each(TRAY_STATES)("%s has a PNG of every size the tray offers", (state) => {
    for (const side of [22, 24, 32, 44, 48, 64]) {
      const png = read(`../../src-tauri/icons/tray/${state}-${side}.png`);
      expect([png.readUInt32BE(16), png.readUInt32BE(20)]).toEqual([side, side]);
    }
  });
});
