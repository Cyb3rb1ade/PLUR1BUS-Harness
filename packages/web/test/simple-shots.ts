// Pictures of the simple view against the mock server: light and dark, 1440 px and 390 px. Not a test; to look at your own page:
//   PLUR1BUS_WEB_SHOTS_DIR=/tmp/shots node --experimental-strip-types --conditions=source --no-warnings test/simple-shots.ts gallery today agents/forge
// Files: <page>-<light|dark>-<1440|390>.png. PLUR1BUS_WEB_SHOTS_LANG=en for English (default German), PLUR1BUS_WEB_SHOTS_FULL=0 for the window only.
// A page that needs answers from the API exports `seed(app)` from test/simple-<page>-fixtures.ts; it is used when the file exists.
import { existsSync } from "node:fs";
import { mkdir } from "node:fs/promises";
import { join } from "node:path";
import { browserSkip, setup, teardown, type App } from "./harness.ts";
import { withSimple } from "./simple-harness.ts";

const dir = process.env.PLUR1BUS_WEB_SHOTS_DIR;
if (!dir) throw new Error("set PLUR1BUS_WEB_SHOTS_DIR");
if (browserSkip) throw new Error(browserSkip);
const pages = process.argv.slice(2);
const lang = process.env.PLUR1BUS_WEB_SHOTS_LANG === "en" ? "en" : "de";
await mkdir(dir, { recursive: true });
await setup();
try {
  for (const path of pages.length > 0 ? pages : ["today", "approvals", "chat", "projects", "agents", "memories", "library", "settings", "more"]) {
    const fixtures = new URL(`./simple-${path.split("/")[0]}-fixtures.ts`, import.meta.url);
    const seed = existsSync(fixtures) ? ((await import(fixtures.href)) as { seed?: (app: App) => void | Promise<void> }).seed : undefined;
    for (const colorScheme of ["light", "dark"] as const) {
      for (const [width, height] of [[1440, 900], [390, 844]] as const) {
        await withSimple(path, { lang, colorScheme, width, height, reducedMotion: "reduce", ...(seed ? { seed } : {}) }, async ({ page, problems }) => {
          await page.waitForTimeout(400);
          const file = join(dir, `${path.replaceAll("/", "-")}-${colorScheme}-${width}.png`);
          await page.screenshot({ path: file, fullPage: process.env.PLUR1BUS_WEB_SHOTS_FULL !== "0" });
          console.log(file, problems.length > 0 ? `PROBLEMS: ${problems.join(" | ")}` : "");
        });
      }
    }
  }
} finally { await teardown(); }
