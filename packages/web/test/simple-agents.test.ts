// The simple view's page "Agents" (src/simple/agents/), in a browser against the mock API.
import assert from "node:assert/strict";
import { after, before, describe, test } from "node:test";
import { idFromName } from "../src/simple/agents/data.ts";
import { browserSkip, setup, teardown, type App } from "./harness.ts";
import { rpcError } from "./mock-rpc.ts";
import { AGENTS, house, seed } from "./simple-agents-fixtures.ts";
import { expectSimplePage, PHONE, withSimple } from "./simple-harness.ts";

before(setup);
after(teardown);

const DATA = ["Dein Begleiter im Alltag.", "Prüft, was die anderen bauen.", "Schreibt Texte und Anleitungen.", "Ich baue und repariere Software. Ich sage die Dinge direkt."];
const called = (app: App, method: string) => app.server.rpc.calls.filter((c) => c.method === method);
const button = (app: App, name: string) => app.page.getByRole("button", { name, exact: true });
const askButton = (app: App, name: string) => app.page.locator(".s-ask").getByRole("button", { name, exact: true });

describe("simple: agents, the id from a name", () => {
  test("writes umlauts out, drops the rest, cuts long names and keeps reserved words apart", () => {
    assert.equal(idFromName("Jürgen Groß", "x"), "juergen-gross");
    assert.equal(idFromName("  Zoë & Co. ", "x"), "zoe-co");
    assert.equal(idFromName("new", "x"), "new-agent");
    assert.equal(idFromName("Con", "x"), "con-agent");
    assert.equal(idFromName("🤖", "1a2b"), "agent-1a2b");
    const long = idFromName(`${"a".repeat(63)} b`, "x");
    assert.equal(long, "a".repeat(63));
  });
});

