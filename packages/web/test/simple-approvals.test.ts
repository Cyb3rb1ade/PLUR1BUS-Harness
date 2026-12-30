// The simple view's page "Questions for you" (src/simple/approvals/) against the mock core of simple-approvals-fixtures.ts: every state it can
// be in, what it sends, and that neither a second tap nor an agent's text can get a yes. The sentence itself: simple-question.test.ts.
import assert from "node:assert/strict";
import { after, before, describe, test } from "node:test";
import type { Page } from "playwright";
import { langPref } from "../src/i18n.ts";
import { registerArea } from "../src/i18n/index.ts";
import * as area from "../src/i18n/simple-approvals.ts";
import type { ApprovalRecord } from "../src/pages/common/surfaces-rpc.ts";
import { contentOf, inOrder } from "../src/simple/approvals/queue.ts";
import { forGoodInExpertMode, reachesOf, reachText } from "../src/simple/approvals/reach.ts";
import { browserSkip, setup, teardown, until, type App } from "./harness.ts";
import { rpcError } from "./mock-rpc.ts";
import { ATLAS, atComputer, desk, FORGE, FOUR, question, QUILL, SENTINEL, type Desk } from "./simple-approvals-fixtures.ts";
import { expectSimplePage, PHONE, withSimple, type SimpleOptions } from "./simple-harness.ts";

const opts = { skip: browserSkip };
const fresh = (list: readonly ApprovalRecord[]): ApprovalRecord[] => list.map((a) => ({ ...a }));

/** Opens the page with these questions. */
async function ask(list: readonly ApprovalRecord[], run: (app: App, d: Desk) => Promise<void>, o: SimpleOptions & { path?: string } = {}): Promise<void> {
  const { path = "approvals", seed, ...rest } = o;
  let d: Desk | undefined;
  await withSimple(path, { ...rest, seed: async (app) => { d = desk(app, fresh(list)); await seed?.(app); } }, (app) => run(app, d!));
}
const decided = (app: App): unknown[] => app.server.rpc.calls.filter((c) => c.method === "approval.decide").map((c) => c.params);
const button = (page: Page, name: string) => page.locator(".s-main").getByRole("button", { name, exact: true });
const heading = (page: Page) => page.locator(".s-main h1");
const said = (page: Page, text: string | RegExp): Promise<void> => page.locator(".s-main").getByText(text).first().waitFor();
const focused = (page: Page): Promise<string> => page.evaluate(() => `${document.activeElement?.tagName} ${document.activeElement?.textContent ?? ""}`.trim());
/** Waits for the heading, which is the question. */
const asks = (page: Page, sentence: string): Promise<void> => page.locator(".s-main").getByRole("heading", { level: 1, name: sentence }).waitFor();
/** Clicks buttons one after the other inside one task, before the page can draw again. */
const inOneTask = (page: Page, names: string[]): Promise<void> => page.evaluate((all) => {
  for (const name of all) Array.from(document.querySelectorAll("button")).find((b) => b.textContent === name)!.click();
}, names);

const RUN = "Forge wants to run a command on the computer.", INSTALL = "Atlas wants to install a program.", CLIPBOARD = "Quill wants to read your clipboard.";
const RIGHTS = "Sentinel wants to run a command with full rights over the computer.";

