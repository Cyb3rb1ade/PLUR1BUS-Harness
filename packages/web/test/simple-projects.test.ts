// The simple view's page "Projects" (src/simple/projects/). So far a placeholder that leads to expert mode; the page's own tests go here.
import assert from "node:assert/strict";
import { after, before, describe, test } from "node:test";
import { browserSkip, setup, teardown } from "./harness.ts";
import { expectSimplePage, PHONE, withSimple } from "./simple-harness.ts";

before(setup);
after(teardown);

describe("simple: projects", { skip: browserSkip }, () => {
  test("says that it is being built and leads to the same subject in expert mode", async () => {
    await withSimple("projects", {}, async (app) => {
      await expectSimplePage(app, "Projects");
      assert.equal(await app.page.getByRole("link", { name: "Open in expert mode" }).getAttribute("href"), "#/projects");
    });
  });

  test("on a phone, in German, dark", async () => {
    await withSimple("projects", { ...PHONE, lang: "de", colorScheme: "dark" }, async (app) => {
      await expectSimplePage(app, /./);
      await app.page.getByText("Diese Seite entsteht gerade.").waitFor();
    });
  });
});