describe("simple: agents", { skip: browserSkip }, () => {
  test("no agent yet: says so and offers the first one", async () => {
    await withSimple("agents", { seed: (app) => { house(app, [], []); } }, async (app) => {
      await app.page.getByRole("heading", { name: "No agent yet" }).waitFor();
      await expectSimplePage(app, "Agents");
      assert.equal(await app.page.getByRole("link", { name: "New agent" }).getAttribute("href"), "#/simple/agents/new");
    });
  });

  test("one agent: one card and the way to a new one", async () => {
    await withSimple("agents", { seed: (app) => { house(app, AGENTS.slice(0, 1), []); } }, async (app) => {
      await app.page.getByRole("link", { name: /Bernd/ }).waitFor();
      assert.equal(await app.page.locator(".agents-card").count(), 2);
      await expectSimplePage(app, "Agents", DATA);
    });
  });

  test("several: cards with their state, the archived one apart and brought back after a question", async () => {
    await withSimple("agents", { seed }, async (app) => {
      await app.page.getByRole("link", { name: /Sentinel.*is taking a break/s }).waitFor();
      await app.page.getByRole("heading", { name: "In the archive" }).waitFor();
      await expectSimplePage(app, "Agents", DATA);
      await button(app, "Bring back Quill").click();
      await app.page.getByText("Bring Quill back?").waitFor();
      assert.equal(called(app, "agent.unarchive").length, 0, "nothing happens before the yes");
      await askButton(app, "Bring back").click();
      await app.page.getByText("Quill is back and taking part again.").waitFor();
      await app.page.getByRole("link", { name: /Quill.*is ready/s }).waitFor();
      await expectSimplePage(app, "Agents", DATA);
    });
  });

  test("bringing back a paused agent says that the break stays", async () => {
    await withSimple("agents", { seed: (app) => { house(app, [{ id: "quill", name: "Quill", paused: true, archived: true }], []); } }, async (app) => {
      await button(app, "Bring back Quill").click();
      await askButton(app, "Bring back").click();
      await app.page.getByText("Quill is back, but still taking a break.").waitFor();
    });
  });

  test("one agent's page: defaults, what was allowed beyond them, and taking it back", async () => {
    await withSimple("agents/forge", { seed }, async (app) => {
      await app.page.getByText("Always allowed. More than usual is allowed here.").waitFor();
      const rights = app.page.locator(".agents-rights");
      assert.match(await rights.innerText(), /Also allowed\s+Publish\s+Allowed for one conversation/);
      assert.equal(await rights.getByRole("button", { name: "Always allowed" }).count(), 0, "the page never widens a right");
      assert.equal(await rights.getByRole("radio").count(), 0);
      assert.equal(await rights.getByText("Asks you", { exact: true }).count(), 1, "a single allowed action is not a standing permission");
      await app.page.getByText("Claude", { exact: true }).waitFor();
      await expectSimplePage(app, "Forge", DATA);
      await button(app, "Ask again: Run programs").click();
      await app.page.getByText("Ask you again for “Run programs”?").waitFor();
      await askButton(app, "Ask again").click();
      await app.page.getByText("“Always allowed” can only be set in expert mode.").waitFor();
      assert.deepEqual(called(app, "grant.revoke").map((c) => c.params), [{ id: "g_1" }]);
    });
  });

  test("pause asks first, says what happens, and shows what the core answered", async () => {
    await withSimple("agents/bernd", { seed }, async (app) => {
      await button(app, "Take a break").click();
      await app.page.getByText(/A reply that is being written is finished/).waitFor();
      await askButton(app, "Cancel").click();
      assert.equal(called(app, "agent.pause").length, 0);
      await button(app, "Take a break").click();
      await askButton(app, "Take a break").click();
      await app.page.getByText("Bernd is taking a break now.").waitFor();
      await button(app, "Carry on").waitFor();
      assert.equal(await app.page.getByRole("link", { name: "Go to chat" }).count(), 0);
      await expectSimplePage(app, "Bernd", DATA);
    });
  });

  test("archive asks first; a refusal stays at the question", async () => {
    await withSimple("agents/bernd", { seed }, async (app) => {
      app.server.rpc.handle("agent.archive", () => { throw rpcError("E_DENIED", "denied"); });
      await button(app, "Archive").click();
      await askButton(app, "Archive").click();
      await app.page.getByRole("alert").getByText("You are not allowed to do that.").waitFor();
      assert.equal(await app.page.getByText("is in the archive").count(), 0);
    });
  });

  test("without the grants nothing is claimed about rights", async () => {
    await withSimple("agents/bernd", { seed: (app) => { house(app); app.server.rpc.scenario("grant.list", "error"); } }, async (app) => {
      await app.page.getByRole("button", { name: "Try again" }).waitFor();
      assert.equal(await app.page.getByText("Asks you").count(), 0);
    });
  });

  test("without the right: no buttons that would fail, and no rights", async () => {
    await withSimple("agents/bernd", { seed, server: { role: "viewer" } }, async (app) => {
      await app.page.getByText("Only the people who run this installation see this.").waitFor();
      for (const name of ["Take a break", "Archive", "Ask again"]) assert.equal(await button(app, name).count(), 0, name);
      assert.equal(called(app, "config.get").length + called(app, "grant.list").length, 0);
      await expectSimplePage(app, "bernd");
      await app.page.getByRole("link", { name: "All agents" }).click();
      await app.page.getByRole("heading", { name: "In the archive" }).waitFor();
      assert.equal(await app.page.getByRole("link", { name: "New agent" }).count(), 0);
      assert.equal(await button(app, "Bring back quill").count(), 0);
    });
  });

  test("an operator may pause but not archive", async () => {
    await withSimple("agents/bernd", { seed, server: { role: "operator" } }, async (app) => {
      await button(app, "Take a break").waitFor();
      assert.equal(await button(app, "Archive").count(), 0);
    });
  });

  test("the list failed: says so and reads again on demand", async () => {
    await withSimple("agents", { seed: (app) => { house(app); app.server.rpc.scenario("agent.list", "error"); } }, async (app) => {
      await app.page.getByRole("button", { name: "Try again" }).waitFor();
      app.server.rpc.scenario("agent.list", "success");
      await button(app, "Try again").click();
      await app.page.getByRole("link", { name: /Bernd/ }).waitFor();
    });
  });

  test("an address without an agent", async () => {
    await withSimple("agents/nobody", { seed }, async (app) => {
      await app.page.getByRole("heading", { name: "No such agent" }).waitFor();
      await expectSimplePage(app, "Agents");
    });
  });

  test("a new agent in one step, with what agent.create accepts", async () => {
    await withSimple("agents/new", { seed }, async (app) => {
      await app.page.getByRole("textbox", { name: "Name" }).fill("Jürgen Groß");
      await app.page.getByRole("radio", { name: "Writing" }).click();
      await expectSimplePage(app, "Who is joining?");
      await button(app, "Create").dblclick();
      await app.page.getByRole("heading", { name: "Hi, I’m Jürgen Groß." }).waitFor();
      const calls = called(app, "agent.create");
      assert.equal(calls.length, 1);
      const p = calls[0]!.params as Record<string, unknown>;
      assert.deepEqual(Object.keys(p).sort(), ["displayName", "idempotencyKey", "name", "persona"]);
      assert.equal(p.name, "juergen-gross");
      assert.equal(p.persona, "I write texts. I answer calmly and patiently.");
    });
  });

  test("the name is taken: known here, known only to the core, or too long", async () => {
    await withSimple("agents/new", { seed }, async (app) => {
      const input = app.page.getByRole("textbox", { name: "Name" });
      await input.fill("bernd");
      await app.page.getByRole("alert").getByText("There is already an agent called Bernd.").waitFor();
      assert.equal(await button(app, "Create").isDisabled(), true);
      await input.fill("Quill");
      await app.page.getByRole("alert").getByText(/Quill is in the archive/).waitFor();
      await input.fill("x".repeat(81));
      await app.page.getByRole("alert").getByText("The name may have at most 80 characters.").waitFor();
      app.server.rpc.handle("agent.create", () => { throw rpcError("E_AGENT_EXISTS", "name belongs to a person"); });
      await input.fill("Eva");
      await button(app, "Create").click();
      await app.page.getByRole("alert").getByText("This name is already taken. Pick another one.").waitFor();
      assert.equal(await button(app, "Create").isDisabled(), true);
    });
  });

  test("a failed creation is retried with the same key", async () => {
    await withSimple("agents/new", { seed }, async (app) => {
      app.server.rpc.handle("agent.create", () => { throw rpcError("E_INTERNAL", "boom"); });
      await app.page.getByRole("textbox", { name: "Name" }).fill("Mina");
      await button(app, "Create").click();
      await app.page.getByRole("alert").waitFor();
      await button(app, "Create").click();
      await app.page.waitForTimeout(400);
      const keys = called(app, "agent.create").map((c) => (c.params as { idempotencyKey: string }).idempotencyKey);
      assert.equal(keys.length, 2);
      assert.equal(keys[0], keys[1]);
    });
  });

  test("the form is not there for a role that may not create", async () => {
    await withSimple("agents/new", { seed, server: { role: "member" } }, async (app) => {
      await app.page.locator('.s-state[data-state="forbidden"]').waitFor();
      assert.equal(await app.page.getByRole("textbox").count(), 0);
      await expectSimplePage(app, "Agents");
    });
  });

  test("on a phone, in German, dark", async () => {
    for (const path of ["agents", "agents/forge", "agents/new"]) {
      await withSimple(path, { ...PHONE, lang: "de", colorScheme: "dark", seed }, async (app) => {
        await app.page.locator(".agents-card, .agents-rights .s-row, .agents-form").first().waitFor();
        await expectSimplePage(app, /./, [...DATA, "Forge", "Bernd"]);
      });
    }
  });
});
