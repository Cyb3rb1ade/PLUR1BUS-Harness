import assert from "node:assert/strict";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { basename, join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { describe, it } from "node:test";
import { defaults } from "@plur1bus/config-schema";
import type { Engine } from "@cyb3rb1ade/plur1bus-memory/types/engine.js";
import { createIdentityService } from "../../src/identity/service.ts";
import { runImport } from "../../src/import/cli.ts";
import { targetIdentity } from "../../src/import/identity.ts";
import { importBackfill } from "../../src/import/importers/backfill.ts";
import { importHermes } from "../../src/import/importers/hermes.ts";
import { importOpenclaw } from "../../src/import/importers/openclaw.ts";
import { rollbackImport } from "../../src/import/rollback.ts";
import { createTargetSnapshot } from "../../src/import/snapshot-target.ts";
import { ImportError } from "../../src/import/types.ts";
import { checkTargetBytes } from "../../src/import/target-config.ts";
import { layout } from "../../src/paths.ts";
import { flatTestInternals } from "../helpers/flat-embedder.ts";
import { buildRollbackFixture, snapshotTree, useTempDirs } from "./helpers.ts";

const temp = useTempDirs();
const field = "/engine/captureChunkingJev/apiKey";
const refusal = { ok: false, error: "E_CONFIG_INVALID", reason: "config-invalid", message: field, exit: 2 };
const blocked = (e: unknown) => e instanceof ImportError && e.code === refusal.error
  && e.reason === refusal.reason && e.message === field;
const reference = { apiKeyEnv: "SAMPLE_CAPTURE" };
const config = (capture: unknown, agents = {}) => JSON.stringify({
  schemaVersion: 1, agents, engine: { captureChunkingJev: capture },
});
const call = (home: string, args: string[]) =>
  runImport([...args, "--home", home], { HOME: home }, home, flatTestInternals());

function fixture(kind: "hermes" | "openclaw") {
  const home = temp(), source = temp(), agent = kind === "hermes" ? "default" : "sample";
  const workspace = kind === "hermes" ? source : join(source, "workspace");
  mkdirSync(workspace, { recursive: true });
  writeFileSync(join(workspace, "SOUL.md"), "An offline import fixture.\n");
  if (kind === "hermes") writeFileSync(join(source, "config.yaml"), "_config_version: 45\n");
  else writeFileSync(join(source, "openclaw.json"), JSON.stringify({
    meta: { lastTouchedVersion: "2026.9.5" }, agents: { list: [{ id: agent, workspace }] },
  }));
  return { home, source, agent, path: join(home, "config.json") };
}

function legacy(kind: "hermes" | "openclaw", capture: unknown, original = config(capture)) {
  const fx = buildRollbackFixture(temp, {
    sourceType: kind, pre: { "config.json": original },
    modified: { "config.json": config({ apiKeyEnv: "CURRENT_CAPTURE" }) },
    created: { "agents/sample/SOUL.md": "Keep until restoration.\n" },
  });
  const report = JSON.parse(readFileSync(fx.reportPath, "utf8"));
  writeFileSync(fx.reportPath, JSON.stringify({ ...report, schema: "import." + kind + "/1" }));
  return fx;
}

it("checks every occurrence of the exact path in raw configuration bytes", () => {
  const rows = JSON.parse(readFileSync(new URL("../../../../tests/fixtures/capture-config-bytes.json", import.meta.url),
    "utf8")) as { name: string; input: string; blocked: boolean }[];
  assert.equal(rows.length, 30);
  const differences: string[] = [];
  for (const row of rows) {
    JSON.parse(row.input); // This table contains valid JSON, including values outside the native numeric range.
    let rejected = false;
    try { checkTargetBytes(Buffer.from(row.input)); }
    catch (e) { assert.ok(blocked(e)); rejected = true; }
    if (rejected !== row.blocked) differences.push(row.name);
  }
  assert.deepEqual(differences, []);
});

for (const kind of ["hermes", "openclaw"] as const) {
  describe(kind + " import capture admission", () => {
    it("refuses hidden earlier settings in the original target and the rollback copy", async () => {
      const { home, path, source } = fixture(kind);
      const raw = '{"schemaVersion":1,"agents":{},"engine":{"captureChunkingJev":{"apiKey":null}},'
        + '"engine":{"captureChunkingJev":{"apiKeyEnv":"ENV"}}}';
      writeFileSync(path, raw);
      for (const flags of [["--detect"], [], ["--apply"]]) {
        assert.deepEqual(await call(home, [kind, "--source", source, ...flags]), refusal);
        assert.equal(readFileSync(path, "utf8"), raw);
        assert.equal(existsSync(join(home, "imports")), false);
      }
      const fx = legacy(kind, reference, raw);
      for (const flags of [[], ["--apply", "--force"]]) {
        assert.deepEqual(await call(fx.home, [kind, "--rollback", fx.reportPath, ...flags]), refusal);
        assert.equal(readFileSync(fx.abs("config.json"), "utf8"), config({ apiKeyEnv: "CURRENT_CAPTURE" }));
        assert.equal(readFileSync(fx.abs("agents/sample/SOUL.md"), "utf8"), "Keep until restoration.\n");
      }
    });

    it("rejects the target before detection, snapshot or agent writes", async () => {
      for (const existing of [false, true]) {
        const { home, path, agent, source } = fixture(kind);
        const original = config({ ...reference, apiKey: existing ? null : "synthetic" }, existing ? { [agent]: {} } : {});
        writeFileSync(path, original);
        for (const flags of [["--detect"], [], ["--apply"]]) {
          assert.deepEqual(await call(home, [kind, "--source", source, ...flags]), refusal);
          assert.equal(readFileSync(path, "utf8"), original);
          for (const name of ["agents", "imports"]) assert.ok(!existsSync(join(home, name)));
        }
      }
    });

    it("rejects a forbidden port snapshot before the first side effect", async () => {
      const { home, path, source } = fixture(kind);
      writeFileSync(path, config(reference));
      let writes = 0;
      const run = kind === "hermes" ? importHermes : importOpenclaw;
      await assert.rejects(run({ home, source, apply: true, configPort: {
        get: async () => ({ revision: "one", config: { ...defaults(), engine: {
          captureChunkingJev: { apiKey: { nested: true } },
        } } }),
        set: async () => { writes++; return { revision: "two" }; },
      } }), blocked);
      assert.equal(writes, 0);
      assert.ok(!existsSync(join(home, "agents")));
      assert.ok(!existsSync(join(home, "imports")));
    });

    it("refuses to put back a prohibited historical config, including under force", async () => {
      for (const apiKey of [null, "synthetic", false, { nested: true }]) {
        const fx = legacy(kind, { ...reference, apiKey });
        const before = snapshotTree(fx.runDir);
        for (const flags of [[], ["--apply"], ["--apply", "--force"]]) {
          const args = [kind, "--rollback", fx.reportPath, ...flags];
          assert.deepEqual(await call(fx.home, args), refusal);
          assert.deepEqual(snapshotTree(fx.runDir), before);
          assert.equal(readFileSync(fx.abs("config.json"), "utf8"), config({ apiKeyEnv: "CURRENT_CAPTURE" }));
          assert.equal(readFileSync(fx.abs("agents/sample/SOUL.md"), "utf8"), "Keep until restoration.\n");
        }
      }
    });

    it("accepts the reference through a real import and a historical rollback", async () => {
      const { home, path, source, agent } = fixture(kind);
      writeFileSync(path, config(reference, { [agent]: {} }));
      const imported = await call(home, [kind, "--source", source, "--apply"]);
      assert.ok(imported.ok, JSON.stringify(imported));
      const fx = legacy(kind, reference);
      assert.ok((await call(fx.home, [kind, "--rollback", fx.reportPath, "--apply"])).ok);
      assert.equal(readFileSync(fx.abs("config.json"), "utf8"), config(reference));
      assert.ok(!existsSync(fx.abs("agents/sample/SOUL.md")));
    });
  });
}

it("checks the store probe even if the disk target changed during a port read", async () => {
  const { home, path, source } = fixture("openclaw");
  writeFileSync(path, config(reference));
  await assert.rejects(importOpenclaw({ home, source, apply: false, configPort: {
    get: async () => {
      writeFileSync(path, config({ apiKey: [] }));
      return { config: defaults(), revision: "one" };
    },
    set: async () => { throw new Error("unexpected write"); },
  } }), blocked);
  assert.ok(!existsSync(join(home, "agents")));
});

it("refuses capture in target identity without changing the ordinary fallback", () => {
  const home = temp(), path = join(home, "config.json");
  writeFileSync(path, config({ apiKey: 0 }));
  assert.throws(() => targetIdentity(home), blocked);
  writeFileSync(path, "{}");
  assert.equal(targetIdentity(home).configSource, "invalid-config");
});

it("checks the snapshot bytes before persisting them", () => {
  const home = temp(), run = temp();
  writeFileSync(join(home, "config.json"), config({ apiKey: null }));
  assert.throws(() => createTargetSnapshot(layout(home), run, "example"), blocked);
  assert.deepEqual(snapshotTree(run), []);
});

function linked(capture: unknown) {
  const fx = legacy("hermes", capture);
  writeFileSync(fx.ledgerPath, JSON.stringify({
    entity: "memory", action: "linked", idempotencyKey: "sample-link",
    details: { agentId: "sample", engineLink: "sample" },
  }) + "\n");
  return fx;
}

it("refuses a forbidden snapshot before unlinking an engine record", async () => {
  const fx = linked({ apiKey: null });
  let effects = 0;
  const engine = { memory: { unimport: async () => { effects++; return {}; } } };
  await assert.rejects(rollbackImport({ home: fx.home, reportPath: fx.reportPath,
    sourceType: "hermes", apply: true, engine: engine as unknown as Engine }), blocked);
  assert.equal(effects, 0);
});

it("checks the current target before opening the rollback engine", async () => {
  const fx = linked(reference);
  const bad = config({ apiKey: null });
  writeFileSync(fx.abs("config.json"), bad);
  await assert.rejects(rollbackImport({ home: fx.home, reportPath: fx.reportPath,
    sourceType: "hermes", apply: true, testInternals: flatTestInternals() }), blocked);
  assert.equal(readFileSync(fx.abs("config.json"), "utf8"), bad);
  assert.ok(!existsSync(fx.abs("state/lancedb")));
});

it("writes the verified bytes even if the snapshot changes during unlink", async () => {
  const fx = linked(reference);
  let effects = 0;
  const engine = { memory: { unimport: async () => {
    effects++;
    writeFileSync(join(fx.snapDir, "config.json"), config({ apiKey: null }));
    return {};
  } } };
  await rollbackImport({ home: fx.home, reportPath: fx.reportPath,
    sourceType: "hermes", apply: true, engine: engine as unknown as Engine });
  assert.equal(effects, 1);
  assert.equal(readFileSync(fx.abs("config.json"), "utf8"), config(reference));
});

it("checks backfill before opening the identity database or projecting an engine", async () => {
  for (const value of [{ apiKey: null }, reference]) {
    const home = temp(), l = layout(home);
    writeFileSync(l.configPath, config(value));
    const dbPath = join(l.state, "identity.sqlite");
    createIdentityService({ dbPath, clock: () => 1, audit() {} }).close();
    const before = snapshotTree(l.state);
    const result = await call(home, ["backfill", "--agent", "sample", "--apply"]);
    if ("apiKey" in value) {
      assert.deepEqual(result, refusal);
      assert.deepEqual(snapshotTree(l.state), before);
    } else {
      assert.ok(result.ok, JSON.stringify(result));
    }
  }
});

for (const path of ["rejected", "apply", "preview", "setup failure"] as const) {
  it("releases the identity database during backfill " + path, async t => {
    const home = temp(), l = layout(home);
    const dbPath = join(l.state, "identity.sqlite");
    createIdentityService({ dbPath, clock: () => 1, audit() {} }).close();
    writeFileSync(l.configPath, config(path === "rejected" ? { apiKey: null } : reference));

    // Keep real handles alive so a garbage collection cannot mask a missing close.
    const handles = new Set<DatabaseSync>();
    const exec = DatabaseSync.prototype.exec;
    t.mock.method(DatabaseSync.prototype, "exec", function(this: DatabaseSync, sql: string) {
      if (basename(this.location() ?? "") === "identity.sqlite") handles.add(this);
      return exec.call(this, sql);
    });
    try {
      if (path === "setup failure") {
        const failure = new Error("test engine unavailable");
        await assert.rejects(importBackfill({
          home, agentId: "sample", get testInternals(): never { throw failure; },
        }), error => error === failure);
      } else {
        const result = await call(home, ["backfill", "--agent", "sample", ...(path === "preview" ? [] : ["--apply"])]);
        if (path === "rejected") assert.deepEqual(result, refusal);
        else assert.ok(result.ok, JSON.stringify(result));
      }
      assert.equal(handles.size, path === "rejected" ? 0 : 1);
      for (const db of handles) assert.equal(db.isOpen, false, "identity connection still open after backfill");
    } finally {
      for (const db of handles) if (db.isOpen) db.close();
    }
  });
}
