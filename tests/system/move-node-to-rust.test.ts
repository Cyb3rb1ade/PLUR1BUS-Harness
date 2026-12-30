// A Harness changes its engine from Node (pin 7.18.4) to Rust without moving: the Node engine writes the cards, then the
// Rust engine opens the same store. The private cards name no person; the background run of the agent's owner looks after
// them (Z5). The card shared with the person names the terminal, which `plur1bus memory person` proves (Z4).
import assert from "node:assert/strict";
import { execFile, spawn, type ChildProcess } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { join, resolve } from "node:path";
import { test } from "node:test";
import { pathToFileURL } from "node:url";
import { promisify } from "node:util";
import { defaults } from "@plur1bus/config-schema";
import { connect, engineAddress, engineRunFiles } from "@plur1bus/module-api";
import { createCore } from "../../packages/core/src/core.ts";
import { flatTestInternals } from "../../packages/core/test/helpers/flat-embedder.ts";
import { LOCAL_OWNER } from "../../packages/core/src/rbac/guard.ts";
import { BIN, coreEnv, engineBin, ENGINE_IMPL, home, waitFor } from "./helpers.ts";

/** The `memories` rows of the table in `directory`, read with the LanceDB the pinned engine package brings. */
async function rows(directory: string): Promise<any[]> {
  const core = createRequire(resolve("packages/core/package.json"));
  const engine = createRequire(core.resolve("@cyb3rb1ade/plur1bus-memory/package.json"));
  const lancedb = await import(pathToFileURL(engine.resolve("@lancedb/lancedb")).href);
  return (await (await lancedb.connect(directory)).openTable("memories")).query().toArray();
}

