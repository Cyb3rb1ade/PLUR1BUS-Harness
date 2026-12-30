// The simple view's page "Settings" (src/simple/settings/): so far language, appearance and signing out; the areas of the canvas follow.
import assert from "node:assert/strict";
import { after, before, describe, test } from "node:test";
import { browserSkip, setup, teardown } from "./harness.ts";
import { expectSimplePage, PHONE, withSimple } from "./simple-harness.ts";

before(setup);
after(teardown);

describe("simple: settings", { skip: browserSkip }, () => {
  test("language and appearance change at once and are kept", async () => {
    await withSimple("settings", { colorScheme: "light" }, async (app) => {
      await expectSimplePage(app, "Settings");
      const { page } = app;
      await page.getByRole("radiogroup", { name: "Appearance" }).getByRole("radio", { name: "Dark" }).click();
      assert.equal(await page.evaluate(() => document.documentElement.dataset.theme), "dark");
      await page.getByRole("radiogroup", { name: "Language" }).getByRole("radio", { name: "Deutsch" }).click();
      await expectSimplePage(app, "Einstellungen");
      await page.reload();
      await expectSimplePage(app, "Einstellungen");
      assert.equal(await page.evaluate(() => document.documentElement.dataset.theme), "dark");
      assert.equal(await page.getByRole("link", { name: "Alles zu Einstellungen im Expertenmodus" }).getAttribute("href"), "#/settings");
    });
  });

  test("signing out ends the session", async () => {
    await withSimple("settings", {}, async ({ page, server }) => {
      await page.getByRole("button", { name: "Sign out" }).click();
      await page.getByRole("heading", { name: "Sign in", level: 1 }).waitFor();
      assert.equal(server.sessions.size, 0);
    });
  });

  test("on a phone, in German, dark", async () => {
    await withSimple("settings", { ...PHONE, lang: "de", colorScheme: "dark" }, async (app) => { await expectSimplePage(app, "Einstellungen"); });
  });
});
