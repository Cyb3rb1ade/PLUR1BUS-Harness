import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { chmodSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { test } from "node:test";
import { connect } from "@plur1bus/module-api";
import { layout } from "../../packages/core/src/paths.ts";
import { tempDir } from "../../packages/core/test/helpers/temp-dir.ts";
import { startProcessTarget } from "../core-parity/target.ts";

for (const enabled of [false, true]) {
  test("Flip 1.3 front door, switch " + (enabled ? "on" : "off"), async () => {
    const home = tempDir("att-");
    const dir = tempDir("att-double-");
    const calls = join(dir, "calls");
    writeFileSync(calls, "");
    const helper = join(dir, "fixture");
    // Only the direct parent's PID is recorded. Windows uses an explicitly absent helper.
    const script = '#!/bin/sh\necho "$PPID" >> "$FIXTURE_CALLS"\nexec "$PLUR1BUS_NODE" "$FIXTURE_SCRIPT" ok "$@"\n';
    if (process.platform !== "win32") writeFileSync(helper, script, { mode: 0o700 });
    const target = await startProcessTarget("rust", { home, config: cfg => { cfg.agents.bernd.coding = true; }, env: {
      PLUR1BUS_INTERNAL_ATTESTATION: enabled ? "1" : undefined, PLUR1BUS_ATTEST_BIN: helper,
      PLUR1BUS_ATTEST_SHA256: createHash("sha256").update(script).digest("hex"),
      PLUR1BUS_ATTEST_TEAM_ID: undefined, PLUR1BUS_ATTEST_WIN_THUMBPRINT: undefined,
      PLUR1BUS_SECRETS_KEYRING: "memory", PLUR1BUS_P4_SECRETS: "ts", PLUR1BUS_ENGINE_IMPL: "node",
      FIXTURE_CALLS: calls, FIXTURE_SCRIPT: resolve("packages/core/test/attestation/fixtures/fake-attest.mjs"),
      PLUR1BUS_NATIVE_BIN: process.env.PLUR1BUS_BIN,
    } });
    try {
      const l = layout(home);
      const pid = Number(readFileSync(l.corePid, "utf8").split(" ")[0]);
      const open = { address: target.address, expectedServerPid: pid };
      const owner = await connect({ ...open, token: target.token });
      const link = await connect({ ...open, token: readFileSync(join(l.run, "core-legacy.token"), "utf8").trim() });
      const api = await connect({ ...open, token: target.token, api: { clientId: "harness-api",
        token: readFileSync(join(l.run, "api-delegation.token"), "utf8").trim(), transport: "remote",
        principal: { kind: "person", role: "owner", userId: "local-owner" } } });
      try {
        const native = enabled && process.platform !== "win32";
        await assert.rejects(link.call("approval.decide", {}), native ? { error: "E_INVALID_PARAMS" } : { reason: "bridge-principal" });
        const root = realpathSync.native(tempDir("att-folder-"));
        execFileSync("git", ["init", "--quiet", root]);
        const pending = await owner.call<{ state: string; grant: { approvalId: string } }>("code.session.open", {
          agentId: "bernd", root, interactive: true, caller: { channel: "cli", accountId: "fixture", userId: "owner" },
        });
        assert.equal(pending.state, "grant-required");
        const decision = { id: pending.grant.approvalId, decision: "approve", scope: "session", attest: true };
        if (native) {
          await assert.rejects(api.call("approval.decide", decision));
          // Native refuses an unsafe audit directory before executing even a correct double.
          chmodSync(l.logs, 0o755);
          try { await assert.rejects(owner.call("approval.decide", decision), { reason: "attestation-failed" }); }
          finally { chmodSync(l.logs, 0o700); }
          assert.equal((await owner.call<{ status: string }>("approval.get", { id: decision.id })).status, "pending");
        }
        assert.equal(readFileSync(calls, "utf8"), "");
        if (process.platform === "win32") {
          await assert.rejects(owner.call("approval.decide", decision), { reason: "attestation-unavailable" });
        } else {
          const result = await owner.call<{ approval: { status: string; decisionSurface: number } }>("approval.decide", decision);
          assert.equal(result.approval.status, "approved");
          assert.equal(result.approval.decisionSurface, 2);
          const parents = readFileSync(calls, "utf8").trim().split("\n").map(Number);
          assert.equal(parents.length, 1);
          const legacyPid = Number(readFileSync(join(l.run, "core-legacy.pid"), "utf8").split(" ")[0]);
          assert.equal(parents[0], native ? pid : legacyPid);
        }
      } finally { await Promise.all([owner.close(), link.close(), api.close()]); }
    } finally { await target.stop(); }
  });
}
