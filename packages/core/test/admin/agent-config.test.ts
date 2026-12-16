// Provisioning uses the private runtime snapshot and preserves compare-and-set on config.set.
import { test } from "node:test";
import assert from "node:assert/strict";
import { createServer, type Socket } from "node:net";
import { randomBytes, randomUUID } from "node:crypto";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { defaults, redactConfig } from "@plur1bus/config-schema";
import { validateParams } from "@plur1bus/rpc-schema";
import { LineDecoder, encodeLine, supervisorAddress } from "@plur1bus/module-api";
import { registerAgentConfig, unregisterAgentConfig } from "../../src/agents/config.ts";
import { layout } from "../../src/paths.ts";
import { RpcError } from "../../src/rpc/errors.ts";

test("supervisor create uses private config.watch.config and config.set.ifRevision; collision/reference/conflict fail closed", async t => {
  const home = mkdtempSync(join(tmpdir(), "agent-cas-")), l = layout(home), config = defaults(), sockets = new Set<Socket>();
  const token = randomBytes(32).toString("hex"), calls: any[] = []; let refuse = false;
  mkdirSync(l.run, { mode: 0o700 }); writeFileSync(l.supervisorToken, token, { mode: 0o600 }); writeFileSync(l.supervisorPid, `${process.pid} offline-supervisor`, { mode: 0o600 });
  const server = createServer(socket => {
    sockets.add(socket); socket.on("close", () => sockets.delete(socket)); socket.on("error", () => {});
    const decoder = new LineDecoder(); let authed = false;
    socket.on("data", chunk => {
      for (const raw of decoder.push(chunk)) {
        const msg = raw as any;
        const reply = (result: unknown) => socket.write(encodeLine({ jsonrpc: "2.0", id: msg.id, result }));
        if (msg.method === "supervisor.auth") { authed = msg.params.token === token; assert.equal(authed, true); reply({ rpc: "1.6.0", instanceId: "offline", pid: process.pid }); continue; }
        assert.ok(authed); assert.deepEqual(validateParams(msg.method, msg.params), { ok: true }); calls.push(msg);
        if (msg.method === "config.get") reply({ value: redactConfig(config), revision: "revision-one" });
        else if (msg.method === "config.watch") reply({ subscriptionId: randomUUID(), config, revision: "revision-one" });
        else {
          assert.equal(msg.method, "config.set"); assert.equal(msg.params.ifRevision, "revision-one");
          if (refuse) socket.write(encodeLine({ jsonrpc: "2.0", id: msg.id, error: { code: -32000, message: "config changed", data: { error: "E_CONFLICT", reason: "revision-mismatch" } } }));
          else reply({ applied: true, revision: "revision-two" });
        }
      }
    });
  });
  await new Promise<void>(resolve => server.listen(supervisorAddress(home), resolve));
  t.after(async () => { for (const socket of sockets) socket.destroy(); await new Promise<void>(resolve => server.close(() => resolve())); rmSync(home, { recursive: true, force: true }); });
  await registerAgentConfig(l, "alpha", { persona: "Plain persona." });
  assert.equal(calls[0].method, "config.watch", "provisioning must use the private running snapshot");
  assert.deepEqual(calls[1].params.changes, [{ key: "agents.alpha", value: { persona: "Plain persona." } }]);
  config.agents.alpha = {};
  await assert.rejects(registerAgentConfig(l, "alpha", {}), (e: any) => e instanceof RpcError && e.error === "E_AGENT_EXISTS");
  await assert.rejects(registerAgentConfig(l, "beta", { model: "removed" }), (e: any) => e instanceof RpcError && e.error === "E_INVALID_PARAMS" && e.detail === "model");
  refuse = true;
  await assert.rejects(registerAgentConfig(l, "beta", {}), (e: any) => e instanceof RpcError && e.error === "E_CONFLICT" && e.reason === "revision-mismatch");
  refuse = false;
  const field = "/engine/captureChunkingJev/apiKey";
  const invalid = (e: unknown) => e instanceof RpcError && e.error === "E_CONFIG_INVALID" && e.message === field;
  for (const apiKey of [null, { nested: true }]) {
    config.engine = { captureChunkingJev: { apiKeyEnv: "ENV", apiKey } };
    const before = calls.length;
    await assert.rejects(registerAgentConfig(l, "beta", {}), invalid);
    await assert.rejects(unregisterAgentConfig(l, "alpha", {}), invalid);
    assert.deepEqual(calls.slice(before).map(call => call.method), ["config.watch", "config.watch"]);
  }
  config.engine = { captureChunkingJev: { apiKeyEnv: "ENV" } };
  await registerAgentConfig(l, "beta", {});
  await unregisterAgentConfig(l, "alpha", {});
  assert.deepEqual(calls.slice(-4).map(call => call.method), ["config.watch", "config.set", "config.watch", "config.set"]);
  if (process.platform === "win32") {
    // Re-read on every connection, including compensation after a supervisor restart.
    const before = calls.length;
    const unavailable = (e: unknown) => e instanceof RpcError && e.error === "E_STORAGE";
    for (const pid of [undefined, process.pid + 1]) {
      if (pid === undefined) rmSync(l.supervisorPid);
      else writeFileSync(l.supervisorPid, `${pid} other-instance`, { mode: 0o600 });
      await assert.rejects(registerAgentConfig(l, "beta", {}), unavailable);
      await assert.rejects(unregisterAgentConfig(l, "alpha", {}), unavailable);
    }
    assert.equal(calls.length, before, "neither an unknown nor a mismatched supervisor may receive a config call");
  }
});
