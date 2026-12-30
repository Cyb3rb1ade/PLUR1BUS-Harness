// The installation owner has no row in the identity directory. What they say in the browser and on the desktop (`chat.submit`) is
// recalled for and captured all the same, and they are the person who uses the terminal. The real core with the Node engine;
// engine/integration.test.ts asks the same of the Rust engine's side.
import { it, type TestContext } from "node:test";
import assert from "node:assert/strict";
import { writeFileSync } from "node:fs";
import { hostname, userInfo } from "node:os";
import { defaults } from "@plur1bus/config-schema";
import { createCore } from "../../src/core.ts";
import { layout } from "../../src/paths.ts";
import type { ChatRequest } from "../../src/session/provider.ts";
import { connect } from "../helpers/connect.ts";
import { flatTestInternals } from "../helpers/flat-embedder.ts";
import { tempDir } from "../helpers/temp-dir.ts";

/** What the CLI calls itself (crates/plur1bus/src/identity.rs). */
const TERMINAL = { channel: "cli" as const, accountId: hostname() || "localhost", userId: userInfo().username };
const note = (text: string) => `Please remember that ${text}.`;

async function rig(t: TestContext) {
  const home = tempDir("p1b-owner-chat-"), cfg = defaults();
  cfg.agents.bernd = {}; cfg.agents.ada = {};
  cfg.engine = { neo: { enabled: false }, gc: { enabled: false }, obsidianBridge: { enabled: false }, merging: { enabled: false }, dreaming: { enabled: false }, skillMiner: { enabled: false }, reranker: { enabled: false }, duplicateThreshold: 1.01 };
  cfg.core.recall = { ...cfg.core.recall, softBudgetMs: 10_000, hardBudgetMs: 10_000 };
  writeFileSync(layout(home).configPath, JSON.stringify(cfg));
  const turns: ChatRequest[] = [];
  const core = createCore({ home, testInternals: flatTestInternals(), discovery: { scheduler: false }, dreams: { scheduler: false },
    chatProvider: { id: "fixture", async *stream(turn) { turns.push(turn); yield { type: "delta", text: "ok" }; } } });
  await core.start();
  const c = await connect({ address: core.address, token: core.token });
  t.after(async () => { await c.close(); await core.stop({ budgetMs: 5_000 }); });
  const call = (method: string, params: object): Promise<any> => c.call(method, params, 30_000);
  /** One turn in a new chat; the memory it was given. */
  const web = async (agentId: string, text: string): Promise<string> => {
    const { session } = await call("chat.create", { agentId });
    assert.equal((await call("chat.submit", { sessionId: session.id, text, wait: true })).state, "completed");
    const done = (await call("chat.events", { sessionId: session.id })).events.at(-1);
    assert.equal(done.type, "turn.completed"); assert.equal(done.data.recall.degraded, null, JSON.stringify(done.data.recall));
    return turns.at(-1)!.memory;
  };
  const terminal = async (agentId: string, text: string): Promise<string> => {
    const { session } = await call("session.create", { caller: TERMINAL, agentId });
    assert.equal((await call("session.submit", { caller: TERMINAL, sessionId: session.id, text, wait: true })).state, "completed");
    return turns.at(-1)!.memory;
  };
  const add = (agentId: string, text: string) => call("memory.capture", { caller: TERMINAL, agentId, messages: [{ role: "user", content: text }], wait: true, waitMs: 20_000 });
  return { call, web, terminal, add, turns };
}

it("the installation owner finds in the web chat what they said in the terminal, and the other way round", async t => {
  const r = await rig(t);
  assert.equal((await r.add("bernd", note("the boiler service is on Tuesday"))).stored, 1);
  await r.terminal("bernd", note("the attic lamp is broken"));
  const inWeb = await r.web("bernd", note("the harbour light is green"));
  assert.match(inWeb, /boiler service is on Tuesday/); assert.match(inWeb, /attic lamp is broken/);
  assert.match(await r.web("bernd", "what is broken?"), /harbour light is green/);
  assert.match(await r.terminal("bernd", "what colour is the light?"), /harbour light is green/);
  const direct = await r.call("memory.recall", { caller: TERMINAL, agentId: "bernd", query: "what colour is the light?", joined: true });
  assert.match(direct.joined.text, /harbour light is green/);
});

it("a card they gave themselves in the terminal is theirs in the web chat with every agent, unless the terminal is linked to somebody", async t => {
  const r = await rig(t);
  await r.add("bernd", note("the cellar key hangs behind the door"));
  const { items } = await r.call("memory.list", { caller: TERMINAL, agentId: "bernd", since: 0 });
  try { await r.call("memory.share", { caller: TERMINAL, agentId: "bernd", id: items[0].id, target: "user" }); }
  catch (e: any) { if (process.platform === "win32" && e.error === "E_STORAGE") return t.skip("elevated Windows refuses the shared root"); throw e; }
  assert.match(await r.web("ada", "where is the cellar key?"), /cellar key hangs behind the door/);
  assert.match(await r.terminal("ada", "where is the cellar key?"), /cellar key hangs behind the door/);

  // The terminal is a handle like any other: linked to a human, it is theirs, and so is what it stored for its user.
  const human = await r.call("identity.human.create", { caller: TERMINAL, displayName: "Ada" });
  await r.call("identity.link", { caller: TERMINAL, humanId: human.id, identity: TERMINAL });
  assert.doesNotMatch(await r.web("ada", "where is the cellar key?"), /cellar key hangs/);
  assert.match(await r.terminal("ada", "where is the cellar key?"), /cellar key hangs behind the door/);
});

it("a recurring job of the installation owner recalls and is captured as theirs", async t => {
  const r = await rig(t);
  await r.add("bernd", note("the boiler service is on Tuesday"));
  const { job } = await r.call("jobs.create", { name: "Daily", agentId: "bernd", prompt: note("the daily round is at noon"), schedule: { cron: "0 9 * * *", timezone: "Europe/Berlin" }, enabled: true });
  assert.equal(job.runAs, "local-owner");
  assert.equal((await r.call("jobs.run", { job: job.id })).outcome, "completed");
  assert.equal(r.turns.at(-1)!.recurring?.runAs, "local-owner");
  assert.match(r.turns.at(-1)!.memory, /boiler service is on Tuesday/);
  assert.match(await r.web("bernd", "when is the round?"), /daily round is at noon/);
});