test("cards the Node engine wrote, opened by the Rust engine in the same home", { skip: ENGINE_IMPL !== "rust" }, async t => {
  const root = realpathSync(home({ modelCache: false }));
  const cfg = defaults();
  cfg.agents.alpha = {};
  const engineConfig = { duplicateThreshold: 1.01, reranker: { enabled: false }, dailyConsolidation: { enabled: true } };
  const select = (implementation: "node" | "rust") =>
    writeFileSync(join(root, "config.json"), JSON.stringify({ ...cfg, engine: { ...engineConfig, implementation } }));
  const startCore = async () => {
    const core = createCore({ home: root, testInternals: flatTestInternals(), rbac: { resolve: () => LOCAL_OWNER },
      attestation: { attester: {
        probe: async () => ({ available: true, method: "fixture" }),
        attest: async () => ({ ok: true, method: "fixture", at: Date.now() }),
      } }, dreams: { scheduler: false }, discovery: { scheduler: false } });
    await core.start();
    const local = await connect({ address: core.address, token: core.token, expectedServerPid: process.pid });
    await local.call("agent.open", { agentId: "alpha" });
    return { core, local };
  };
  const cli = async (...args: string[]): Promise<any> =>
    JSON.parse((await promisify(execFile)(BIN, ["--json", "--home", root, ...args], { env: coreEnv(), timeout: 30_000 })).stdout);

  // Whether `backup create` takes `control/`, where the store keeps the workspaces with capture switched off.
  const policy = join(root, "state", "lancedb", "control", "workspace-policy.json");
  const backupHoldsPolicy = async (name: string): Promise<boolean> => {
    const archive = join(root, `${name}.tar.gz`);
    await cli("backup", "create", "--out", archive);
    const { stdout } = await promisify(execFile)("tar", ["-tzf", archive]);
    return stdout.split("\n").includes("data/store/control/workspace-policy.json");
  };
  const closers: (() => Promise<unknown>)[] = [];
  let engine: ChildProcess | undefined;
  const closeAll = async () => { while (closers.length) await closers.pop()!(); };
  t.after(async () => {
    try { await closeAll(); }
    finally {
      if (engine && engine.exitCode === null) {
        const exited = new Promise(done => engine!.once("exit", done));
        engine.kill("SIGTERM");
        await exited;
      }
      rmSync(root, { recursive: true, force: true });
    }
  });

  // The Node engine writes: an automatic capture, `memory add`, and one card shared each way.
  select("node");
  const node = await startCore();
  closers.push(() => node.core.stop(), () => node.local.close());
  const captured = await node.local.call<any>("memory.capture", {
    agentId: "alpha", caller: { channel: "cli", accountId: "fixture", userId: "request-label" }, sessionKey: "alpha-auto",
    waitMs: 20_000, messages: [{ role: "user", content: "Please remember that the roadmap review is on Thursday at ten." }],
  });
  assert.equal(captured.stored, 1, JSON.stringify(captured));
  const added = await cli("memory", "add", "--agent", "alpha", "--session", "s1",
    "Please remember that the quarterly budget draft is due in March.");
  assert.equal(added.stored, 1, JSON.stringify(added));
  const nodeCards: string[] = (await cli("memory", "list", "--agent", "alpha")).items.map((item: any) => item.id);
  assert.equal(nodeCards.length, 2);
  const shared = async (to: "workspace" | "user"): Promise<string> =>
    (await cli("memory", "share", "--agent", "alpha", nodeCards[0]!, "--to", to)).sharedId;
  const workspaceCard = await shared("workspace");
  const userCard = await shared("user");
  mkdirSync(join(root, "state", "lancedb", "control"), { recursive: true });
  writeFileSync(policy, JSON.stringify({ schemaVersion: 1, revision: 0, policies: {} }), { mode: 0o600 });
  assert.equal(await backupHoldsPolicy("node"), true, "the Node engine's snapshot");
  await closeAll();

  // What the rows hold. A private card names neither a person nor a workspace nor, in `agentId`, an agent.
  const table = join(root, "state", "lancedb", "alpha");
  const binding = (row: any) => [row.agentId, row.storedBy, row.ownerUserId, row.workspaceId, row.workspaceKey];
  const written = await rows(table);
  for (const row of written) assert.deepEqual(binding(row), ["", "alpha", "", "", ""]);

  select("rust");
  const rust = spawn(engineBin(), ["serve", "--home", root, "--test-internals", "flat-embedder"], {
    env: coreEnv(), stdio: ["ignore", "pipe", "inherit"],
  });
  engine = rust;
  let startup = "";
  rust.stdout.setEncoding("utf8");
  rust.stdout.on("data", data => { startup += data; });
  await waitFor("Rust Engine readiness", () => {
    assert.equal(rust.exitCode, null, startup);
    return startup.includes('"ready":true');
  }, 20_000);
  const harness = await startCore();
  closers.push(() => harness.core.stop(), () => harness.local.close());
  const tokenFile = engineRunFiles(root).token;
  assert.ok(existsSync(tokenFile));
  const token = readFileSync(tokenFile, "utf8").trim();
  const authority = await connect({ address: harness.core.address, token, expectedServerPid: process.pid,
    engine: { clientId: "plur1bus-engine", token } });
  closers.push(() => authority.close());
  const native = await connect({ endpoint: "engine", clientId: "core-fixture", address: engineAddress(root), token, expectedServerPid: rust.pid! });
  closers.push(() => native.close());

  assert.equal(await backupHoldsPolicy("rust"), true, "the Rust engine's snapshot");

  // Readable: the private cards in the list and each of the three by id.
  const listed = (await cli("memory", "list", "--agent", "alpha")).items.map((item: any) => item.id);
  assert.deepEqual([...listed].sort(), [...nodeCards].sort());
  for (const id of [...nodeCards, workspaceCard, userCard]) {
    assert.equal((await cli("memory", "show", "--agent", "alpha", id)).card.id, id);
  }
  // The job's principal carries the person as `user:v2:`; the card shared with the person carries `user:v1:`.
  const [principal] = (await authority.call<any>("host.jobs.authorities", { agentId: "alpha", job: "consolidate-daily", dryRun: false })).principals;
  const show = (id: string) => native.call<any>("engine.memory.show", { id, p: principal, a: { origin: "user", background: false } });
  for (const id of [...nodeCards, workspaceCard]) await show(id);
  await assert.rejects(show(userCard), (e: any) => e.error === "E_NOT_FOUND");

  // Background jobs: the owner's run looks after the Node cards, apart from the cards that name a person.
  const daily = (dueId: string) => native.call<any>("engine.jobs.run", { agentId: "alpha", job: "consolidate-daily", dueId });
  const first = await daily("node-cards");
  assert.equal(first.outcome, "completed", JSON.stringify(first));
  assert.equal(first.counts.dynamicsDecayed, 0, JSON.stringify(first));
  assert.equal(first.counts.ownerlessDecayed, nodeCards.length, JSON.stringify(first));
  // Control: a card the Rust engine writes in the same home is maintained.
  const control = await cli("memory", "add", "--agent", "alpha", "--session", "s2",
    "Please remember that the spare key is in the blue drawer.");
  assert.equal(control.stored, 1, JSON.stringify(control));
  const second = await daily("with-control");
  assert.equal(second.counts.dynamicsDecayed, 1, JSON.stringify(second));

  // Whose the shared card is follows from the computer and the login the Node engine named; with the core stopped the
  // command writes it down, and the person finds the card again.
  await closeAll();
  const exited = new Promise(done => rust.once("exit", done));
  rust.kill("SIGTERM");
  await exited;
  engine = undefined;
  const shown = await cli("memory", "person", "show");
  assert.equal(shown.persons.length, 1, JSON.stringify(shown));
  assert.deepEqual([shown.persons[0].state, shown.persons[0].proof], ["provable", "terminal"], JSON.stringify(shown));
  const linked = await cli("memory", "person", "set", "--apply");
  assert.deepEqual([linked.applied, linked.cards], [true, 1], JSON.stringify(linked));
  const assigned = await cli("memory", "person", "show");
  assert.deepEqual([assigned.persons[0].state, assigned.persons[0].personId], ["assigned", LOCAL_OWNER.userId], JSON.stringify(assigned));
});
