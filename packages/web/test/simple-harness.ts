// Opening pages of the simple view (src/simple/, D143) in a browser, and the checks every one of them has to pass.
//   await withSimple("agents", {}, async (app) => { ... });                     // signed in, English, 1440 px, page open
//   await withSimple("chat/ses_1", { lang: "de", width: 390, height: 844, seed: (app) => { app.server.rpc.handle("...", ...); } }, async (app) => { ... });
//   await expectSimplePage(app, "Agents");                                      // heading, axe, no overflow, plain words, no console errors
import assert from "node:assert/strict";
import type { Page } from "playwright";
import { expectAxeClean } from "./axe.ts";
import { signIn, TOKEN, withApp, type App, type AppOptions } from "./harness.ts";

export const PHONE = { width: 390, height: 844 } as const;

export type SimpleOptions = AppOptions & {
  lang?: "en" | "de";
  /** Fill the mock API before anybody signs in. */
  seed?: (app: App) => void | Promise<void>;
};

/** Signs in as a person who never chose a look (so this is what everybody gets first) and opens `#/simple/<path>`. */
export async function withSimple(path: string, opts: SimpleOptions, run: (app: App) => Promise<void>): Promise<void> {
  const { lang = "en", seed, ...rest } = opts;
  await withApp({ mode: "default", locale: lang === "de" ? "de-DE" : "en-US", hash: `#/simple/${path}`, ...rest }, async (app) => {
    await seed?.(app);
    await signIn(app.page, TOKEN, lang);
    await app.page.locator(".s-main h1").first().waitFor();
    await app.page.locator(".s-arriving").waitFor({ state: "detached" }); // the page's own chunk is there and has drawn
    await run(app);
  });
}

/** The visible text of the page without what stands behind "Show details". */
export async function visibleText(page: Page): Promise<string> {
  return page.evaluate(() => {
    const out: string[] = [];
    const walker = document.createTreeWalker(document.querySelector(".s-app") ?? document.body, NodeFilter.SHOW_TEXT);
    for (let n = walker.nextNode(); n; n = walker.nextNode()) {
      const el = n.parentElement;
      if (!el || el.closest(".s-details-body") || !el.checkVisibility()) continue;
      const s = (n.textContent ?? "").trim();
      if (s !== "") out.push(s);
    }
    return out.join("\n");
  });
}

const MONEY = /[€$£]|\b(?:EUR|USD|Euro|Kosten|kostet|Preis|costs?|price|pricing|billing)\b/i;
/** `shell.exec`, `memory.recallProfile`, `E_DENIED`, `ses_01`: names from the machine room. */
const TECHNICAL = /(?<![\w./-])[a-z][a-zA-Z0-9]*(?:\.[a-z][a-zA-Z0-9_]*)+(?![\w/-])|\bE_[A-Z_]{3,}\b|\b(?:ses|apr|mem|job|usr)_[A-Za-z0-9]+\b/;

/** The page speaks everyday language: no money, no technical names outside the details. `allow` lists texts that come from a person's own data. */
export async function expectPlainWords(page: Page, allow: readonly string[] = []): Promise<void> {
  let text = await visibleText(page);
  for (const a of allow) text = text.replaceAll(a, "");
  assert.equal(MONEY.exec(text)?.[0], undefined, "the simple view never talks about money");
  assert.equal(TECHNICAL.exec(text)?.[0], undefined, "technical names belong behind “Show details”");
  assert.doesNotMatch(text, /\bsimple[A-Z]?\w*\.\w+/, "an untranslated key is on the page");
}

/** Smallest side of every visible control, in CSS px. */
export async function smallestTarget(page: Page): Promise<number> {
  return page.evaluate(() => {
    let min = Infinity;
    for (const el of Array.from(document.querySelectorAll<HTMLElement>(".s-app :is(button, input, select, textarea), .s-app a[href]"))) {
      if (!el.checkVisibility() || el.classList.contains("skip-link")) continue;
      // A link inside a sentence is exempt (WCAG 2.2 SC 2.5.8, inline).
      if (el.tagName === "A" && getComputedStyle(el).display === "inline") continue;
      const r = el.getBoundingClientRect();
      min = Math.min(min, r.width, r.height);
    }
    return min;
  });
}

/** What holds for every page of the simple view, in any state it can be in. */
export async function expectSimplePage(app: App, heading: string | RegExp, allow: readonly string[] = []): Promise<void> {
  const { page } = app;
  await page.locator(".s-main").getByRole("heading", { name: heading, level: 1 }).waitFor();
  assert.equal(await page.locator("h1").count(), 1, "one h1");
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= document.documentElement.clientWidth), true, "the page never scrolls sideways");
  assert.ok((await smallestTarget(page)) >= 24, `smallest control ${await smallestTarget(page)} px`);
  await expectPlainWords(page, allow);
  await expectAxeClean(page, page.url());
  assert.deepEqual(app.problems, [], "console errors or uncaught exceptions");
}
