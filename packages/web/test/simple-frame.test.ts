// The frame of the simple view (src/simple/shell.ts) and the way between it and expert mode (src/ui-mode.ts): what a new person sees first,
// what the switch remembers, and that every address from before still opens its page.
import assert from "node:assert/strict";
import { after, before, describe, test } from "node:test";
import type { Page } from "playwright";
import { PAGES } from "../src/pages/registry.ts";
import { modeKey } from "../src/ui-mode.ts";
import { browserSkip, setup, signIn, teardown, TOKEN, until, withApp } from "./harness.ts";
import { expectSimplePage, PHONE, withSimple } from "./simple-harness.ts";

before(setup);
after(teardown);

const approval = (id: string): unknown => ({ id, subject: { kind: "agent", id: "forge" }, capability: "shell.exec", summary: "x", status: "pending", createdAt: "2026-12-30T06:00:00Z", expiresAt: "2026-12-30T07:00:00Z", actionHash: "0".repeat(64) });
/** The heading of a page, whatever it says: these tests are about the frame, and a page's own words are its own business. */
const heading = (id: string): string => `main[data-page="${id}"] h1`;
const TODAY = heading("today");
/** The page itself has arrived, not only its waiting frame. */
const arrived = (page: Page): Promise<void> => page.locator(".s-arriving").waitFor({ state: "detached" });
const stored = (page: Page): Promise<string | null> => page.evaluate((k) => localStorage.getItem(k), `plur1bus.web.${modeKey("owner")}`);

