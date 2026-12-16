import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { once } from "node:events";
import { mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { createServer } from "node:net";
import { join } from "node:path";
import { test } from "node:test";
import { setTimeout as delay } from "node:timers/promises";
import { connect, engineRunFiles } from "@plur1bus/module-api";
import { AdminStore } from "../../packages/core/src/identity/admin-store.ts";
import { layout } from "../../packages/core/src/paths.ts";
import { tempDir } from "../../packages/core/test/helpers/temp-dir.ts";
import { startProcessTarget } from "../core-parity/target.ts";

async function freePort(): Promise<number> {
  const probe = createServer().listen(0, "127.0.0.1");
  await once(probe, "listening");
  const port = (probe.address() as { port: number }).port;
  const closed = once(probe, "close");
  probe.close();
  await closed;
  return port;
}

type ShadowClass = "egress" | "policy";
type ShadowCounts = { same: number; different: number; unavailable: number };

// Only these counters may enter a failure message. Never print the response body.
function shadowCounts(body: string): Record<ShadowClass, ShadowCounts> {
  const counts = {
    policy: { same: 0, different: 0, unavailable: 0 },
    egress: { same: 0, different: 0, unavailable: 0 },
  };
  const seen = new Set<string>();
  for (const line of body.split(/\r?\n/u)) {
    if (!/^[ \t]*plur1bus_shadow_decisions_total(?![a-zA-Z0-9_:])/u.test(line)) continue;
    const match = /^plur1bus_shadow_decisions_total\{class="(egress|policy)",outcome="(same|different|unavailable)"\} (0|[1-9]\d*)$/u.exec(line);
    assert.ok(match, "invalid shadow series");
    const id = match[1] + "/" + match[2];
    assert.ok(!seen.has(id), "duplicate shadow counter");
    seen.add(id);
    const value = Number(match[3]);
    assert.ok(Number.isSafeInteger(value), "invalid shadow counter");
    const kind = match[1] as ShadowClass;
    const key = match[2] as keyof ShadowCounts;
    counts[kind][key] = value;
  }
  return counts;
}

function shadowSummary(kind: ShadowClass, counts: ShadowCounts): string {
  return kind + " same=" + counts.same + " different=" + counts.different + " unavailable=" + counts.unavailable;
}

async function until<T>(probe: (signal: AbortSignal) => T | undefined | Promise<T | undefined>, observation: () => string): Promise<T> {
  const budget = 8_000;
  const deadline = performance.now() + budget;
  const controller = new AbortController();
  const expired = () => new Error("expected shadow observation did not arrive (" + observation() + ")");
  let timer: ReturnType<typeof setTimeout> | undefined;
  const limit = new Promise<never>((_, reject) => {
    timer = setTimeout(() => {
      const error = expired();
      reject(error);
      controller.abort(error);
    }, budget);
  });
  try {
    do {
      const found = await Promise.race([probe(controller.signal), limit]);
      // A delayed timer must not turn a late response into a success.
      if (performance.now() >= deadline) break;
      if (found !== undefined) return found;
      await Promise.race([delay(50, undefined, { signal: controller.signal }), limit]);
    } while (performance.now() < deadline);
    throw expired();
  } finally {
    clearTimeout(timer);
    controller.abort();
  }
}

async function waitForMatches(
  scrape: (signal: AbortSignal) => Promise<string>,
  kind: ShadowClass,
  expected: number,
  stable?: ShadowCounts,
): Promise<void> {
  let latest: ShadowCounts | undefined;
  await until(async signal => {
    const all = shadowCounts(await scrape(signal));
    if (stable) assert.deepEqual(all[kind === "policy" ? "egress" : "policy"], stable);
    const next = all[kind];
    if (latest && (next.same < latest.same || next.different < latest.different || next.unavailable < latest.unavailable)) {
      throw new Error("shadow counter decreased");
    }
    latest = next;
    return latest.same === expected && latest.different === 0 && latest.unavailable === 0 ? true : undefined;
  }, () => "expected " + expected + " matches, " + (latest
    ? "observed " + shadowSummary(kind, latest)
    : "no completed " + kind + " scrape"));
}

test("shadow observations require exact counts for the requested class", () => {
  const line = (outcome: string, n: number) => 'plur1bus_shadow_decisions_total{class="policy",outcome="' + outcome + '"} ' + n;
  const valid = line("same", 2);
  const data = [
    "# TYPE plur1bus_shadow_decisions_total counter", valid,
    'plur1bus_shadow_decisions_total{class="egress",outcome="same"} 1',
    "unrelated_metric 9",
  ].join("\r\n");
  assert.deepEqual(shadowCounts(data).policy, { same: 2, different: 0, unavailable: 0 });
  assert.deepEqual(shadowCounts(data).egress, { same: 1, different: 0, unavailable: 0 });
  assert.deepEqual(shadowCounts("").policy, { same: 0, different: 0, unavailable: 0 });
  assert.equal(shadowCounts(line("same", 20)).policy.same, 20);
  assert.throws(() => shadowCounts(valid + "\n" + valid), /duplicate shadow counter/u);
  assert.throws(() => shadowCounts(line("same", 1e20)), /invalid shadow counter/u);
  assert.equal(shadowCounts("other_" + valid).policy.same, 0);
  assert.equal(shadowCounts(valid.replace("_total", "_total_extra")).policy.same, 0);
  for (const invalid of [
    valid + "0.2", valid + " trailing", line("unavailable", 1) + ".0",
    line("other", 1), line("same", -1), " " + valid, valid.replace("policy", "other"),
    valid.replace("} 2", ',extra="private-field"} 1'),
  ]) {
    assert.throws(() => shadowCounts(valid + "\n" + invalid), { message: "invalid shadow series" });
  }
  assert.deepEqual(shadowCounts([line("same", 1), line("different", 1), line("unavailable", 3)].join("\n")).policy,
    { same: 1, different: 1, unavailable: 3 });
});

test("policy timeout diagnostics retain only bounded outcome counts", () => {
  const body = [
    "unrelated_metric 99",
    'plur1bus_shadow_decisions_total{class="policy",outcome="unavailable"} 1',
    'plur1bus_shadow_decisions_total{class="policy",outcome="same"} 1',
    'unrelated_metric{class="policy",outcome="extra"} 8',
  ].join("\n");
  assert.equal(shadowSummary("policy", shadowCounts(body).policy), "policy same=1 different=0 unavailable=1");
});

test("a missing policy match reports unavailable comparisons without extending the deadline", async t => {
  let elapsed = 0;
  const clock = t.mock.method(performance, "now", () => elapsed);
  try {
    let reads = 0;
    await assert.doesNotReject(waitForMatches(async () => {
      if (++reads === 1) { elapsed = 7_999; return ""; }
      assert.equal(reads, 2);
      return 'plur1bus_shadow_decisions_total{class="policy",outcome="same"} 2';
    }, "policy", 2));
    assert.equal(reads, 2);
    for (const [same, different, unavailable] of [[1, 0, 1], [1, 1, 0], [2, 0, 1], [2, 1, 0], [20, 0, 0]]) {
      const body = [
        "unrelated_metric 99",
        'plur1bus_shadow_decisions_total{class="policy",outcome="same"} ' + same,
        'plur1bus_shadow_decisions_total{class="policy",outcome="different"} ' + different,
        'plur1bus_shadow_decisions_total{class="policy",outcome="unavailable"} ' + unavailable,
      ].join("\n");
      const expected = "policy same=" + same + " different=" + different + " unavailable=" + unavailable;
      // Check the same count within the window and exactly on expiry.
      for (const limit of [1, 2]) {
        let scrapes = 0;
        await assert.rejects(waitForMatches(async () => {
          assert.ok(++scrapes <= limit, "no additional scrape after the deadline");
          if (scrapes === limit) elapsed += 8_000;
          return body;
        }, "policy", 2), {
          message: "expected shadow observation did not arrive (expected 2 matches, observed " + expected + ")",
        });
        assert.equal(scrapes, limit);
      }
    }
  } finally {
    clock.mock.restore();
  }
});

test("shadow counts cannot regress or change in the other class", async () => {
  const value = (name: string, n: number) => 'plur1bus_shadow_decisions_total{class="policy",outcome="' + name + '"} ' + n;
  const valid = value("same", 2);
  for (const first of [value("same", 20), value("different", 1), value("unavailable", 1)]) {
    let reads = 0;
    await assert.rejects(waitForMatches(async () => ++reads === 1 ? first : valid, "policy", 2),
      { message: "shadow counter decreased" });
    assert.equal(reads, 2);
  }
  const mixed = valid + '\nplur1bus_shadow_decisions_total{class="egress",outcome="different"} 1';
  await assert.rejects(waitForMatches(async () => mixed, "policy", 2,
    { same: 1, different: 0, unavailable: 0 }), { code: "ERR_ASSERTION" });
});

test("a last policy response must finish before the deadline", async t => {
  let elapsed = 0;
  const clock = t.mock.method(performance, "now", () => elapsed);
  try {
    const answer = async (duration: number) => {
      elapsed += duration;
      return 'plur1bus_shadow_decisions_total{class="policy",outcome="same"} 2';
    };
    await waitForMatches(() => answer(7_999), "policy", 2);
    for (const late of [8_000, 8_200]) {
      await assert.rejects(waitForMatches(() => answer(late), "policy", 2), /expected shadow observation did not arrive/u);
    }
  } finally {
    clock.mock.restore();
  }
});

test("a stalled metrics body is aborted at the observation deadline", async t => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  let observed: AbortSignal | undefined;
  const pending = waitForMatches(async signal => {
    observed = signal;
    return new Promise<string>(() => {});
  }, "policy", 2);
  assert.ok(observed);
  const rejected = assert.rejects(pending, {
    message: "expected shadow observation did not arrive (expected 2 matches, no completed policy scrape)",
  });
  t.mock.timers.tick(7_999);
  assert.equal(observed.aborted, false);
  t.mock.timers.tick(1);
  assert.equal(observed.aborted, true);
  await rejected;
});

