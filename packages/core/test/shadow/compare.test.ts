import assert from "node:assert/strict";
import { once } from "node:events";
import { test } from "node:test";
import type { Call, Context, Grant } from "../../src/policy/decide.ts";
import type { EgressConfig } from "../../src/egress/policy.ts";
import { comparePolicy } from "../../src/shadow/policy.ts";
import { createEgress } from "../../src/egress/service.ts";
import { createDecisionShadow, SHADOW_BUDGET_MS, type DecisionShadow } from "../../src/shadow/compare.ts";

test("egress keeps the primary decision, captured revision and entire DNS answer", async () => {
  let lookups = 0;
  let revision = "0123456789abcdef";
  const config = { allowHosts: ["*.example.test"], allowPorts: [443], allowLoopback: false };
  const observations: unknown[] = [];
  const egress = createEgress({
    config: () => config,
    resolver: async () => {
      lookups++;
      revision = "fedcba9876543210";
      return [{ address: "8.8.8.8", family: 4 }, { address: "1.1.1.1", family: 4 }];
    },
    shadow: { revision: () => revision, submit: (...sample) => observations.push(sample) },
  });
  assert.deepEqual(await egress.decide("https://UPPER.example.test.:443/private?secret=x"), {
    allowed: true, host: "upper.example.test", port: 443, address: "8.8.8.8", family: 4,
  });
  assert.equal(lookups, 1);
  assert.equal(observations.length, 1);
  const [kind, rev, facts] = observations[0] as [string, string, { url: unknown; resolution: unknown }];
  assert.equal(kind, "egress");
  assert.equal(rev, "0123456789abcdef");
  assert.deepEqual(facts.url, { scheme: "https", hostname: "upper.example.test.", port: null, credentials: false });
  assert.deepEqual(facts.resolution, { host: "upper.example.test", answers: [
    { address: "8.8.8.8", family: 4 }, { address: "1.1.1.1", family: 4 },
  ] });
  assert.doesNotMatch(JSON.stringify(observations), /\/private|secret=x/);
});

test("shadow logs differences with fixed fields and frees a timed-out slot", async t => {
  const events = new EventTarget();
  let calls = 0;
  const logs: unknown[] = [];
  const metrics: string[] = [];
  const shadow = createDecisionShadow({
    native: async (_facts, signal) => {
      calls++;
      if (calls === 1) {
        assert.equal(signal.aborted, false);
        return await new Promise(() => {});
      }
      return { revision: "0123456789abcdef", decision: { allowed: true } };
    },
    count: (kind, outcome) => { metrics.push(`${kind}:${outcome}`); events.dispatchEvent(new Event(outcome)); },
    warn: (_message, fields) => logs.push(fields),
  });
  const put = () => shadow.submit("egress", "0123456789abcdef", { secret: "hidden.example.test" },
    { allowed: false, reason: "host-not-allowed" }, "host-not-allowed");
  const expired = once(events, "unavailable");
  const started = performance.now();
  put();
  assert.equal(calls, 0);
  await expired;
  const elapsed = performance.now() - started;
  t.diagnostic("hanging shadow expired after " + elapsed.toFixed(2) + " ms");
  assert.ok(elapsed >= SHADOW_BUDGET_MS - 2 && elapsed < 500, `shadow slot took ${elapsed} ms for a ${SHADOW_BUDGET_MS} ms deadline`);
  const compared = once(events, "different");
  put();
  await compared;
  assert.deepEqual(metrics, ["egress:unavailable", "egress:different"]);
  assert.deepEqual(logs, [{ class: "egress", rule: "host-not-allowed", revision: "0123456789abcdef" }]);
});

test("K2-D1 and R-K-17 refuse before DNS and any transport effect", async () => {
  let lookups = 0;
  const config = {
    allowHosts: ["host"], allowPorts: [443], allowLoopback: false,
    modelDownloads: null,
  };
  const observations: unknown[] = [];
  const egress = createEgress({
    config: () => config as unknown as EgressConfig,
    resolver: async () => { lookups++; throw new Error("unexpected resolver call"); },
    shadow: { revision: () => "0123456789abcdef", submit: (...sample) => observations.push(sample) },
  });
  await assert.rejects(egress.request("https://huggingface.co/a/b/resolve/main/config.json", {
    userAgent: "fixture", modelDownload: true,
  }), TypeError);
  const target = "custom://host:443\\x"; // Existing R-K-17 vector.
  assert.deepEqual(await egress.decide(target), { allowed: false, reason: "invalid-url", message: "not a valid URL" });
  assert.equal(lookups, 0);
  assert.equal((observations[0] as [string, string, { url: unknown }])[2].url, null);
});

test("policy snapshots use the existing clock and grant reads once and keep the primary result", () => {
  const grant: Grant = {
    id: "fixture-grant", capability: "fs.read", person: "fixture-owner", agent: "fixture-agent",
    scope: "session", createdAt: 100, sessionId: "fixture-session", surface: 3,
    match: { kind: "path", path: "/fixture/Café", access: "read", recursive: true },
  };
  const call: Call = {
    capability: "fs.read", tool: "file.read", flags: { outsideRoots: true, denyListHit: false },
    targets: ["/fixture/Café/file"], access: "read", actionHash: "fixture-hash",
  };
  const ctx: Context = { principal: { person: grant.person }, subject: { kind: "agent", agentId: grant.agent }, surface: 0, sessionId: "fixture-session" };
  const reads: string[] = [];
  let sample: unknown;
  const shadow: DecisionShadow = {
    revision: () => "0123456789abcdef",
    submit: (...args) => { sample = structuredClone(args); throw new Error("unavailable"); },
  };
  const primary = comparePolicy(shadow, call, ctx, {
    clock: { now: () => { reads.push("now"); return 200; } },
    grants: {
      list: () => { reads.push("list"); return [grant]; },
      get: () => { throw new Error("unexpected second grant read"); },
      maxGrantDays: () => { reads.push("maxDays"); return 90; },
    },
  });
  assert.deepEqual(primary, { kind: "allow", via: "grant", grantId: "fixture-grant" });
  assert.deepEqual(reads, ["now", "list", "maxDays"]);
  const [, revision, facts, decision] = sample as [unknown, unknown, { grants: Grant[]; now: number; maxDays: number }, object];
  assert.equal(revision, "0123456789abcdef");
  assert.equal(facts.now, 200);
  assert.equal(facts.maxDays, 90);
  assert.equal(facts.grants[0]?.match.kind, "path");
  assert.deepEqual(decision, { kind: "allow", via: "grant", grantId: "4", normal: ["/fixture/café/file"] });
  assert.doesNotMatch(JSON.stringify(sample), /fixture-owner|fixture-agent|fixture-session|fixture-grant/u);
});