describe("simple frame", { skip: browserSkip }, () => {
  test("a new person lands on Today, with six goals, the settings and the way into expert mode", async () => {
    await withApp({ mode: "default", locale: "de-DE" }, async (app) => {
      const { page } = app;
      await signIn(page, TOKEN, "de");
      await page.locator(TODAY).waitFor();
      await expectSimplePage(app, /./);
      assert.equal(await page.title(), "Heute · PLUR1BUS");
      const nav = page.getByRole("navigation", { name: "Hauptnavigation" });
      assert.deepEqual(await nav.locator("ul").first().locator(".label").allTextContents(), ["Heute", "Chat", "Projekte", "Agenten", "Erinnerungen", "Bibliothek"]);
      assert.deepEqual(await nav.locator(".s-low .label").allTextContents(), ["Einstellungen", "Expertenmodus"]);
      assert.equal(await nav.locator("[aria-current=page]").innerText(), "Heute");
      assert.equal(await page.locator(".sidebar").count(), 0, "nothing of the expert frame is there");
      assert.equal(await stored(page), null, "the default is not a choice: nothing is stored");
    });
  });

  test("the switch goes both ways, stays on the subject and is remembered", async () => {
    await withSimple("agents", {}, async ({ page, problems }) => {
      await page.getByRole("link", { name: "Expert mode", exact: true }).click();
      await page.locator(".sidebar").waitFor();
      await page.getByRole("heading", { name: "Agents", level: 1 }).waitFor();
      assert.match(page.url(), /#\/agents$/);
      assert.equal(await stored(page), "expert");

      await page.goto(page.url().split("#")[0]!);
      await page.locator(".sidebar").waitFor();
      await page.getByRole("heading", { name: "Chat", level: 1 }).waitFor(); // expert mode starts where it always did

      await page.getByRole("link", { name: "Simple view" }).click();
      await page.locator(".s-side").waitFor();
      assert.match(page.url(), /#\/simple\/chat$/);
      assert.equal(await stored(page), "simple");
      await page.goto(page.url().split("#")[0]!);
      await page.locator(TODAY).waitFor();
      assert.deepEqual(problems, []);
    });
  });

  test("a look at one page of expert mode is not a choice: the next start is simple again", async () => {
    await withSimple("gallery", {}, async ({ page }) => {
      await page.getByRole("link", { name: /in expert mode$/ }).click();
      await page.locator(".sidebar").waitFor();
      assert.equal(await stored(page), null);
      await page.goto(page.url().split("#")[0]!);
      await page.locator(TODAY).waitFor();
    });
  });

  test("every address from before opens the same page for a person in the simple view", async () => {
    await withSimple("today", {}, async ({ page }) => {
      for (const id of Object.keys(PAGES)) {
        if (id === "identities") continue; // moved to the settings long ago; router-routes.test.ts
        await page.evaluate((h) => { location.hash = h; }, `#/${id}`);
        await page.locator(`main[data-page="${id}"] h1`).first().waitFor();
        assert.equal(await page.locator(".sidebar").count(), 1, `${id}: the frame it always had`);
      }
      await page.evaluate(() => { location.hash = "#/settings/security"; });
      await page.locator('.settings-nav-link[aria-current]').waitFor();
    });
  });

  test("every goal of the sidebar opens its own page and is marked there; expert mode stays on the subject", async () => {
    await withSimple("settings", {}, async ({ page }) => {
      for (const [name, id] of [["Chat", "chat"], ["Projects", "projects"], ["Agents", "agents"], ["Memories", "memories"], ["Library", "library"]] as const) {
        await page.locator(".s-side").getByRole("link", { name }).click();
        await page.locator(`main[data-page="${id}"] h1`).waitFor();
        assert.match(page.url(), new RegExp(`#/simple/${id}$`));
        assert.equal(await page.locator(".s-side [aria-current=page]").innerText(), name);
      }
      await page.getByRole("link", { name: "Expert mode", exact: true }).click();
      await page.locator(".sidebar").waitFor();
      assert.match(page.url(), /#\/library$/);
    });
  });

  test("light or dark is one button on every page; the choice is kept and holds in expert mode", async () => {
    await withSimple("gallery", { colorScheme: "light", lang: "de" }, async ({ page }) => {
      const ground = (): Promise<string> => page.evaluate(() => getComputedStyle(document.querySelector(".s-app")!).backgroundColor);
      assert.equal(await ground(), "rgb(245, 244, 241)");
      await page.getByRole("button", { name: "Dunkles Design" }).click();
      const back = page.getByRole("button", { name: "Helles Design" });
      await back.waitFor();
      assert.equal(await ground(), "rgb(15, 15, 17)");
      await page.reload();
      await back.waitFor();
      assert.equal(await page.locator("html").getAttribute("data-theme"), "dark");
      await page.getByRole("link", { name: "Expertenmodus", exact: true }).click();
      await page.locator(".sidebar").waitFor();
      assert.equal(await page.locator("html").getAttribute("data-theme"), "dark");
    });
  });

  test("while nobody has chosen, light or dark follows the operating system", async () => {
    await withSimple("gallery", { colorScheme: "dark" }, async ({ page }) => {
      await page.getByRole("button", { name: "Light mode" }).waitFor();
      await page.emulateMedia({ colorScheme: "light" });
      await page.getByRole("button", { name: "Dark mode" }).waitFor();
      assert.equal(await page.locator("html").getAttribute("data-theme"), null);
    });
  });

  test("an unknown address says so in the simple view, with a way back to Today", async () => {
    await withSimple("today", {}, async (app) => {
      await app.page.evaluate(() => { location.hash = "#/simple/nope"; });
      await expectSimplePage(app, "There’s nothing here.");
      await app.page.getByRole("link", { name: "Back to Today" }).click();
      await app.page.locator(TODAY).waitFor();
    });
  });

  test("the address asked for before signing in is opened afterwards", async () => {
    await withSimple("memories", {}, async (app) => {
      assert.match(app.page.url(), /#\/simple\/memories$/);
      await app.page.locator(heading("memories")).waitFor();
    });
  });

  test("the setup is open before anybody has signed in, without the navigation", async () => {
    await withApp({ mode: "default", hash: "#/simple/setup" }, async ({ page }) => {
      await page.locator(heading("setup")).waitFor();
      assert.equal(await page.getByRole("navigation").count(), 0);
    });
  });
});

describe("simple frame: keyboard and focus", { skip: browserSkip }, () => {
  test("a navigation moves the focus to the new heading; the skip link jumps over the sidebar", async () => {
    await withSimple("today", {}, async ({ page }) => {
      await page.locator(".s-side").getByRole("link", { name: "Agents" }).focus();
      await page.keyboard.press("Enter");
      await page.locator(heading("agents")).waitFor();
      await page.waitForFunction(() => document.activeElement?.tagName === "H1");
      await page.locator(".skip-link").focus();
      await page.keyboard.press("Enter");
      await page.waitForFunction(() => document.activeElement?.tagName === "H1");
      assert.match(page.url(), /#\/simple\/agents$/, "the address did not change");
    });
  });

  test("the palette of expert mode does not open over the simple view, nor later", async () => {
    await withSimple("today", {}, async ({ page }) => {
      await page.keyboard.press("/");
      await page.keyboard.press(process.platform === "darwin" ? "Meta+k" : "Control+k");
      await page.getByRole("link", { name: "Expert mode", exact: true }).click();
      await page.locator(".sidebar").waitFor();
      assert.equal(await page.getByRole("dialog").count(), 0);
    });
  });
});

describe("simple frame: open questions", { skip: browserSkip }, () => {
  test("Today carries the number of open questions and follows the event stream", async () => {
    let open = [approval("a1"), approval("a2")];
    await withSimple("chat", { seed: ({ server }) => { server.rpc.handle("approval.list", () => ({ approvals: open }), { write: false }); server.events.enable(); } }, async (app) => {
      const { page, server } = app;
      const today = page.locator(".s-side a").filter({ hasText: "Today" });
      await today.getByText("2 questions are waiting for you").waitFor();
      assert.equal(await today.locator(".s-count").innerText(), "2");
      await server.events.waitForConnections(1);
      open = [approval("a2")];
      server.events.push({ event: "approval.resolved", data: { method: "approval.resolved" } });
      await today.getByText("1 question is waiting for you").waitFor();
      open = [];
      server.events.push({ event: "approval.resolved", data: { method: "approval.resolved" } });
      await today.locator(".s-count").waitFor({ state: "detached" });
      await page.locator(heading("chat")).waitFor();
    });
  });

  test("without an answer there is no number, not a zero and not an error", async () => {
    await withSimple("chat", { seed: ({ server }) => { server.rpc.handle("approval.list", () => ({ approvals: "many" }), { write: false }); } }, async (app) => {
      await until(() => app.server.rpc.calls.some((c) => c.method === "approval.list"), "the question list");
      assert.equal(await app.page.locator(".s-count").count(), 0);
      assert.deepEqual(app.problems, []);
    });
  });
});

describe("simple frame: every width", { skip: browserSkip }, () => {
  for (const width of [320, 390, 767, 768, 1024, 1440, 2560]) {
    test(`${width} px`, async () => {
      await withSimple("today", { width, height: 800, lang: "de" }, async (app) => {
        const { page } = app;
        await page.locator(TODAY).waitFor();
        await expectSimplePage(app, /./);
        assert.equal(await page.locator(".s-side").isVisible(), width >= 768);
        assert.equal(await page.locator(".s-bar").isVisible(), width < 768);
        assert.equal(await page.getByRole("navigation").count(), 1, "one navigation at a time");
      });
    });
  }

  test("on a phone the bar never covers the end of a page", async () => {
    await withSimple("gallery", { ...PHONE, lang: "de" }, async ({ page }) => {
      await page.evaluate(() => { window.scrollTo(0, document.body.scrollHeight); });
      const gap = await page.evaluate(() => document.querySelector(".s-bar")!.getBoundingClientRect().top - document.querySelector(".s-expert")!.getBoundingClientRect().bottom);
      assert.ok(gap >= 8, `the last line ends ${gap} px above the bar`);
    });
  });
});

describe("simple frame: failures", { skip: browserSkip }, () => {
  const CHUNK = /\/[\w-]+-[A-Z0-9]+\.js$/;
  test("a page that does not arrive says so and can be asked for again", async () => {
    await withSimple("today", {}, async ({ page }) => {
      await page.route(CHUNK, (route) => route.abort());
      await page.locator(".s-side").getByRole("link", { name: "Agents" }).click();
      await page.getByRole("heading", { name: "That didn’t work just now." }).waitFor();
      await page.unroute(CHUNK);
      await page.getByRole("button", { name: "Try again" }).click();
      await page.locator(heading("agents")).waitFor();
      await arrived(page);
    });
  });

  test("a page that breaks while drawing leaves the frame alone", async () => {
    await withSimple("gallery/boom", {}, async ({ page }) => {
      await page.getByRole("heading", { name: "That didn’t work just now." }).waitFor();
      await page.locator(".s-side").getByRole("link", { name: "Agents" }).click();
      await page.locator(heading("agents")).waitFor();
    });
  });
});