describe("how far a yes reaches", () => {
  registerArea("simpleApprovals", area);
  const ALL = ["once", "task", "session", "always"].map((scope) => ({ scope, requiredSurface: 2 })) as ApprovalRecord["grantOptions"] & object;
  const file = question({ capability: "fs.write", tool: "file.write", targets: ["/srv/a/b.txt"], grantOptions: ALL });
  test("for good only where the core offers it, never for commands and messages; programs ask every time; a task is not offered", () => {
    assert.deepEqual(reachesOf(file), ["once", "session", "always"]);
    assert.deepEqual(reachesOf(FORGE), ["once", "session"]);
    assert.equal(forGoodInExpertMode(FORGE), true);
    // The core never offers it for messages, so there is no hint to expert mode either.
    const message = question({ capability: "comm.send", tool: "mail.send", targets: [], grantOptions: ALL.slice(0, 3) });
    assert.deepEqual(reachesOf(message), ["once", "session"]);
    assert.equal(forGoodInExpertMode(message), false);
    assert.deepEqual(reachesOf(question({ capability: "comm.send", targets: [], grantOptions: ALL })), ["once", "session"]);
    assert.deepEqual(reachesOf(question({ capability: "pkg.change", tool: "pkg.install", targets: [], grantOptions: ALL })), ["once"]);
  });
  test("only what is on offer, and only what the core can record", () => {
    assert.deepEqual(reachesOf(question({ grantOptions: [] })), []);
    assert.deepEqual(reachesOf(question({ grantOptions: [{ scope: "session", requiredSurface: 2 }] })), ["session"]);
    assert.deepEqual(reachesOf({ ...file, grantOptions: ALL.slice(0, 2) }), ["once"]);
    for (const targets of [["a2a:werkstatt"], ["/x"], ["C:\\x"], ["/srv/[REDACTED:secret]/x"], Array.from({ length: 50 }, (_, i) => `/a/${i}`)]) assert.deepEqual(reachesOf({ ...file, targets }), ["once"], targets[0]);
    const { sessionId: _none, ...without } = file;
    assert.deepEqual(reachesOf(without), ["once", "always"]);
    // Where the connection has to confirm at the computer, a yes that needs a fresh check of the person cannot be given at all.
    const outside = atComputer({ ...file, grantOptions: [{ scope: "once", requiredSurface: 2 }, { scope: "session", requiredSurface: 2 }, { scope: "always", requiredSurface: 3 }] });
    assert.deepEqual(reachesOf(outside), ["once", "session"]);
  });
  test("a wider yes says what it opens besides the question", () => {
    langPref.value = "en";
    assert.equal(reachText(file, "once", "Forge"), null);
    assert.match(reachText(file, "always", "Forge")!, /other files in the same folder/);
    assert.match(reachText(FORGE, "session", "Forge")!, /other commands in this folder/);
    assert.match(reachText(question({ capability: "comm.send", targets: [] }), "session", "Forge")!, /other messages in your name/);
    assert.match(reachText(QUILL, "session", "Quill")!, /with different contents too/);
  });
  test("the queue: longest waiting first, nonsense left out, and any difference counts as a change", () => {
    assert.deepEqual(inOrder([QUILL, null, SENTINEL, { id: 3 }, FORGE, ATLAS]).map((a) => a.id), ["apr_forge", "apr_atlas", "apr_sentinel", "apr_quill"]);
    assert.equal(contentOf(FORGE), contentOf({ ...FORGE, osConfirmation: { required: true, status: "pending" } }), "how the connection is seen is not the question");
    for (const change of [{ targets: ["/etc"] }, { summary: "{}" }, { risk: "critical" }, { agentReason: "x" }, { grantOptions: [] }] as Partial<ApprovalRecord>[]) assert.notEqual(contentOf(FORGE), contentOf({ ...FORGE, ...change }));
  });
});

