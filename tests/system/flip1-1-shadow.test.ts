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

async function until<T>(probe: () => T | undefined | Promise<T | undefined>): Promise<T> {
  const deadline = performance.now() + 8_000;
  do {
    const found = await probe();
    if (found !== undefined) return found;
    await delay(50);
  } while (performance.now() < deadline);
  throw new Error("expected shadow observation did not arrive");
}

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
        const scrape = async () => (await fetch("http://127.0.0.1:" + port + "/metrics", {
          headers: { authorization: "Bearer " + metricsToken },
        })).text();
        const decide = () => engine.call("host.egress.decide", { scheme: "https", host: "127.0.0.1.", port: 443 });
        const allowed = { allowed: true, host: "127.0.0.1", port: 443, address: "127.0.0.1", family: 4 };
        assert.deepEqual(await decide(), allowed);
        if (!enabled) {
          await delay(150);
          assert.doesNotMatch(await scrape(), /plur1bus_shadow_decisions_total/u);
          return;
        }
        const same = 'plur1bus_shadow_decisions_total{class="egress",outcome="same"} 1';
        await until(async () => (await scrape()).includes(same) ? true : undefined);

        const workspace = join(home, "agents", "bernd", "workspace");
        mkdirSync(workspace, { recursive: true });
        execFileSync("git", ["init", "--quiet", workspace]);
        const code = () => owner.call("code.session.open", {
          agentId: "bernd", root: workspace, interactive: false,
          caller: { channel: "cli", accountId: "fixture", userId: "owner" },
        });
        assert.ok(await code());
        await until(async () => (await scrape()).includes('plur1bus_shadow_decisions_total{class="policy",outcome="same"} 2') ? true : undefined);
        const people = new AdminStore({ path: join(l.state, "admin.sqlite"), ownerId: "local-owner" });
        try {
          people.setRole("fixture-second-owner", "owner", () => {});
          people.setDisabled("local-owner", true, "fixture-second-owner", Date.now(), () => {});
          await assert.rejects(code, { error: "E_UNAUTHORIZED", reason: "no-principal" });
          await delay(150);
          assert.match(await scrape(), /plur1bus_shadow_decisions_total\{class="policy",outcome="same"\} 2/u);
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
        const event = await until(() => changed as { revision: string } | undefined);
        assert.match(event.revision, /^[a-f0-9]{16}$/u);
        assert.deepEqual(await decide(), allowed, "the native refusal must not replace the primary result");
        await until(() => {
          const line = readFileSync(l.logFile("core"), "utf8").split("\n")
            .find(row => row.includes("native shadow decision differs"));
          return line?.includes(event.revision) ? line : undefined;
        }).then(line => {
          assert.match(line, /"class":"egress".*"rule":"allowed"/u);
          assert.doesNotMatch(line, /127\.0\.0\.1|xn--a\.example|local-owner/u);
        });
        assert.match(await scrape(), /plur1bus_shadow_decisions_total\{class="egress",outcome="different"\} 1/u);
        t.diagnostic("3 authoritative egress decisions across both legs, 1 divergence, 2 policy matches and live owner refusal");
      } finally {
        await Promise.all([link.close(), owner.close(), engine.close()]);
      }
    } finally { await target.stop(); }
  });
}
