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
function shadowCounts(body: string, kind: ShadowClass): ShadowCounts {
  const counts: ShadowCounts = { same: 0, different: 0, unavailable: 0 };
  const seen = new Set<string>();
  for (const line of body.split(/\r?\n/u)) {
    const match = /^plur1bus_shadow_decisions_total\{class="(egress|policy)",outcome="(same|different|unavailable)"\} (\d+)$/u.exec(line);
    if (!match || match[1] !== kind) continue;
    const key = match[2] as keyof ShadowCounts;
    assert.ok(!seen.has(key), "duplicate shadow counter");
    seen.add(key);
    const value = Number(match[3]);
    assert.ok(Number.isSafeInteger(value), "invalid shadow counter");
    counts[key] = value;
  }
  return counts;
}

function shadowSummary(kind: ShadowClass, counts: ShadowCounts): string {
  return kind + " same=" + counts.same + " different=" + counts.different + " unavailable=" + counts.unavailable;
}

async function until<T>(probe: () => T | undefined | Promise<T | undefined>, observation: () => string): Promise<T> {
  const deadline = performance.now() + 8_000;
  do {
    const found = await probe();
    if (found !== undefined) return found;
    await delay(50);
  } while (performance.now() < deadline);
  throw new Error("expected shadow observation did not arrive (" + observation() + ")");
}

async function waitForMatches(scrape: () => Promise<string>, kind: ShadowClass, expected: number): Promise<void> {
  let latest: ShadowCounts;
  await until(async () => {
    latest = shadowCounts(await scrape(), kind);
    return latest.same === expected && latest.different === 0 && latest.unavailable === 0 ? true : undefined;
  }, () => "expected " + expected + " matches, observed " + shadowSummary(kind, latest));
}

test("shadow observations require exact counts for the requested class", () => {
  const line = (outcome: string, n: number) => 'plur1bus_shadow_decisions_total{class="policy",outcome="' + outcome + '"} ' + n;
  const valid = line("same", 2);
  const data = [
    "# TYPE plur1bus_shadow_decisions_total counter", valid,
    'plur1bus_shadow_decisions_total{class="egress",outcome="same"} 1',
    "unrelated_metric 9",
  ].join("\r\n");
  assert.deepEqual(shadowCounts(data, "policy"), { same: 2, different: 0, unavailable: 0 });
  assert.deepEqual(shadowCounts(data, "egress"), { same: 1, different: 0, unavailable: 0 });
  assert.deepEqual(shadowCounts("", "policy"), { same: 0, different: 0, unavailable: 0 });
  assert.equal(shadowCounts(line("same", 20), "policy").same, 20);
  assert.throws(() => shadowCounts(valid + "\n" + valid, "policy"), /duplicate shadow counter/u);
  assert.throws(() => shadowCounts(line("same", 1e20), "policy"), /invalid shadow counter/u);
  assert.equal(shadowCounts("other_" + valid, "policy").same, 0);
  assert.equal(shadowCounts(valid + "0.2", "policy").same, 0);
  assert.equal(shadowCounts(valid + " trailing", "policy").same, 0);
  assert.deepEqual(shadowCounts([line("same", 1), line("different", 1), line("unavailable", 3)].join("\n"), "policy"),
    { same: 1, different: 1, unavailable: 3 });
});

test("policy timeout diagnostics retain only bounded outcome counts", () => {
  const body = [
    "unrelated_metric 99",
    'plur1bus_shadow_decisions_total{class="policy",outcome="unavailable"} 1',
    'plur1bus_shadow_decisions_total{class="policy",outcome="same"} 1',
    'plur1bus_shadow_decisions_total{class="policy",outcome="extra"} 8',
  ].join("\n");
  assert.equal(shadowSummary("policy", shadowCounts(body, "policy")), "policy same=1 different=0 unavailable=1");
});

test("a missing policy match reports unavailable comparisons without extending the deadline", async t => {
  let elapsed = 0;
  const clock = t.mock.method(performance, "now", () => elapsed);
  try {
    let reads = 0;
    await waitForMatches(async () => {
      if (++reads === 1) { elapsed = 7_999; return ""; }
      assert.equal(reads, 2);
      return 'plur1bus_shadow_decisions_total{class="policy",outcome="same"} 2';
    }, "policy", 2);
    assert.equal(reads, 2);
    for (const [same, different, unavailable] of [[1, 0, 1], [1, 1, 0], [2, 0, 1], [2, 1, 0], [20, 0, 0]]) {
      let scrapes = 0;
      const expected = "policy same=" + same + " different=" + different + " unavailable=" + unavailable;
      await assert.rejects(waitForMatches(async () => {
        assert.equal(++scrapes, 1, "no additional scrape after the deadline");
        elapsed += 8_000;
        return [
          "unrelated_metric 99",
          'plur1bus_shadow_decisions_total{class="policy",outcome="same"} ' + same,
          'plur1bus_shadow_decisions_total{class="policy",outcome="different"} ' + different,
          'plur1bus_shadow_decisions_total{class="policy",outcome="unavailable"} ' + unavailable,
        ].join("\n");
      }, "policy", 2), {
        message: "expected shadow observation did not arrive (expected 2 matches, observed " + expected + ")",
      });
      assert.equal(scrapes, 1);
    }
  } finally {
    clock.mock.restore();
  }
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
        const scrape = async () => {
          const response = await fetch("http://127.0.0.1:" + port + "/metrics", {
            headers: { authorization: "Bearer " + metricsToken },
          });
          assert.equal(response.status, 200, "shadow metrics endpoint");
          return response.text();
        };
        const decide = () => engine.call("host.egress.decide", { scheme: "https", host: "127.0.0.1.", port: 443 });
        const allowed = { allowed: true, host: "127.0.0.1", port: 443, address: "127.0.0.1", family: 4 };
        assert.deepEqual(await decide(), allowed);
        if (!enabled) {
          await delay(150);
          assert.equal((await scrape()).includes("plur1bus_shadow_decisions_total"), false);
          return;
        }
        await waitForMatches(scrape, "egress", 1);

        const workspace = join(home, "agents", "bernd", "workspace");
        mkdirSync(workspace, { recursive: true });
        execFileSync("git", ["init", "--quiet", workspace]);
        const code = () => owner.call("code.session.open", {
          agentId: "bernd", root: workspace, interactive: false,
          caller: { channel: "cli", accountId: "fixture", userId: "owner" },
        });
        assert.ok(await code());
        await waitForMatches(scrape, "policy", 2);
        const people = new AdminStore({ path: join(l.state, "admin.sqlite"), ownerId: "local-owner" });
        try {
          people.setRole("fixture-second-owner", "owner", () => {});
          people.setDisabled("local-owner", true, "fixture-second-owner", Date.now(), () => {});
          await assert.rejects(code, { error: "E_UNAUTHORIZED", reason: "no-principal" });
          await delay(150);
          assert.deepEqual(shadowCounts(await scrape(), "policy"), { same: 2, different: 0, unavailable: 0 });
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
        assert.deepEqual(shadowCounts(await scrape(), "egress"), { same: 1, different: 1, unavailable: 0 });
        t.diagnostic("3 authoritative egress decisions across both legs, 1 divergence, 2 policy matches and live owner refusal");
      } finally {
        await Promise.all([link.close(), owner.close(), engine.close()]);
      }
    } finally { await target.stop(); }
  });
}
