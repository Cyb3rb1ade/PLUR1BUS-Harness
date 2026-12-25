// RS2-7g: over the real processes, what a dream promotes in `active` goes to the file of the agent's owner, whom the
// Core proves with the consent for `knowledge-update`, and not into the workspace.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { existsSync, readdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { hostname, userInfo } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { defaults } from "@plur1bus/config-schema";
import { connect, engineAddress, engineRunFiles } from "@plur1bus/module-api";
import { createCore } from "../../packages/core/src/core.ts";
import { callerToPrincipal } from "../../packages/core/src/principal.ts";
import { layout } from "../../packages/core/src/paths.ts";
import { flatTestInternals } from "../../packages/core/test/helpers/flat-embedder.ts";
import { coreEnv, engineBin, ENGINE_IMPL, home, waitFor } from "./helpers.ts";

for (const mode of ["shadow", "active"] as const) {
  test(`a dream promotes in ${mode}`, { skip: ENGINE_IMPL !== "rust" }, async t => {
    const root = realpathSync(home({ modelCache: false })), paths = layout(root), agentId = "alpha";
    const cfg = defaults();
    cfg.agents[agentId] = {};
    cfg.engine = { implementation: "rust", reranker: { enabled: false }, merging: { enabled: true }, schicht15: { enabled: true },
      recall: { contextWeighting: { mode } } };
    writeFileSync(join(root, "config.json"), JSON.stringify(cfg));
    const engine = spawn(engineBin(), ["serve", "--home", root, "--test-internals", "flat-embedder"], {
      env: coreEnv(), stdio: ["ignore", "pipe", "inherit"],
    });
    const exited = new Promise<void>(resolve => engine.once("exit", () => resolve()));
    let stop: (() => Promise<void>) | undefined;
    t.after(async () => {
      try { await stop?.(); } finally { engine.kill("SIGTERM"); await exited; rmSync(root, { recursive: true, force: true }); }
    });
    let startup = "";
    engine.stdout.setEncoding("utf8");
    engine.stdout.on("data", data => { startup += data; });
    await waitFor("Rust Engine readiness", () => {
      assert.equal(engine.exitCode, null, startup);
      return startup.includes('"ready":true');
    }, 20_000);
    const settled = '{"importance":0.9,"intensity":0,"dominant":"neutral","emotions":{}}';
    const core = createCore({ home: root, testInternals: flatTestInternals(),
      chatProvider: { id: "fixture", async *stream() { yield { type: "delta", text: settled }; } }, dreams: { scheduler: false }, discovery: { scheduler: false } });
    let local: Awaited<ReturnType<typeof connect>> | undefined, native: Awaited<ReturnType<typeof connect>> | undefined;
    stop = async () => { await local?.close(); await native?.close(); await core.stop(); };
    await core.start();
    local = await connect({ address: core.address, token: core.token, expectedServerPid: process.pid });
    native = await connect({ endpoint: "engine", clientId: "core-fixture", address: engineAddress(root),
      token: readFileSync(engineRunFiles(root).token, "utf8").trim(), expectedServerPid: engine.pid! });
    await local.call("agent.open", { agentId });
    // Said in a chat of its own, not in the one the dreams ask from.
    const caller = { channel: "cli", accountId: "another-machine", userId: "somebody" };
    const text = "Please remember that the garden gate is painted green.";
    const captured = await local.call<any>("memory.capture", { agentId, caller,
      messages: [{ role: "user", content: text }], sessionKey: "alpha-chat", waitMs: 20_000 });
    assert.ok(captured.stored >= 1, JSON.stringify(captured));

    // A card is promoted once its importance is settled.
    const refined = await native.call<any>("engine.jobs.run", { agentId, job: "emotion-refine" });
    assert.equal(refined.outcome, "completed", JSON.stringify(refined));

    // As `core.ts` asks for its dreams.
    const p = callerToPrincipal({ channel: "cli", accountId: hostname() || "localhost", userId: userInfo().username || "user" },
      agentId, paths.workspaceDir(agentId)).principal;
    const a = { origin: "system", background: false };
    const listed = await native.call<any>("engine.memory.list", { q: { since: 0 }, p, a });
    const card = listed.items.find((item: any) => item.text.includes("garden gate"));
    assert.ok(card, JSON.stringify(listed));
    const receipt = await native.call<any>("engine.memory.promote", { req: { ids: [card.id] }, p, a });
    const [item] = receipt.items;

    const workspace = join(paths.workspaceDir(agentId), "memory", "KNOWLEDGE.md"), persons = join(paths.lancedb, "_knowledge");
    const inWorkspace = existsSync(workspace) && readFileSync(workspace, "utf8").includes("garden gate");
    const files = existsSync(persons) ? readdirSync(persons).map(key => join(persons, key, "KNOWLEDGE.md")).filter(path => existsSync(path)).map(path => readFileSync(path, "utf8")) : [];
    assert.equal(item.outcome, "promoted", JSON.stringify(receipt));
    assert.equal(inWorkspace, mode === "shadow");
    assert.equal(files.length, mode === "shadow" ? 0 : 1);
    if (mode === "active") assert.ok(files[0]!.includes("garden gate"));
    const again = await native.call<any>("engine.memory.promote", { req: { ids: [card.id] }, p, a });
    assert.equal(again.items[0].reason, "already-promoted", JSON.stringify(again));

    if (mode === "active") {
      // Without the consent nobody is proved, and nothing is written.
      const grants = await local.call<any>("grant.list", { capability: "memory.jobs.run", agent: agentId });
      for (const grant of grants.grants) await local.call("grant.revoke", { id: grant.id });
      const refused = await native.call<any>("engine.memory.promote", { req: { ids: [card.id] }, p, a });
      assert.equal(refused.items[0].reason, "scope-not-publishable", JSON.stringify(refused));
    }
  });
}