for (const enabled of [false, true]) {
  test("Flip 1.1 front door, switch " + (enabled ? "on" : "off"), async t => {
    const home = tempDir("shadow-");
    const l = layout(home);
    const port = await freePort();
    const target = await startProcessTarget("rust", {
      home,
      config: cfg => {
        cfg.metrics = { enabled: true, port };
        cfg.egress = { ...cfg.egress, allowHosts: ["127.0.0.1"], allowLoopback: true };
        cfg.agents.bernd.coding = true;
      },
      env: {
        PLUR1BUS_INTERNAL_DECISION_SHADOW: enabled ? "1" : undefined,
        PLUR1BUS_SECRETS_KEYRING: "memory",
        PLUR1BUS_ENGINE_IMPL: "node",
        PLUR1BUS_NATIVE_BIN: process.env.PLUR1BUS_BIN,
      },
    });
    try {
      const expectedServerPid = Number(readFileSync(l.corePid, "utf8").split(" ")[0]);
      const open = { address: target.address, expectedServerPid };
      const token = "e".repeat(64);
      writeFileSync(engineRunFiles(home).token, token, { mode: 0o600 });
      const engine = await connect({ ...open, token, engine: { clientId: "plur1bus-engine", token } });
      const owner = await connect({ ...open, token: target.token });
      const link = await connect({ ...open, token: readFileSync(join(l.run, "core-legacy.token"), "utf8").trim() });
      try {
        const sample = { kind: "egress", revision: "0123456789abcdef", facts: {
          config: { allowHosts: ["127.0.0.1"], allowPorts: [443], allowLoopback: true },
          url: { scheme: "https", hostname: "127.0.0.1", port: null, credentials: false }, a2a: false,
        } };
        for (const peer of [owner, engine]) {
          await assert.rejects(() => peer.call("bridge.shadow.compare", sample), { reason: "bridge-principal" });
        }
        if (enabled) {
          assert.deepEqual(await link.call("bridge.shadow.compare", sample), {
            revision: sample.revision, decision: { allowed: true, host: "127.0.0.1", port: 443, address: "127.0.0.1", family: 4 },
          });
        } else {
          await assert.rejects(() => link.call("bridge.shadow.compare", sample), { reason: "bridge-principal" });
        }

        const metricsToken = readFileSync(join(l.state, "metrics.token"), "utf8").trim();
        const scrape = async (signal: AbortSignal) => {
          const response = await fetch("http://127.0.0.1:" + port + "/metrics", {
            signal,
            headers: { authorization: "Bearer " + metricsToken },
          });
          assert.equal(response.status, 200, "shadow metrics endpoint");
          return response.text();
        };
        const readOnce = () => until(scrape, () => "single metrics scrape");
        const decide = () => engine.call("host.egress.decide", { scheme: "https", host: "127.0.0.1.", port: 443 });
        const allowed = { allowed: true, host: "127.0.0.1", port: 443, address: "127.0.0.1", family: 4 };
        assert.deepEqual(await decide(), allowed);
        if (!enabled) {
          await delay(150);
          assert.equal((await readOnce()).includes("plur1bus_shadow_decisions_total"), false);
          return;
        }
        const oneEgress = { same: 1, different: 0, unavailable: 0 };
        const twoPolicies = { same: 2, different: 0, unavailable: 0 };
        await waitForMatches(scrape, "egress", 1, { same: 0, different: 0, unavailable: 0 });

        const workspace = join(home, "agents", "bernd", "workspace");
        mkdirSync(workspace, { recursive: true });
        execFileSync("git", ["init", "--quiet", workspace]);
        const code = () => owner.call("code.session.open", {
          agentId: "bernd", root: workspace, interactive: false,
          caller: { channel: "cli", accountId: "fixture", userId: "owner" },
        });
        assert.ok(await code());
        await waitForMatches(scrape, "policy", 2, oneEgress);
        const people = new AdminStore({ path: join(l.state, "admin.sqlite"), ownerId: "local-owner" });
        try {
          people.setRole("fixture-second-owner", "owner", () => {});
          people.setDisabled("local-owner", true, "fixture-second-owner", Date.now(), () => {});
          await assert.rejects(code, { error: "E_UNAUTHORIZED", reason: "no-principal" });
          await delay(150);
          assert.deepEqual(shadowCounts(await readOnce()), { policy: twoPolicies, egress: oneEgress });
        } finally {
          people.close();
        }

        await engine.call("events.subscribe", { names: ["egress.changed"] });
        let changed: unknown;
        engine.onNotification((method, params) => { if (method === "egress.changed") changed = params; });
        const config = JSON.parse(readFileSync(l.configPath, "utf8"));
        config.egress.allowHosts.push("xn--a.example");
        const tmp = l.configPath + ".next";
        writeFileSync(tmp, JSON.stringify(config));
        renameSync(tmp, l.configPath);
        const event = await until(() => changed as { revision: string } | undefined, () => "egress configuration change");
        assert.match(event.revision, /^[a-f0-9]{16}$/u);
        assert.deepEqual(await decide(), allowed, "the native refusal must not replace the primary result");
        await until(() => {
          const line = readFileSync(l.logFile("core"), "utf8").split("\n")
            .find(row => row.includes("native shadow decision differs"));
          return line?.includes(event.revision) ? line : undefined;
        }, () => "egress difference for the new revision").then(line => {
          assert.match(line, /"class":"egress".*"rule":"allowed"/u);
          assert.doesNotMatch(line, /127\.0\.0\.1|xn--a\.example|local-owner/u);
        });
        assert.deepEqual(shadowCounts(await readOnce()), {
          policy: twoPolicies, egress: { same: 1, different: 1, unavailable: 0 },
        });
        t.diagnostic("3 authoritative egress decisions across both legs, 1 divergence, 2 policy matches and live owner refusal");
      } finally {
        await Promise.all([link.close(), owner.close(), engine.close()]);
      }
    } finally { await target.stop(); }
  });
}
