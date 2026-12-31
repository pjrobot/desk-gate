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
    const open = async (query: string) => {
      await page.goto(`${base}?${query}&theme=${theme}`);
      await page.getByRole("heading", { level: 1 }).waitFor();
      await page.evaluate(() => document.fonts.ready);
    };
    const save = (file: string, fullPage = true) =>
      page.screenshot({ path: resolve(out, `${file}-${theme}.png`), fullPage });

    // Each scene, and how tall it is: the window is meant to show it without scrolling.
    for (const scene of SCENE_NAMES) {
      await open(`scene=${scene}`);
      await save(scene);
      // The content's own height: the page itself is never shorter than the window.
      const height = await page.evaluate(() => {
        const main = document.querySelector("main");
        const last = main?.lastElementChild?.getBoundingClientRect().bottom ?? 0;
        return Math.ceil(
          last + (main ? Number.parseFloat(getComputedStyle(main).paddingBottom) : 0),
        );
      });
      const fits = height <= SIZES.default.height ? "fits" : "scrolls";
      console.log(`${scene.padEnd(22)} ${String(height).padStart(4)}px  ${fits}`);
    }

    // The pages, each opened in turn.
    for (const title of ["Who is gated", "Recent changes", "Settings"]) {
      await open("scene=in_use");
      await page.getByRole("button", { name: title }).click();
      if (title === "Settings") {
        // On by default, once the shell has answered.
        await page.getByRole("checkbox", { checked: true }).waitFor();
        await page.waitForTimeout(100);
      }
      await save(`open-${title.toLowerCase().replaceAll(" ", "-")}`);
    }

    // Editing: a client added, one that is refused, the ports, and a number.
    await open("scene=in_use");
    await page.getByRole("button", { name: "Who is gated" }).click();
    await page.getByRole("textbox", { name: "Gate another client" }).fill("192.0.2.20");
    await page.getByRole("button", { name: "Add", exact: true }).click();
    await page.getByRole("button", { name: "Remove 192.0.2.20" }).waitFor();
    await page.getByRole("button", { name: "Remove 2001:db8::10" }).click();
    await page.getByText("2001:db8::10").waitFor({ state: "detached" });
    await save("edited-clients");
    // A label given and one taken off.
    await open("scene=in_use");
    await page.getByRole("button", { name: "Who is gated" }).click();
    await page.getByRole("button", { name: "Label ci-runner" }).click();
    await page.getByRole("textbox", { name: "Label" }).fill("Nightly builds");
    await save("change-a-label", false);
    await page.getByRole("button", { name: "Apply" }).click();
    await page.getByText("Nightly builds").waitFor();
    await save("labelled-clients");
    await page.getByRole("button", { name: "Change the label of 192.0.2.10" }).click();
    await page.getByRole("textbox", { name: "Label" }).fill("");
    await page.keyboard.press("Enter");
    await page.getByText("Build box").waitFor({ state: "detached" });
    // Who might be added: whoever is connected, and the rest once asked for.
    await open("scene=in_use");
    await page.getByRole("button", { name: "Who is gated" }).click();
    await page.getByRole("button", { name: "Add transcriber" }).waitFor();
    await save("suggested-clients");
    await page.getByText("Machines on the network (2)").click();
    await page.getByText("build-box.example").waitFor();
    await page.getByRole("button", { name: "Add 192.0.2.20" }).click();
    await page.getByRole("button", { name: "Remove 192.0.2.20" }).waitFor();
    await page.getByText("Machines on the network (1)").waitFor();
    await save("suggested-machines");
    // Where users can't be gated, one in the file is not said to be blocked.
    await open("scene=in_use&windows");
    await page.getByRole("button", { name: "Who is gated (2)" }).click();
    await page.getByText("Not gated").waitFor();
    await save("windows-clients");
    await open("scene=nothing_gated&refuse");
    await page.getByRole("button", { name: "Who is gated" }).click();
    await page.getByRole("textbox", { name: "Gate another client" }).fill("root");
    await page.keyboard.press("Enter");
    await page.getByText("root can't be gated").waitFor();
    await save("refused-client");
    await open("scene=in_use");
    await page.getByRole("button", { name: "Settings" }).click();
    await page.getByRole("button", { name: "Gated ports" }).click();
    // The ports in use here that are not gated yet: one is added, and is offered no more.
    await page.getByRole("button", { name: "Add 8188" }).waitFor();
    await save("suggested-ports");
    await page.getByRole("button", { name: "Add 8188" }).click();
    await page.getByRole("button", { name: "Remove 8188" }).waitFor();
    await page.getByRole("button", { name: "Add 8188" }).waitFor({ state: "detached" });
    await page.getByRole("textbox", { name: "Gate another port" }).fill("8080");
    await page.keyboard.press("Enter");
    await page.getByRole("button", { name: "Remove 8080" }).waitFor();
    await save("open-gated-ports");
    await page.getByRole("button", { name: "Back" }).click();
    await page.getByRole("button", { name: "Check the connection" }).click();
    await page.getByText("It answers requests.").waitFor();
    await save("check");
    await page.getByRole("button", { name: "Back" }).click();
    await page.getByRole("button", { name: "Time to finish" }).click();
    await save("change-a-number", false);
    // Escape closes the dialog, and leaves the page behind it open.
    await page.keyboard.press("Escape");
    await page.getByRole("heading", { name: "Settings" }).waitFor();

    // An override the daemon turns down, in its own words.
    await open("scene=in_use&refuse");
    await page.getByRole("button", { name: "Allow for 30 minutes" }).click();
    await page.getByRole("alert").waitFor();
    await save("refused");

    // A length of one's own: one that cannot be read, then one that is applied to an override.
    await open("scene=override_block");
    await page.getByRole("button", { name: "Custom" }).click();
    await page.getByRole("textbox", { name: "Hours" }).fill("soon");
    await page.getByRole("button", { name: "Apply" }).click();
    await save("invalid-length", false);
    await page.getByRole("textbox", { name: "Hours" }).fill("2");
    await page.getByRole("textbox", { name: "Minutes" }).fill("15");
    await page.getByRole("button", { name: "Apply" }).click();
    await page.getByRole("button", { name: "2h 15m", pressed: true }).waitFor();
    await save("custom-length");

    // The focus ring, reached with the keyboard.
    await open("scene=override_allow");
    await page.keyboard.press("Tab");
    await save("focus", false);

    // The smallest window: what is on screen without scrolling.
    await page.setViewportSize(SIZES.small);
    for (const scene of ["in_use", "gpu_cooldown_waiting", "not_running"] as const) {
      await open(`scene=${scene}`);
      await save(`small-${scene}`, false);
    }
    await context.close();
  }
} finally {
  await browser.close();
  await server.close();
}
console.log(`screenshots are in ${out}`);
