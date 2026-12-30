// The simple view's page "More" (src/simple/more/): what the bar of a phone has no room for.
import assert from "node:assert/strict";
import { after, before, describe, test } from "node:test";
import { browserSkip, setup, teardown } from "./harness.ts";
import { expectSimplePage, PHONE, withSimple } from "./simple-harness.ts";

before(setup);
after(teardown);

describe("simple: more", { skip: browserSkip }, () => {
  test("on a phone every goal of the sidebar can be reached from the bar or from here", async () => {
    await withSimple("more", { ...PHONE, lang: "de" }, async (app) => {
      await expectSimplePage(app, "Mehr");
      const { page } = app;
      const here = await page.locator(".more-link .s-row-title").allTextContents();
      const bar = await page.locator(".s-bar .label").allTextContents();
      assert.deepEqual(here, ["Agenten", "Projekte", "Bibliothek", "Einstellungen", "Expertenmodus"]);
      assert.deepEqual(bar, ["Heute", "Chat", "Erinnerungen", "Mehr"]);
      await page.getByRole("link", { name: "Agenten" }).click();
      await page.getByRole("heading", { name: "Agenten", level: 1 }).waitFor();
      assert.equal(await page.locator(".s-bar [aria-current=page] .label").textContent(), "Mehr", "a page without a place in the bar is behind More");
    });
  });

  test("on a wide window, in English, dark", async () => {
    await withSimple("more", { colorScheme: "dark" }, async (app) => { await expectSimplePage(app, "More"); });
  });
});
