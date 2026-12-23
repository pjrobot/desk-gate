/**
 * Takes a screenshot of every scene in both themes, from a headless Chromium looking at the
 * window's code over the mocked backend: `pnpm screenshots [OUT_DIR]`. Nothing is opened on
 * the desktop, and no daemon is asked.
 *
 * It needs a Chromium that Playwright can drive: either `pnpm exec playwright-core install
 * chromium-headless-shell` once, or CHROMIUM=/path/to/a/chromium. The app itself runs in the
 * system's webview (WebKitGTK on Linux), which may draw details differently.
 */
import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { chromium } from "playwright-core";
import { createServer } from "vite";
import { SCENE_NAMES } from "../src/lib/scenes.ts";

const out = resolve(process.argv[2] ?? "screenshots");
mkdirSync(out, { recursive: true });

/** The window's default size, and the smallest it can be made. */
const SIZES = { default: { width: 380, height: 560 }, small: { width: 320, height: 360 } };

const server = await createServer({ server: { port: 0, strictPort: false }, logLevel: "warn" });
await server.listen();
const address = server.httpServer?.address();
if (!address || typeof address === "string") throw new Error("the dev server has no port");
const base = `http://127.0.0.1:${address.port}/`;

const executablePath = process.env.CHROMIUM;
const browser = await chromium.launch(executablePath ? { executablePath } : {});
try {
  for (const theme of ["light", "dark"] as const) {
    const context = await browser.newContext({
      viewport: SIZES.default,
      deviceScaleFactor: 2,
      colorScheme: theme,
      locale: "en-GB",
      timezoneId: "UTC",
      reducedMotion: "reduce",
    });
    const page = await context.newPage();
    const shoot = async (query: string, file: string, fullPage = true) => {
      await page.goto(`${base}?${query}&theme=${theme}`);
      await page.getByRole("heading", { level: 1 }).waitFor();
      await page.screenshot({ path: resolve(out, `${file}-${theme}.png`), fullPage });
      // The content's own height: the page itself is never shorter than the window.
      return page.evaluate(() => {
        const main = document.querySelector("main");
        const last = main?.lastElementChild?.getBoundingClientRect().bottom ?? 0;
        return Math.ceil(
          last + (main ? Number.parseFloat(getComputedStyle(main).paddingBottom) : 0),
        );
      });
    };

    // Each scene, and how tall it is: the window is meant to show it without scrolling.
    for (const scene of SCENE_NAMES) {
      const height = await shoot(`scene=${scene}`, scene);
      if (theme === "light") {
        const fits = height <= SIZES.default.height ? "fits" : "scrolls";
        console.log(`${scene.padEnd(22)} ${String(height).padStart(4)}px  ${fits}`);
      }
    }

    // The parts that are folded away, each opened in turn.
    for (const fold of ["Who is gated", "Recent changes", "Settings and details"]) {
      await page.goto(`${base}?scene=in_use&theme=${theme}`);
      await page.getByText(fold, { exact: true }).click();
      const file = `open-${fold.toLowerCase().replaceAll(" ", "-")}-${theme}.png`;
      await page.screenshot({ path: resolve(out, file), fullPage: true });
    }

    // An override the daemon turns down, in its own words.
    await page.goto(`${base}?scene=in_use&refuse&theme=${theme}`);
    await page.getByRole("button", { name: "Allow for 30 minutes" }).click();
    await page.getByRole("alert").waitFor();
    await page.screenshot({ path: resolve(out, `refused-${theme}.png`), fullPage: true });

    // A length that cannot be read, and keyboard focus on the field it is in.
    await page.goto(`${base}?scene=in_use&theme=${theme}`);
    await page.getByLabel("Amount").fill("soon");
    await page.getByRole("button", { name: "Allow for this length" }).click();
    await page.getByLabel("Amount").focus();
    await page.screenshot({ path: resolve(out, `invalid-length-${theme}.png`), fullPage: true });

    // The focus ring, reached with the keyboard.
    await page.goto(`${base}?scene=override_allow&theme=${theme}`);
    await page.getByRole("heading", { level: 1 }).waitFor();
    await page.keyboard.press("Tab");
    await page.screenshot({ path: resolve(out, `focus-${theme}.png`), fullPage: false });

    // The smallest window: what is on screen without scrolling.
    await page.setViewportSize(SIZES.small);
    for (const scene of ["in_use", "gpu_cooldown_waiting", "not_running"] as const) {
      await shoot(`scene=${scene}`, `small-${scene}`, false);
    }
    await context.close();
  }
} finally {
  await browser.close();
  await server.close();
}
console.log(`screenshots are in ${out}`);
