/** A supervised importer must restore Engine writes, not only the legacy config/agent snapshot. */
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { join } from "node:path";
import { chmodSync, existsSync, mkdirSync, readFileSync, rmSync, statSync, symlinkSync, writeFileSync } from "node:fs";
import { inspectColdRestore } from "../../src/import/target-config.ts";
import { priorColdConfig, useTempDirs } from "./helpers.ts";
import { DatabaseSync } from "node:sqlite";

const temp = useTempDirs();
const RUN = "cf1f187b-a9b9-4217-bb5e-303c25497a6e";
const config = Buffer.from('{"schemaVersion":1,"agents":{}}\n');

async function factory() {
  const module = await import("../../src/import/maintenance-snapshot.ts").catch(() => undefined);
  assert.equal(typeof module?.createColdSnapshot, "function", "maintenance needs a complete cold target backup");
  return module!;
}

function fixture(home: string) {
  const state = join(home, "state");
  mkdirSync(join(state, "lancedb"), { recursive: true });
  writeFileSync(join(state, "lancedb", "cards"), "baseline cards");
  writeFileSync(join(state, "core.lock"), "lock identity");
  writeFileSync(join(state, "api.db"), "API state");
  mkdirSync(join(state, "audit"));
  writeFileSync(join(state, "audit", "events"), "audit before");
  return [{ id: "state", path: state, kind: "directory" as const,
    preserve: ["core.lock", "api.db", "api.db-wal", "api.db-shm", "audit"] }];
}

const sha = (bytes: Buffer) => createHash("sha256").update(bytes).digest("hex");
const repeated = String.raw`{"engine":{"captureChunkingJev":{"\u0061piKey":null}},"eng\u0069ne":{"captureChunkingJev":{"apiKeyEnv":"ENV"}}}`;

describe("supervised capture settings", () => {
  it("inspecting a missing baseline never creates its import directories", async () => {
    const home = temp();
    const options = { home, runId: RUN, roots: fixture(home), sha256: sha(config) };
    await assert.rejects(inspectColdRestore(options));
    assert.equal(existsSync(join(home, "imports")), false);
    mkdirSync(join(home, "imports"));
    await assert.rejects(inspectColdRestore(options));
    assert.equal(existsSync(join(home, "imports", RUN)), false);
  });

  it("leaves directory modes intact on inspection and secures the worker before restore", async () => {
    const api = await factory();
    const home = temp();
    const options = { home, runId: RUN, roots: fixture(home) };
    const { sha256 } = await api.createColdSnapshot({ ...options, config });
    const parent = join(home, "imports", RUN);
    const mode = () => statSync(parent).mode & 0o777;
    const original = mode();
    try {
      if (process.platform !== "win32") chmodSync(parent, 0o500);
      const before = mode();
      const inspected = await inspectColdRestore({ ...options, sha256 });
      assert.equal(inspected.manifest.runId, RUN);
      assert.equal(mode(), before);
      const seen: number[] = [];
      await api.restoreColdSnapshot({ ...options, sha256, restoreConfig: async () => { seen.push(mode()); } });
      assert.deepEqual(seen, [original]);
    } finally {
      if (process.platform !== "win32") chmodSync(parent, original);
    }
  });

  for (const [name, text] of [
    ["null", '{"engine":{"captureChunkingJev":{"apiKey":null}}}'],
    ["object", '{"engine":{"captureChunkingJev":{"apiKey":{"child":false}}}}'],
    ["repeated parent", repeated],
  ] as const) {
    it("rejects " + name + " before saving a new baseline", async () => {
      const api = await factory();
      const home = temp();
      const roots = fixture(home);
      await assert.rejects(api.createColdSnapshot({ home, runId: RUN, roots, config: Buffer.from(text) }),
        { message: "Import maintenance snapshot is unavailable" });
      for (const path of ["cold-snapshot", "cold-snapshot.pending"]) {
        assert.equal(existsSync(join(home, "imports", RUN, path)), false);
      }
    });

    it("rejects " + name + " before reusing or restoring any mutation root", async () => {
      const api = await factory();
      const home = temp();
      const agents = join(home, "agents");
      const roots = [...fixture(home), { id: "agents", path: agents, kind: "directory" as const }];
      await api.createColdSnapshot({ home, runId: RUN, roots, config });
      const sha256 = priorColdConfig(home, RUN, text);
      const cards = join(home, "state", "lancedb", "cards");
      writeFileSync(cards, "current");
      mkdirSync(agents);
      writeFileSync(join(agents, "current"), "keep");
      let calls = 0;
      const options = { home, runId: RUN, roots };
      await assert.rejects(api.restoreColdSnapshot({ ...options, sha256, restoreConfig: async () => { calls++; } }),
        { message: "Import maintenance snapshot is unavailable" });
      assert.equal(calls, 0);
      assert.equal(readFileSync(cards, "utf8"), "current");
      assert.equal(readFileSync(join(agents, "current"), "utf8"), "keep");
      await assert.rejects(api.createColdSnapshot({ ...options, expectedSha256: sha256, config }),
        { message: "Import maintenance snapshot is unavailable" });
    });
  }

  it("retains reference bytes through reuse and restores the original digest", async () => {
    const api = await factory();
    const home = temp();
    const bytes = Buffer.from(' { "engine": { "captureChunkingJev": { "apiKeyEnv":"ENV" } } }\n');
    const options = { home, runId: RUN, roots: fixture(home) };
    const { sha256 } = await api.createColdSnapshot({ ...options, config: bytes });
    const reused = await api.createColdSnapshot({ ...options, expectedSha256: sha256, config });
    assert.equal(reused.sha256, sha256);
    assert.deepEqual(readFileSync(join(home, "imports", RUN, "cold-snapshot", "config.json")), bytes);
    const seen: (string | null)[] = [];
    await api.restoreColdSnapshot({ ...options, sha256, restoreConfig: async id => { seen.push(id); } });
    assert.deepEqual(seen, [sha(bytes)]);
  });
});