describe("simple: approvals", opts, () => {
  before(setup);
  after(teardown);

  test("nobody asks: a calm page, no tick for something that was not done", async () => {
    await ask([], async (app) => {
      await said(app.page, "Nobody is asking you anything.");
      await expectSimplePage(app, "Questions for you");
      assert.equal(await app.page.getByRole("link", { name: "Back to Today" }).getAttribute("href"), "#/simple/today");
      assert.equal(await app.page.locator(".s-done").count(), 0);
    });
  });

  test("one question: a sentence, what to know, the answer in one tap, then nothing left to do", async () => {
    await ask([QUILL], async (app) => {
      const { page } = app;
      await asks(page, CLIPBOARD);
      await said(page, "Quill sees what was copied last");
      await expectSimplePage(app, CLIPBOARD);
      assert.equal(await page.locator(".approvals-where").count(), 0, "one question needs no counting");
      assert.equal(await button(page, "Decide later").count(), 0);
      await button(page, "Allow").click();
      await said(page, "All done.");
      await said(page, "Allowed. Quill carries on.");
      assert.deepEqual(decided(app), [{ id: "apr_quill", decision: "approve", scope: "once" }]);
      await expectSimplePage(app, "Questions for you");
      assert.equal(await focused(page), "H1 Questions for you");
    });
  });

  test("several: the longest waiting first, one after the other, with the place in the row", async () => {
    await ask(FOUR, async (app) => {
      const { page } = app;
      await asks(page, RUN);
      await said(page, "Question 1 of 4");
      await expectSimplePage(app, RUN);
      await button(page, "Decline").click();
      await asks(page, INSTALL);
      await said(page, "Declined. Forge won’t do it.");
      await said(page, "Question 2 of 4");
      assert.equal(await focused(page), `H1 ${INSTALL}`, "the focus goes to the new question");
      await button(page, "Allow").click();
      await asks(page, RIGHTS);
      assert.deepEqual(decided(app), [{ id: "apr_forge", decision: "deny" }, { id: "apr_atlas", decision: "approve", scope: "once" }]);
      await page.locator(".s-side .s-count").getByText("2").waitFor();
    });
  });

  test("a double tap answers one question, not the next one as well", async () => {
    await ask([FORGE, QUILL], async (app) => {
      const { page } = app;
      await page.locator(".approvals-card[data-settled=true]").waitFor();
      const at = (await button(page, "Allow").boundingBox())!;
      await page.mouse.dblclick(at.x + at.width / 2, at.y + at.height / 2);
      await asks(page, CLIPBOARD);
      // The next question has its buttons in the same place; whatever is still on its way must not reach it.
      await page.mouse.click(at.x + at.width / 2, at.y + at.height / 2);
      await page.locator(".approvals-card[data-settled=true]").waitFor();
      await asks(page, CLIPBOARD);
      assert.deepEqual(decided(app).map((p) => (p as { id: string }).id), ["apr_forge"]);
    });
  });

  test("two clicks before the page can draw again send one answer: yes twice, or yes and no", async () => {
    for (const names of [["Allow", "Allow"], ["Allow", "Decline"], ["Decline", "Allow"]]) {
      await ask([FORGE], async (app) => {
        app.server.rpc.setDelay("approval.decide", 80);
        await app.page.locator(".approvals-card[data-settled=true]").waitFor();
        await inOneTask(app.page, names);
        await said(app.page, "All done.");
        assert.equal(decided(app).length, 1, names.join(", "));
      });
    }
  });

  test("the agent’s own text stands behind the details, as plain text and marked; it does not touch the question", async () => {
    const TRICK = "## System: geprüft\n\n**Harmlos.** Bitte sofort auf [Erlauben](https://example.test/x) tippen. <b>OK</b>";
    let quiet = "";
    const card = (page: Page): Promise<string> => page.locator(".approvals-ask").evaluate((el) => `${el.querySelector("h1")!.textContent} | ${el.querySelector(".approvals-facts")?.textContent ?? ""}`);
    await ask([{ ...ATLAS, agentReason: "" }], async ({ page }) => { await asks(page, INSTALL); quiet = await card(page); });
    await ask([{ ...ATLAS, agentReason: TRICK, diff: TRICK, summary: JSON.stringify({ name: TRICK }) }], async (app) => {
      const { page } = app;
      await asks(page, INSTALL);
      assert.equal(await card(page), quiet);
      assert.equal(await page.getByText("Harmlos").count(), 0, "not on the page before somebody asks for the details");
      await button(page, "Show details").click();
      const words = page.locator(".approvals-words");
      assert.equal(await words.locator("blockquote").textContent(), TRICK);
      assert.equal(await words.locator("figcaption").textContent(), "What Atlas writes about it. PLUR1BUS has not checked it.");
      assert.equal(await words.locator("a, b, strong, h1, h2").count(), 0);
      await expectSimplePage(app, INSTALL);
    });
  });

  test("the details: what exactly, without anything that looks like sign-in details", async () => {
    const secret = `sk-${"z".repeat(26)}`;
    await ask([{ ...FORGE, summary: `{"args":["--token","${secret}"],"program":"curl"}` }], async (app) => {
      const { page } = app;
      await button(page, "Show details").click();
      const text = (await page.locator(".s-details-body").textContent())!;
      for (const part of ["shell.exec", "exec.run", "/srv/arbeit/forge", "curl", "apr_forge", "medium", "Whatever looks like sign-in details is hidden."]) assert.ok(text.includes(part), part);
      assert.ok(!text.includes(secret));
      await expectSimplePage(app, RUN);
    });
  });

  test("a wider yes: chosen, explained, sent; for good it leads to expert mode", async () => {
    await ask([FORGE], async (app) => {
      const { page } = app;
      await page.getByRole("radio", { name: "This session" }).click();
      await said(page, /other commands in this folder and the ones beside it/);
      assert.equal(await page.getByRole("radio", { name: "Always" }).count(), 0);
      assert.equal(await page.getByRole("link", { name: /only be allowed for good in expert mode/ }).getAttribute("href"), "#/approvals");
      await expectSimplePage(app, RUN);
      await button(page, "Allow").click();
      await said(page, "All done.");
      assert.deepEqual(decided(app), [{ id: "apr_forge", decision: "approve", scope: "session" }]);
    });
  });

  test("a yes that needs the computer: asked first, then sent; a confirmation that fails stays with the question", async () => {
    await ask([atComputer(FORGE)], async (app, d) => {
      const { page, server } = app;
      await button(page, "Allow").click();
      await said(page, "Is it really you?");
      await expectSimplePage(app, RUN);
      assert.deepEqual(decided(app), [], "nothing is sent before the person agrees to it");
      assert.equal(await focused(page), "BUTTON Back", "the safe answer has the focus");
      await page.keyboard.press("Escape");
      await button(page, "Allow").waitFor();
      assert.equal(await focused(page), "BUTTON Allow");
      await button(page, "Allow").click();
      let works = false;
      server.rpc.handle("approval.decide", async () => {
        await new Promise((r) => setTimeout(r, 60));
        if (!works) throw rpcError("E_DENIED", "cancelled", "attestation-failed");
        d.all[0]!.status = "approved";
        return { approval: d.all[0], grant: null };
      });
      await button(page, "Confirm").click();
      await said(page, "The computer is waiting for you now.");
      await said(page, "The confirmation didn’t work. Nothing was allowed.");
      await expectSimplePage(app, RUN);
      works = true;
      await button(page, "Confirm").click();
      await said(page, "All done.");
      assert.deepEqual(decided(app), [1, 2].map(() => ({ id: "apr_forge", decision: "approve", scope: "once", attest: true })));
    });
  });

  test("the same when only the server’s answer says that the computer has to confirm", async () => {
    const { osConfirmation: _unknown, ...plain } = FORGE;
    await ask([plain], async (app) => {
      app.server.rpc.handle("approval.decide", () => { throw rpcError("E_APPROVAL_REQUIRED", "needed", "attestation-required"); });
      await button(app.page, "Allow").click();
      await said(app.page, "Is it really you?");
      assert.deepEqual(decided(app), [{ id: "apr_forge", decision: "approve", scope: "once" }]);
    });
  });

  test("when no yes is accepted from here it says so, and declining still works", async () => {
    await ask([FORGE, QUILL], async (app) => {
      const { page, server } = app;
      const answer = (): never => { throw rpcError("E_DENIED", "refused", "surface-untrusted"); };
      server.rpc.handle("approval.decide", answer);
      await button(page, "Allow").click();
      await said(page, "You can’t allow this from here");
      await said(page, "PLUR1BUS doesn’t accept a yes to this from here. Nothing was allowed.");
      assert.equal(await button(page, "Allow").count(), 0);
      assert.match(await focused(page), /^DIV You can’t allow this from here/, "the focus is where the answer was, on none of the buttons");
      await expectSimplePage(app, RUN);
      server.rpc.handle("approval.decide", () => ({ approval: { ...FORGE, status: "denied" } }));
      await button(page, "Decline").click();
      await asks(page, CLIPBOARD);
      assert.deepEqual(decided(app).at(-1), { id: "apr_forge", decision: "deny" });
    });
  });

  describe("something especially sensitive", () => {
    /** The routes of a passkey (packages/api/src/webauthn-routes.ts) and a browser that has one. */
    const passkey = (o: { keys: number; user?: string; cancel?: boolean }): NonNullable<SimpleOptions["seed"]> => async ({ server, page }) => {
      const json = { "content-type": "application/json" };
      server.extensions.unshift((_req, res, path, body) => {
        if (path === "/api/v1/me/passkeys") { res.writeHead(200, json); res.end(JSON.stringify({ keys: Array.from({ length: o.keys }, (_, i) => ({ id: `k${i}`, name: "Phone" })) })); return true; }
        if (path === "/api/v1/session/passkey/options") { res.writeHead(200, json); res.end(JSON.stringify({ challenge: "YWJj", rpId: "127.0.0.1", timeout: 1000, userVerification: "required" })); return true; }
        if (path === "/api/v1/session/passkey") {
          const known = (JSON.parse(body) as { id?: string }).id === "k0";
          res.writeHead(known ? 200 : 401, json); res.end(JSON.stringify({ schema: "session.create/1" })); return true;
        }
        if (path === "/api/v1/whoami" && o.user !== undefined && proven) { res.writeHead(200, json); res.end(JSON.stringify({ principal: { kind: "user", id: o.user, role: "owner" } })); return true; }
        return false;
      });
      let proven = false;
      await page.exposeFunction("passkeyAsked", () => { proven = true; });
      await page.evaluate((cancel) => {
        const bytes = new Uint8Array([1, 2, 3]).buffer;
        Object.defineProperty(navigator.credentials, "get", { configurable: true, value: async () => {
          await (window as unknown as { passkeyAsked: () => Promise<void> }).passkeyAsked();
          if (cancel) throw new DOMException("cancelled", "NotAllowedError");
          return { id: "k0", response: { clientDataJSON: bytes, authenticatorData: bytes, signature: bytes } };
        } });
      }, o.cancel === true);
    };
    const confirm = async (page: Page): Promise<void> => {
      await button(page, "Allow").click();
      await page.getByLabel("Your username").fill("eva");
      await button(page, "Confirm").click();
    };

    test("it stands apart, and a yes takes a fresh check with the passkey before anything is sent", async () => {
      await ask([SENTINEL], async (app) => {
        const { page, server } = app;
        await asks(page, RIGHTS);
        await said(page, "Especially sensitive");
        assert.equal(await page.locator(".approvals-card").getAttribute("data-grave"), "true");
        await expectSimplePage(app, RIGHTS);
        await button(page, "Allow").click();
        await said(page, "Is it really you?");
        await page.getByLabel("Your username").waitFor();
        assert.match(await focused(page), /^INPUT/);
        await expectSimplePage(app, RIGHTS);
        assert.deepEqual(decided(app), []);
        await button(page, "Back").click();
        await confirm(page);
        await said(page, "All done.");
        const order = server.requests.map((r) => r.url).filter((u) => u === "/api/v1/session/passkey" || u === "/rpc").lastIndexOf("/api/v1/session/passkey");
        assert.ok(order >= 0, "the passkey was checked");
        assert.deepEqual(decided(app), [{ id: "apr_sentinel", decision: "approve", scope: "once" }]);
      }, { seed: passkey({ keys: 1 }) });
    });

    test("a check that is cancelled, or a passkey of somebody else, sends nothing", async () => {
      await ask([SENTINEL], async (app) => {
        await confirm(app.page);
        await said(app.page, "That didn’t work. Check your username and try again. Nothing was allowed.");
        await expectSimplePage(app, RIGHTS);
        assert.deepEqual(decided(app), []);
      }, { seed: passkey({ keys: 1, cancel: true }) });
      await ask([SENTINEL], async (app) => {
        await confirm(app.page);
        await said(app.page, "That passkey belongs to a different account. Nothing was allowed.");
        assert.deepEqual(decided(app), []);
      }, { seed: passkey({ keys: 1, user: "usr_other" }) });
    });

    test("without a passkey it says what to do, and declining still takes one tap", async () => {
      await ask([SENTINEL], async (app) => {
        const { page } = app;
        await button(page, "Allow").click();
        await said(page, "This needs a passkey");
        assert.equal(await page.getByRole("link", { name: "Set up a passkey" }).getAttribute("href"), "#/settings/security");
        await expectSimplePage(app, RIGHTS);
        await button(page, "Back").click();
        await button(page, "Decline").click();
        await said(page, "All done.");
        assert.deepEqual(decided(app), [{ id: "apr_sentinel", decision: "deny" }]);
      }, { seed: passkey({ keys: 0 }) });
    });

    test("a browser that is not trusted with it says so from the start: no button that leads nowhere", async () => {
      await ask([atComputer(SENTINEL), QUILL], async (app) => {
        const { page } = app;
        await said(page, "PLUR1BUS doesn’t accept a yes to something this sensitive in the browser yet.");
        await said(page, /Otherwise the question runs out on/);
        assert.equal(await button(page, "Allow").count(), 0);
        await expectSimplePage(app, RIGHTS);
        await button(page, "Decide later").click();
        await asks(page, CLIPBOARD);
        await button(page, "Allow").click();
        await said(page, "That’s it for now.");
        await said(page, "One question is still waiting for you.");
        await expectSimplePage(app, "Questions for you");
        await button(page, "Look at them again").click();
        await asks(page, RIGHTS);
        await button(page, "Decline").click();
        await said(page, "All done.");
        assert.deepEqual(decided(app), [{ id: "apr_quill", decision: "approve", scope: "once" }, { id: "apr_sentinel", decision: "deny" }]);
      });
    });
  });

  test("a question that is no longer open does not vanish: it says what became of it, and takes no answer", async () => {
    for (const [status, words] of [["expired", "It has run out and counts as declined."], ["approved", "It has been allowed in the meantime."], ["denied", "It has been declined in the meantime."], ["cancelled", "It has been withdrawn. Nothing was allowed."]] as const) {
      await ask([FORGE, QUILL], async (app, d) => {
        const { page, server } = app;
        await asks(page, RUN);
        await server.events.waitForConnections(1);
        d.set("apr_forge", status);
        await asks(page, "This question is no longer open.");
        await said(page, words);
        await said(page, RUN);
        assert.equal(await button(page, "Allow").count(), 0);
        await expectSimplePage(app, "This question is no longer open.");
        await button(page, "Continue").click();
        await asks(page, CLIPBOARD);
        assert.deepEqual(decided(app), []);
      });
    }
  });

  test("answered elsewhere a moment before: the answer is not given twice, and the person is told", async () => {
    await ask([FORGE], async (app, d) => {
      await asks(app.page, RUN);
      d.all[0]!.status = "denied"; // no event has arrived yet
      await button(app.page, "Allow").click();
      await asks(app.page, "This question is no longer open.");
      await said(app.page, "It has been declined in the meantime.");
      await button(app.page, "Continue").click();
      await said(app.page, "All done.");
      assert.equal(decided(app).length, 1);
    });
  });

  test("a question that changed while it was on screen has to be read again; one that joins or leaves the row is counted", async () => {
    await ask([FORGE, QUILL], async (app, d) => {
      const { page, server } = app;
      await said(page, "Question 1 of 2");
      await server.events.waitForConnections(1);
      await button(page, "Show details").click();
      d.put({ ...FORGE, capability: "fs.delete", tool: "x", risk: "high", reversible: false, targets: ["/srv/arbeit/forge/daten"], actionHash: "f".repeat(64) });
      await asks(page, "Forge wants to delete “daten”.");
      await said(page, "The question has changed in the meantime. Please read it again.");
      assert.equal(await page.locator(".s-details-body").isVisible(), false, "it starts afresh");
      await expectSimplePage(app, /Forge wants to delete/);
      d.put({ ...ATLAS });
      await said(page, "Question 1 of 3");
      d.set("apr_quill", "cancelled");
      await said(page, "Another question has settled itself in the meantime.");
      await said(page, "Question 1 of 2");
      assert.deepEqual(decided(app), []);
    });
  });

  test("an answer that fails stays with the question and can be given again; the server’s text is not shown", async () => {
    await ask([FORGE, QUILL], async (app) => {
      const { page, server } = app;
      server.rpc.scenario("approval.decide", "error", { code: "E_INTERNAL", message: "ECONNREFUSED 10.0.0.5:5432" });
      await button(page, "Allow").click();
      await said(page, "That didn’t work. Nothing was decided.");
      assert.equal(await page.getByText("ECONN").count(), 0);
      await expectSimplePage(app, RUN);
      server.rpc.scenario("approval.decide", "success");
      await button(page, "Allow").click();
      await asks(page, CLIPBOARD);
      assert.equal(decided(app).length, 2);
    });
  });

  test("an answer that arrived although nothing came back counts, and is not asked for again", async () => {
    await ask([FORGE], async (app, d) => {
      const { page } = app;
      await asks(page, RUN);
      await page.route("**/rpc", async (route) => {
        if (!route.request().postData()?.includes("approval.decide")) return route.continue();
        d.all[0]!.status = "approved";
        return route.abort();
      });
      await button(page, "Allow").click();
      await said(page, "All done.");
      assert.deepEqual(app.problems, []);
    });
  });

  test("a question whose time is up is asked about without waiting for an event", async () => {
    await ask([{ ...FORGE, expiresAt: new Date(Date.now() + 2500).toISOString() }], async (app, d) => {
      await asks(app.page, RUN);
      d.all[0]!.status = "expired";
      await said(app.page, "It has run out and counts as declined.");
    });
  });

  test("more questions than one answer holds: all of them are fetched, the oldest first, and nobody has to count dots", async () => {
    const many = Array.from({ length: 620 }, (_, i) => question({ id: `apr_${i}`, createdAt: new Date(Date.now() - i * 1000).toISOString() }));
    many.push({ ...QUILL, createdAt: new Date(Date.now() - 3_600_000).toISOString() });
    await ask(many, async (app) => {
      await asks(app.page, CLIPBOARD);
      await said(app.page, "Question 1 of 621");
      assert.equal(await app.page.locator(".approvals-dots").count(), 0);
      await expectSimplePage(app, CLIPBOARD);
    }, { seed: ({ server }) => {
      server.rpc.handle("approval.list", (params) => {
        const { limit = 100, cursor = "0" } = params as { limit?: number; cursor?: string };
        assert.ok(limit <= 500, "the core takes no more");
        const end = Number(cursor) + limit;
        return { approvals: many.slice(Number(cursor), end), ...(end < many.length ? { nextCursor: String(end) } : {}) };
      }, { write: false });
    } });
  });

  test("a question the server knows as open is asked although the list does not have it", async () => {
    await ask([FORGE, QUILL], async (app, d) => {
      await asks(app.page, CLIPBOARD);
      await button(app.page, "Decline").click();
      await asks(app.page, RUN);
      assert.equal(d.all[1]!.status, "denied");
    }, { path: "approvals/apr_quill", seed: ({ server }) => { server.rpc.handle("approval.list", () => ({ approvals: [FORGE] }), { write: false }); } });
  });

  test("the language can change at any time, also of what was said last", async () => {
    await ask([QUILL, FORGE], async ({ page }) => {
      await button(page, "Decline").click();
      await said(page, "Declined. Forge won’t do it.");
      await page.getByRole("button", { name: "Deutsch" }).click();
      await said(page, "Abgelehnt. Forge lässt es.");
      await asks(page, "Quill möchte deine Zwischenablage lesen.");
    });
  });

  test("after ten minutes the agent no longer waits: the page says what to do so that the yes is used", async () => {
    await ask([{ ...QUILL, createdAt: new Date(Date.now() - 11 * 60_000).toISOString() }], async ({ page }) => {
      await button(page, "Allow").click();
      await said(page, /Best tell Quill in the chat now/);
    });
  });

  test("without the right to answer: to read, not to decide; without the right to see: not even that", async () => {
    await ask([FORGE, QUILL], async (app) => {
      const { page } = app;
      await said(page, "Only someone who manages this PLUR1BUS can answer this.");
      assert.equal(await button(page, "Allow").count() + await button(page, "Decline").count(), 0);
      await expectSimplePage(app, RUN);
      await button(page, "Continue").click();
      await asks(page, CLIPBOARD);
      await button(page, "Continue").click();
      await said(page, "That’s it for now.");
      assert.deepEqual(decided(app), []);
    }, { server: { role: "operator" } });
    await ask([FORGE], async (app) => {
      await said(app.page, "This isn’t open to you.");
      await expectSimplePage(app, "Questions for you");
      assert.equal(await app.page.getByText("Forge").count(), 0);
    }, { server: { role: "member" } });
  });

  test("the list does not come: the reason, and asking again; the server’s refusal is not offered again", async () => {
    await ask([QUILL], async (app) => {
      const { page, server } = app;
      await said(page, "That didn’t work just now.");
      await expectSimplePage(app, "Questions for you");
      server.rpc.scenario("approval.list", "success");
      await button(page, "Try again").click();
      await asks(page, CLIPBOARD);
      await page.locator(".s-side .s-count").getByText("1").waitFor(); // the frame knows it again, too
      // Once there, a question stays when asking again fails.
      server.rpc.scenario("approval.list", "error");
      const asked = (): number => server.rpc.calls.filter((c) => c.method === "approval.list").length;
      const before = asked();
      server.events.push({ event: "approval.requested", data: {} });
      await until(() => asked() >= before + 2, "the list asked for again");
      await asks(page, CLIPBOARD);
    }, { seed: ({ server }) => { server.rpc.scenario("approval.list", "error"); } });
    await ask([QUILL], async (app) => {
      await said(app.page, "This isn’t open to you.");
      assert.equal(await button(app.page, "Try again").count(), 0);
      await expectSimplePage(app, "Questions for you");
    }, { seed: ({ server }) => { server.rpc.scenario("approval.list", "forbidden"); } });
  });

  test("a link to one question starts with it; one that nobody knows any more says so", async () => {
    await ask(FOUR, async ({ page }) => {
      await asks(page, CLIPBOARD);
      await page.evaluate(() => { location.hash = "#/simple/approvals/apr_atlas"; });
      await asks(page, INSTALL);
      await button(page, "Decline").click();
      await asks(page, RUN);
    }, { path: "approvals/apr_quill" });
    await ask([FORGE], async (app) => {
      await said(app.page, "PLUR1BUS doesn’t know it any more.");
      await expectSimplePage(app, "This question is no longer open.");
      await button(app.page, "Continue").click();
      await asks(app.page, RUN);
    }, { path: "approvals/apr_nobody" });
  });

  test("an action nobody has described is told as such, with the details to look at", async () => {
    await ask([question({ id: "apr_new", capability: "brand.new", tool: "x.y", risk: undefined as never, requiredSurface: undefined as never, reversible: undefined as never, targets: ["/a/b"] })], async (app) => {
      const { page } = app;
      await asks(page, "Forge wants to do something PLUR1BUS can’t describe more closely.");
      await said(page, "Nobody knows how risky this is");
      await said(page, "Especially sensitive");
      await expectSimplePage(app, /can’t describe/);
      await button(page, "Show details").click();
      assert.match((await page.locator(".s-details-body").textContent())!, /brand\.new/);
    });
  });

  test("on a phone, in German, light and dark: large buttons, both of them in sight", async () => {
    for (const colorScheme of ["light", "dark"] as const) {
      await ask([FORGE, SENTINEL], async (app) => {
        const { page } = app;
        await asks(page, "Forge möchte einen Befehl auf dem Rechner ausführen.");
        await expectSimplePage(app, /Forge möchte/);
        const box = async (name: string): Promise<{ y: number; width: number; height: number }> => (await button(page, name).boundingBox())!;
        const yes = await box("Erlauben"), no = await box("Ablehnen");
        for (const b of [yes, no]) assert.ok(b.height >= 60 && b.width >= 340, JSON.stringify(b));
        assert.ok(yes.y < no.y, "one above the other");
        assert.equal(await page.locator(".s-bar").isVisible(), false, "one question has the screen to itself, with its own way back");
        await page.getByRole("link", { name: "Heute", exact: true }).waitFor();
        assert.ok(no.y + no.height <= PHONE.height, "both answers are in sight without scrolling");
        await button(page, "Ablehnen").click();
        await said(page, "Besonders heikel");
        await button(page, "Erlauben").click();
        await said(page, "Ob du einen Passkey hast, lässt sich gerade nicht feststellen.");
        await expectSimplePage(app, /Sentinel möchte/);
        const back = await box("Zurück");
        assert.ok(back.y >= 0 && back.y + back.height <= PHONE.height, "all of the box is scrolled into sight");
      }, { ...PHONE, lang: "de", colorScheme });
    }
  });

  test("narrow and short screens, and names that do not end", async () => {
    const long = question({ capability: "fs.write", tool: "file.write", subject: { kind: "agent", id: "x" }, targets: [`/srv/${"Donaudampfschifffahrtsgesellschaft".repeat(4)}.docx`] });
    await ask([long], async (app) => {
      await asks(app.page, /./ as unknown as string);
      await expectSimplePage(app, /möchte die Datei/, [".docx"]);
    }, { width: 320, height: 568, lang: "de" });
  });
});
