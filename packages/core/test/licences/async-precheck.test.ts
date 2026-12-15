/** Configuration writes must wait for asynchronous media validation. */
import { it } from "node:test";
import assert from "node:assert/strict";
import { LicenceLedger } from "../../src/licences/ledger.ts";
import { memoryAuditSink } from "../../src/rbac/audit.ts";
import { guardMethods } from "../../src/rbac/guard.ts";
import { buildLicenceSurface } from "../../src/rpc/licence-surface.ts";
import { NC_MODELS } from "../../src/licences/memory.ts";

it("checks the whole web patch for a capture credential before looking up a licence", async () => {
  const ledger = new LicenceLedger(":memory:", memoryAuditSink(), () => 1);
  try {
    let forwarded = 0;
    const methods = guardMethods(buildLicenceSurface(ledger, () => ({}), () => { forwarded++; }), {
      resolve: () => ({ kind: "person", role: "owner", userId: "owner" }), now: () => 1,
      audit: memoryAuditSink(),
    });
    const check = async (changes: { key: string; value: unknown }[]) =>
      methods["model.licence.check"]!({ changes }, { requestId: "test", connectionId: "test", signal: new AbortController().signal });
    const ordinary = { key: "engine.embedding.local.model", value: NC_MODELS[0] };
    const expected = { error: "E_CONFIG_INVALID", message: "/engine/captureChunkingJev/apiKey" };
    for (const apiKey of [null, {}, { model: NC_MODELS[0] }]) {
      for (const change of [
        { key: "engine", value: { captureChunkingJev: { apiKey } } },
        { key: "engine.captureChunkingJev", value: { apiKey } },
        { key: "engine.captureChunkingJev.apiKey", value: apiKey },
        { key: "engine.captureChunkingJev.apiKey.child", value: apiKey },
      ]) {
        await assert.rejects(check([change]), expected);
        await assert.rejects(check([ordinary, change]), expected);
      }
    }
    assert.equal(forwarded, 0);
    await assert.rejects(check([ordinary]), { error: "E_DENIED", reason: "model-licence-required" });
    await check([{ key: "engine.captureChunkingJev.apiKeyEnv", value: "CAPTURE_REFERENCE" }]);
    assert.equal(forwarded, 1);
  } finally { ledger.close(); }
});

it("awaits a rejected media check before allowing the config write", async () => {
  const ledger = new LicenceLedger(":memory:", memoryAuditSink(), () => 1);
  try {
    const failure = Promise.resolve().then(() => { throw new Error("media-not-supported"); });
    void failure.catch(() => {});
    const methods = guardMethods(buildLicenceSurface(ledger, () => ({}), () => failure), {
      resolve: () => ({ kind: "person", role: "owner", userId: "owner" }), now: () => 1,
      audit: memoryAuditSink(),
    });
    let writes = 0;
    await assert.rejects(async () => {
      await methods["model.licence.check"]!({ changes: [] }, {
        requestId: "test", connectionId: "test", signal: new AbortController().signal,
      });
      writes++;
    }, /media-not-supported/);
    assert.equal(writes, 0);
  } finally {
    ledger.close();
  }
});
