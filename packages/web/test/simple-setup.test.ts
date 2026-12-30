// The simple view's page "Setup" (src/simple/setup/): open before anybody has signed in, without the navigation. So far a placeholder that leads
// to the setup of expert mode; the page's own tests go here.
import assert from "node:assert/strict";
import { after, before, describe, test } from "node:test";
import { browserSkip, setup, teardown, withApp, type AppOptions } from "./harness.ts";
import { expectSimplePage, PHONE } from "./simple-harness.ts";

before(setup);
after(teardown);

const fresh: AppOptions = { mode: "default", hash: "#/simple/setup" };

describe("simple: setup", { skip: browserSkip }, () => {
  test("says that it is being built and leads to the setup that works", async () => {
    await withApp(fresh, async (app) => {
      await expectSimplePage(app, "Setup");
      await app.page.getByRole("link", { name: "Open in expert mode" }).click();
      await app.page.locator('main .page-inner h1').waitFor();
      assert.match(app.page.url(), /#\/setup$/);
    });
  });

  test("on a phone, in German, dark", async () => {
    await withApp({ ...fresh, ...PHONE, locale: "de-DE", colorScheme: "dark" }, async (app) => { await expectSimplePage(app, "Einrichtung"); });
  });
});