describe("cold import maintenance snapshots", () => {
  it("restores added, modified and removed Engine files while retaining current audit, API and lock state", async () => {
    const api = await factory();
    const home = temp();
    const roots = fixture(home);
    const snapshot = await api.createColdSnapshot({ home, runId: RUN, roots, config });
    writeFileSync(join(home, "state", "lancedb", "cards"), "new imported cards");
    writeFileSync(join(home, "state", "lancedb", "new-fragment"), "new fragment");
    writeFileSync(join(home, "state", "api.db"), "API after");
    writeFileSync(join(home, "state", "audit", "events"), "audit after");
    writeFileSync(join(home, "state", "core.lock"), "same live lock");
    let restoredConfig: string | null | undefined;
    await api.restoreColdSnapshot({ home, runId: RUN, roots, sha256: snapshot.sha256,
      restoreConfig: async sha256 => { restoredConfig = sha256; } });
    assert.equal(readFileSync(join(home, "state", "lancedb", "cards"), "utf8"), "baseline cards");
    assert.equal(existsSync(join(home, "state", "lancedb", "new-fragment")), false);
    assert.equal(readFileSync(join(home, "state", "api.db"), "utf8"), "API after");
    assert.equal(readFileSync(join(home, "state", "audit", "events"), "utf8"), "audit after");
    assert.equal(readFileSync(join(home, "state", "core.lock"), "utf8"), "same live lock");
    const manifest = JSON.parse(readFileSync(join(home, "imports", RUN, "cold-snapshot", "manifest.json"), "utf8"));
    assert.equal(restoredConfig, manifest.config.sha256);
    assert.deepEqual(readFileSync(join(home, "imports", RUN, "cold-snapshot", "config.json")), config);
  });

  it("keeps the live tools lock through fingerprinting and restore while restoring sibling data", async () => {
    const api = await factory();
    const home = temp();
    const roots = fixture(home);
    const tools = join(home, "state", "tools");
    mkdirSync(tools);
    const lock = join(tools, "instance.lock");
    const sibling = join(tools, "settings");
    writeFileSync(lock, "first instance");
    writeFileSync(sibling, "before");
    const baseline = await api.fingerprintMutationRoots(roots);
    const snapshot = await api.createColdSnapshot({ home, runId: RUN, roots, config });
    assert.equal(existsSync(join(home, "imports", RUN, "cold-snapshot", "roots", "state", "tools", "instance.lock")), false);
    writeFileSync(lock, "live instance");
    assert.equal(await api.fingerprintMutationRoots(roots), baseline);
    writeFileSync(sibling, "changed");
    assert.notEqual(await api.fingerprintMutationRoots(roots), baseline);
    await api.restoreColdSnapshot({ home, runId: RUN, roots, sha256: snapshot.sha256, restoreConfig: async () => {} });
    assert.equal(readFileSync(lock, "utf8"), "live instance");
    assert.equal(readFileSync(sibling, "utf8"), "before");
  });

  it("restores a pre-tools baseline without removing a later live lock or retaining imported siblings", async () => {
    const api = await factory();
    const home = temp();
    const roots = fixture(home);
    const fingerprint = await api.fingerprintMutationRoots(roots);
    const snapshot = await api.createColdSnapshot({ home, runId: RUN, roots, config });
    const tools = join(home, "state", "tools");
    mkdirSync(tools);
    writeFileSync(join(tools, "instance.lock"), "active");
    assert.equal(await api.fingerprintMutationRoots(roots), fingerprint);
    writeFileSync(join(tools, "imported"), "remove");
    await api.restoreColdSnapshot({ home, runId: RUN, roots, sha256: snapshot.sha256, restoreConfig: async () => {} });
    assert.equal(readFileSync(join(tools, "instance.lock"), "utf8"), "active");
    assert.equal(existsSync(join(tools, "imported")), false);
  });

  it("refuses a file occupying the tools directory at snapshot time", async () => {
    const api = await factory();
    const home = temp();
    const roots = fixture(home);
    writeFileSync(join(home, "state", "tools"), "pre-existing file");
    await assert.rejects(api.createColdSnapshot({ home, runId: RUN, roots, config }));
    assert.equal(existsSync(join(home, "imports", RUN, "cold-snapshot")), false);
    assert.equal(readFileSync(join(home, "state", "tools"), "utf8"), "pre-existing file");
  });

  it("distinguishes a differently spelled tools directory from an alias on the current volume", async () => {
    const api = await factory();
    const home = temp();
    const roots = fixture(home);
    const distinct = join(home, "state", "Tools");
    mkdirSync(distinct);
    writeFileSync(join(distinct, "settings"), "ordinary file");
    const snapshot = api.createColdSnapshot({ home, runId: RUN, roots, config });
    if (existsSync(join(home, "state", "tools"))) {
      await assert.rejects(snapshot);
    } else {
      await snapshot;
      assert.equal(readFileSync(join(home, "imports", RUN, "cold-snapshot", "roots", "state", "Tools", "settings"), "utf8"),
        "ordinary file");
    }
  });

  it("refuses an older authenticated manifest that would restore over a live lock before changing any data", async () => {
    const api = await factory();
    const home = temp();
    const roots = fixture(home);
    const tools = join(home, "state", "tools");
    mkdirSync(tools);
    const lock = join(tools, "instance.lock");
    writeFileSync(lock, "old lock");
    await api.createColdSnapshot({ home, runId: RUN, roots, config });
    const base = join(home, "imports", RUN, "cold-snapshot");
    const manifestPath = join(base, "manifest.json");
    const manifest = JSON.parse(readFileSync(manifestPath, "utf8"));
    const hash = (bytes: string) => createHash("sha256").update(bytes).digest("hex");
    mkdirSync(join(base, "roots", "state", "tools"));
    writeFileSync(join(base, "roots", "state", "tools", "instance.lock"), "old lock");
    manifest.roots[0].entries.push({ path: "tools", kind: "directory" },
      { path: "tools/instance.lock", kind: "file", size: 8, sha256: hash("old lock") });
    manifest.bytes += 8;
    const legacy = JSON.stringify(manifest) + "\n";
    writeFileSync(manifestPath, legacy);
    writeFileSync(lock, "live lock");
    const sibling = join(tools, "new-data");
    writeFileSync(sibling, "current");
    await assert.rejects(api.restoreColdSnapshot({ home, runId: RUN, roots, sha256: hash(legacy),
      restoreConfig: async () => { assert.fail("legacy manifest must be refused before config restore"); } }));
    assert.equal(readFileSync(lock, "utf8"), "live lock");
    assert.equal(readFileSync(sibling, "utf8"), "current");
  });

  it("covers an explicit external store and restores absence for newly created mutation roots", async () => {
    const api = await factory();
    const home = temp();
    const external = temp();
    writeFileSync(join(external, "manifest"), "old external generation");
    const roots = [{ id: "store", path: external, kind: "directory" as const },
      { id: "agents", path: join(home, "agents"), kind: "directory" as const }];
    const snapshot = await api.createColdSnapshot({ home, runId: RUN, roots, config: null });
    writeFileSync(join(external, "manifest"), "imported generation");
    mkdirSync(join(home, "agents"));
    writeFileSync(join(home, "agents", "new-agent"), "imported persona");
    let absent = false;
    await api.restoreColdSnapshot({ home, runId: RUN, roots, sha256: snapshot.sha256,
      restoreConfig: async sha256 => { absent = sha256 === null; } });
    assert.equal(readFileSync(join(external, "manifest"), "utf8"), "old external generation");
    assert.equal(existsSync(join(home, "agents")), false);
    assert.equal(absent, true);
  });

  it("verifies every backup and mutation-root binding before removing or rewriting any target", async () => {
    const api = await factory();
    const home = temp();
    const roots = fixture(home);
    const snapshot = await api.createColdSnapshot({ home, runId: RUN, roots, config });
    writeFileSync(join(home, "state", "lancedb", "cards"), "later target");
    const backup = join(home, "imports", RUN, "cold-snapshot", "roots", "state", "lancedb", "cards");
    writeFileSync(backup, "tampered backup");
    let calls = 0;
    await assert.rejects(api.restoreColdSnapshot({ home, runId: RUN, roots, sha256: snapshot.sha256,
      restoreConfig: async () => { calls++; } }));
    assert.equal(readFileSync(join(home, "state", "lancedb", "cards"), "utf8"), "later target");
    assert.equal(calls, 0);
    await assert.rejects(api.restoreColdSnapshot({ home, runId: RUN,
      roots: [{ ...roots[0]!, path: temp() }], sha256: snapshot.sha256, restoreConfig: async () => {} }));
  });

  it("retries restoration after a host config failure and always reuses the original resume baseline", async () => {
    const api = await factory();
    const home = temp();
    const roots = fixture(home);
    const snapshot = await api.createColdSnapshot({ home, runId: RUN, roots, config });
    writeFileSync(join(home, "state", "lancedb", "cards"), "failed partial import");
    const reused = await api.createColdSnapshot({ home, runId: RUN, roots, config: Buffer.from("different config") });
    assert.equal(reused.sha256, snapshot.sha256);
    await assert.rejects(api.restoreColdSnapshot({ home, runId: RUN, roots, sha256: snapshot.sha256,
      restoreConfig: async () => { throw new Error("host unavailable"); } }));
    await api.restoreColdSnapshot({ home, runId: RUN, roots, sha256: snapshot.sha256, restoreConfig: async () => {} });
    assert.equal(readFileSync(join(home, "state", "lancedb", "cards"), "utf8"), "baseline cards");
  });

  it("fingerprints semantic target changes without treating preserved API and audit writes as user conflicts", async () => {
    const api = await factory();
    const home = temp();
    const roots = fixture(home);
    const before = await api.fingerprintMutationRoots(roots);
    writeFileSync(join(home, "state", "api.db"), "new login");
    assert.equal(await api.fingerprintMutationRoots(roots), before);
    writeFileSync(join(home, "state", "lancedb", "cards"), "new user memory");
    assert.notEqual(await api.fingerprintMutationRoots(roots), before);
  });

  it("keeps SQLite logical identity across a real WAL checkpoint on close and still detects new rows", async () => {
    const api = await factory();
    const home = temp();
    const roots = fixture(home);
    const file = join(home, "state", "history.sqlite");
    const db = new DatabaseSync(file);
    db.exec("PRAGMA journal_mode=WAL; CREATE TABLE memories(id INTEGER PRIMARY KEY, body TEXT);"
      + "INSERT INTO memories VALUES(1,'baseline memory')");
    const live = await api.fingerprintMutationRoots(roots);
    db.close();
    assert.equal(await api.fingerprintMutationRoots(roots), live,
      "closing SQLite must not look like user work between preflight and the cold worker");
    const changed = new DatabaseSync(file);
    changed.exec("INSERT INTO memories VALUES(2,'later user memory')");
    changed.close();
    assert.notEqual(await api.fingerprintMutationRoots(roots), live);
  });

  it("refuses linked target or backup segments and an exhausted space budget without altering live data", async () => {
    const api = await factory();
    const home = temp();
    const roots = fixture(home);
    const outside = temp();
    writeFileSync(join(outside, "untouched"), "outside");
    symlinkSync(outside, join(home, "state", "lancedb", "linked"), process.platform === "win32" ? "junction" : "dir");
    await assert.rejects(api.createColdSnapshot({ home, runId: RUN, roots, config }));
    rmSync(join(home, "state", "lancedb", "linked"));
    await assert.rejects(api.createColdSnapshot({ home, runId: RUN, roots, config, maxBytes: 1 }));
    assert.equal(readFileSync(join(home, "state", "lancedb", "cards"), "utf8"), "baseline cards");
    assert.equal(readFileSync(join(outside, "untouched"), "utf8"), "outside");
  });
});
