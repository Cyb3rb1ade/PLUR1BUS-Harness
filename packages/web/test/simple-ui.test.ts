// The building blocks of the simple view (src/simple/ui/), on their page in gallery builds: `#/simple/gallery`.
import assert from "node:assert/strict";
import { after, before, describe, test } from "node:test";
import { expectAxeClean } from "./axe.ts";
import { browserSkip, setup, teardown } from "./harness.ts";
import { PHONE, smallestTarget, withSimple } from "./simple-harness.ts";

before(setup);
after(teardown);

describe("simple building blocks", { skip: browserSkip }, () => {
  for (const colorScheme of ["light", "dark"] as const) {
    for (const size of [{ width: 1440, height: 900 }, PHONE, { width: 320, height: 640 }]) {
      test(`all of them, ${colorScheme}, ${size.width} px: axe, targets, no sideways scrolling`, async () => {
        await withSimple("gallery", { ...size, lang: "de", colorScheme }, async ({ page, problems }) => {
          await page.getByRole("button", { name: "Details zeigen" }).click();
          await page.getByRole("button", { name: "Vergessen", exact: true }).click();
          await page.getByRole("group", { name: "Wirklich vergessen?" }).waitFor();
          assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= document.documentElement.clientWidth), true);
          assert.ok((await smallestTarget(page)) >= 24);
          await expectAxeClean(page, `gallery ${colorScheme} ${size.width}`);
          assert.deepEqual(problems, []);
        });
      });
    }
  }

  test("asking again: the safe answer has the focus, Escape means no, and the focus returns to the button", async () => {
    await withSimple("gallery", { lang: "de" }, async ({ page }) => {
      const forget = page.getByRole("button", { name: "Vergessen", exact: true }).first();
      await forget.focus();
      await page.keyboard.press("Enter");
      await page.waitForFunction(() => document.activeElement?.textContent === "Behalten");
      await page.keyboard.press("Escape");
      await page.getByRole("group", { name: "Wirklich vergessen?" }).waitFor({ state: "detached" });
      await page.waitForFunction(() => document.activeElement?.textContent === "Vergessen");
      assert.equal(await page.locator("#calls").innerText(), "Vergessen: 0");
    });
  });

  test("asking again: a double click runs the action once; a failure stays on screen and can be tried again", async () => {
    await withSimple("gallery", { lang: "de" }, async ({ page }) => {
      const ask = page.getByRole("group", { name: "Wirklich vergessen?" });
      await page.getByRole("button", { name: "Vergessen", exact: true }).click();
      await ask.locator('[data-kind="danger"]').evaluate((b: HTMLElement) => { b.click(); b.click(); });
      await ask.waitFor({ state: "detached" });
      assert.equal(await page.locator("#calls").innerText(), "Vergessen: 1");

      await page.getByRole("button", { name: "Vergessen mit Fehler" }).click();
      await ask.locator('[data-kind="danger"]').click();
      await ask.getByRole("alert").waitFor();
      assert.equal(await ask.getByRole("alert").innerText(), "Das hat nicht geklappt. Es wurde nichts geändert.");
      await ask.getByRole("button", { name: "Behalten" }).click();
      await ask.waitFor({ state: "detached" });
    });
  });

  test("details stay closed until asked for", async () => {
    await withSimple("gallery", { lang: "de" }, async ({ page }) => {
      assert.equal(await page.getByText("shell.exec").count(), 0);
      const toggle = page.getByRole("button", { name: "Details zeigen" });
      assert.equal(await toggle.getAttribute("aria-expanded"), "false");
      await toggle.click();
      await page.getByText("shell.exec").waitFor();
      await page.getByRole("button", { name: "Details ausblenden" }).click();
      assert.equal(await page.getByText("shell.exec").count(), 0);
    });
  });

  test("a choice is one stop for Tab and moves with the arrow keys; a switch says whether it is on", async () => {
    await withSimple("gallery", { lang: "de" }, async ({ page }) => {
      const group = page.getByRole("radiogroup", { name: "Denkt mit" });
      assert.equal(await group.locator('[tabindex="0"]').count(), 1);
      await group.getByRole("radio", { name: "Claude" }).focus();
      await page.keyboard.press("ArrowRight");
      assert.equal(await group.getByRole("radio", { name: "ChatGPT" }).getAttribute("aria-checked"), "true");
      await page.waitForFunction(() => document.activeElement?.textContent === "ChatGPT");
      await page.keyboard.press("End");
      assert.equal(await group.getByRole("radio", { name: "Dieser Rechner" }).getAttribute("aria-checked"), "true");
      await page.keyboard.press("ArrowRight");
      assert.equal(await group.getByRole("radio", { name: "Claude" }).getAttribute("aria-checked"), "true", "wraps around");

      const sw = page.getByRole("switch", { name: "Neues merken" });
      assert.equal(await sw.getAttribute("aria-checked"), "true");
      await sw.focus();
      await page.keyboard.press("Space");
      assert.equal(await sw.getAttribute("aria-checked"), "false");
    });
  });
});
