/**
 * Writes the tray icons from the pixel art in src/lib/icon-art.ts: `pnpm icons`. The PNGs are
 * committed, and a test fails when they no longer match the art.
 */
import { mkdirSync, writeFileSync } from "node:fs";
import { art, TRAY_STATES } from "../src/lib/icon-art.ts";
import { trayPng } from "../src/lib/png.ts";

const out = new URL("../src-tauri/icons/tray/", import.meta.url);
mkdirSync(out, { recursive: true });
for (const state of TRAY_STATES) {
  writeFileSync(new URL(`${state}.png`, out), trayPng(art(state)));
}
