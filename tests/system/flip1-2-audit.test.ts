import assert from "node:assert/strict";
import { readFileSync, renameSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { test } from "node:test";
import { connect } from "@plur1bus/module-api";
import { createAuditChain, GENESIS_HASH, hashLine, type VerifyResult } from "../../packages/core/src/audit/chain.ts";
import { buildAuditMethods, readNativeProfile } from "../../packages/core/src/audit/rpc.ts";
import { guardMethods, LOCAL_OWNER } from "../../packages/core/src/rbac/guard.ts";
import { AdminStore } from "../../packages/core/src/identity/admin-store.ts";
import { layout } from "../../packages/core/src/paths.ts";
import { tempDir } from "../../packages/core/test/helpers/temp-dir.ts";
import { withAuditWriter } from "../core-parity/p4-11-log-writers.ts";
import { startProcessTarget } from "../core-parity/target.ts";

for (const enabled of [false, true]) {
  test("Flip 1.2 front door, switch " + (enabled ? "on" : "off"), async t => {
    const home = tempDir("av-");
    const l = layout(home);
    const target = await startProcessTarget("rust", { home, env: {
      PLUR1BUS_INTERNAL_AUDIT_VERIFY: enabled ? "1" : undefined,
      PLUR1BUS_SECRETS_KEYRING: "memory", PLUR1BUS_P4_SECRETS: "ts",
      PLUR1BUS_ENGINE_IMPL: "node", PLUR1BUS_NATIVE_BIN: resolve(process.env.PLUR1BUS_BIN ?? (process.platform === "win32" ? "target/debug/plur1bus.exe" : "target/debug/plur1bus")),
    } });
    try {
      const open = { address: target.address, expectedServerPid: Number(readFileSync(l.corePid, "utf8").split(" ")[0]) };
      const owner = await connect({ ...open, token: target.token });
      const link = await connect({ ...open, token: readFileSync(join(l.run, "core-legacy.token"), "utf8").trim() });
      const api = await connect({ ...open, token: target.token, api: {
        clientId: "harness-api", token: readFileSync(join(l.run, "api-delegation.token"), "utf8").trim(),
        principal: { kind: "person", role: "owner", userId: "local-owner" }, transport: "remote",
      } });
      try {
        const chain = createAuditChain({ dir: l.logs });
        chain.append({ at: 123, actor: { user: "fixture", host: "other-writer" }, action: "grant.used", target: null, detail: {} });
        const expected = chain.verify();
        assert.deepEqual(await owner.call("audit.verify"), expected);
        const marker = join(l.logs, "audit-chain.verified.json");
        const verified = readFileSync(marker, "utf8");
        assert.ok(JSON.parse(verified).at > 0);
        if (enabled) {
          assert.deepEqual(await link.call("audit.verify"), expected);
          assert.equal(readFileSync(marker, "utf8"), verified, "the native reader never writes the marker");
          const savedPid = l.corePid + ".fixture";
          renameSync(l.corePid, savedPid);
          try {
            await assert.rejects(() => owner.call("audit.verify"), { error: "E_STORAGE" });
            assert.equal(readFileSync(marker, "utf8"), verified, "an unavailable callback cannot certify the chain");
          } finally { renameSync(savedPid, l.corePid); }
          await withAuditWriter(l.logs, async () => {
            await assert.rejects(() => link.call("audit.verify"), { error: "E_STORAGE", reason: "audit-unreadable" });
          });
        } else {
          await assert.rejects(() => link.call("audit.verify"), { reason: "bridge-principal" });
        }
        const pin = { seq: expected.lastSeq, hash: "0".repeat(64) };
        assert.deepEqual(await owner.call("audit.verify", { pin }), chain.verify(pin));
        assert.equal(readFileSync(marker, "utf8"), verified, "a finding cannot move the marker");

        const active = join(l.logs, "audit-chain.jsonl");
        const original = readFileSync(active, "utf8");
        const last = original.trimEnd().split("\n").at(-1)!;
        const verifyBoth = async (finding?: string) => {
          const legacy = await api.call<VerifyResult>("audit.verify");
          assert.deepEqual(await owner.call("audit.verify"), legacy);
          if (finding) assert.ok(legacy.findings.some(f => f.code === finding), finding);
          else assert.equal(legacy.ok, true);
        };
        await verifyBoth();
        try {
          for (const [contents, finding] of [
            [original + "unfinished", "torn-tail"],
            [original.slice(0, original.lastIndexOf(last)), "truncated"],
            [original.replace("other-writer", "changed-writer"), "anchor-mismatch"],
            [original + last + "\n", "hash-mismatch"],
          ] as const) {
            writeFileSync(active, contents);
            await verifyBoth(finding);
          }
        } finally { writeFileSync(active, original); }

        // The private link yields at the entry limit. The public route returns one profile.
        writeFileSync(join(l.logs, "audit-chain.jsonl"), "\n".repeat(32_769));
        const legacy = chain.verify();
        assert.equal(legacy.findingsTotal >= 32_769, true);
        if (enabled) {
          assert.deepEqual(await link.call("audit.verify"), { pending: true });
          await assert.rejects(link.call("audit.verify", { continue: true, offset: 0 }), { error: "E_INVALID_PARAMS" });
          const second = await connect({ ...open, token: readFileSync(join(l.run, "core-legacy.token"), "utf8").trim() });
          try { await assert.rejects(second.call("audit.verify", { continue: true }), { reason: "audit-verify-restart" }); }
          finally { await second.close(); }
          assert.deepEqual(await link.call("audit.verify", { continue: true }), legacy);
          await assert.rejects(link.call("audit.verify", { continue: true }), { reason: "audit-verify-restart" });
          assert.deepEqual(await link.call("audit.verify"), { pending: true });
          const anchor = join(l.logs, "audit-chain.anchor");
          const originalAnchor = readFileSync(anchor);
          writeFileSync(anchor, Buffer.concat([originalAnchor, Buffer.from(" ")]));
          try { await assert.rejects(link.call("audit.verify", { continue: true }), { reason: "audit-verify-restart" }); }
          finally { writeFileSync(anchor, originalAnchor); }
        }
        assert.deepEqual(await owner.call("audit.verify"), legacy);
        assert.deepEqual(await api.call<VerifyResult>("audit.verify"), legacy, "an API-delegated owner stays on the relay");

        if (enabled) {
          // Feed the real bridge a valid chain that needs two steps. The TS writer
          // commits precisely after a pending reply, while the native lock is released.
          let hash = GENESIS_HASH;
          const rows: string[] = [];
          for (let seq = 1; seq <= 32_769; seq++) {
            const row = JSON.stringify({ seq, prev: hash, rec: { action: "fixture" } });
            rows.push(row);
            hash = hashLine(row);
          }
          writeFileSync(active, rows.join("\n") + "\n");
          writeFileSync(join(l.logs, "audit-chain.anchor"), JSON.stringify({ v: 1, seq: rows.length, hash }));
          const writer = createAuditChain({ dir: l.logs });
          for (const continuous of [false, true]) {
            await t.test(continuous ? "continuous appends exhaust two retries" : "one append succeeds on the second attempt", async () => {
              let starts = 0;
              let writes = 0;
              const externalPin = { seq: 1, hash: hashLine(rows[0]!) };
              const before = readFileSync(marker, "utf8");
              const marks: boolean[] = [];
              const methods = guardMethods(buildAuditMethods({
                chain: writer,
                verified: ok => marks.push(ok),
                native: (pin, signal) => readNativeProfile(async params => {
                    if (!("continue" in params)) {
                      starts++;
                      assert.deepEqual(params, { pin: externalPin });
                    }
                    const page = await link.call<VerifyResult | { pending: true }>("audit.verify", params);
                    if ("pending" in page && (continuous || writes === 0)) {
                      writer.append({ at: ++writes, actor: { user: "fixture", host: "writer" }, action: "grant.used", target: null, detail: {} });
                    }
                    return page;
                }, pin, signal),
              }), { resolve: () => LOCAL_OWNER, now: Date.now });
              const result = Promise.resolve(methods["audit.verify"]!({ pin: externalPin }, {
                requestId: "verify", connectionId: "local", signal: new AbortController().signal,
              }));
              if (continuous) {
                await assert.rejects(result, { error: "E_STORAGE", reason: "audit-verify-restart" });
                assert.deepEqual([starts, writes], [3, 3]);
              } else {
                const complete = await result as VerifyResult;
                assert.equal(complete.ok, true);
                assert.deepEqual(complete, writer.verify(externalPin));
                assert.deepEqual([starts, writes], [2, 1]);
              }
              assert.deepEqual(marks, continuous ? [] : [true]);
              assert.equal(readFileSync(marker, "utf8"), before);
            });
          }
          const people = new AdminStore({ path: join(l.state, "admin.sqlite"), ownerId: "local-owner" });
          try {
            people.setRole("fixture-owner", "owner", () => {});
            people.setDisabled("local-owner", true, "fixture-owner", Date.now(), () => {});
            await assert.rejects(() => owner.call("audit.verify"), { error: "E_UNAUTHORIZED" });
            await assert.rejects(() => link.call("audit.verify"), { error: "E_DENIED", reason: "audit-owner" });
          } finally { people.close(); }
        }
      } finally { await Promise.all([api.close(), link.close(), owner.close()]); }
    } finally { await target.stop(); }
  });
}
