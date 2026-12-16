/** The live Core prepares immutable plans and tickets without stopping Core or exposing imported content. */
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { gzipSync } from "node:zlib";
import { join, posix, relative, sep } from "node:path";
import { chmodSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { defaults } from "@plur1bus/config-schema";
import { RpcError } from "@plur1bus/module-api";
import { ImportError, SOURCE_CATALOG, type SourceType } from "../../src/import/types.ts";
import { packTarBuffer } from "../../src/import/snapshot.ts";
import { validateResult } from "@plur1bus/rpc-schema";
import { startFakeSupervisor } from "../../../module-api/test/helpers/fake-supervisor.ts";
import { MAX_CONFIG_BYTES } from "../../src/config-load.ts";
import { priorColdConfig, useTempDirs } from "./helpers.ts";
import { createColdSnapshot } from "../../src/import/maintenance-snapshot.ts";
import { createSourceRegistry } from "../../src/import/source-registry.ts";
import { createImportSourceSecrets } from "../../src/import/source-secrets.ts";
import type { Principal } from "../../src/rbac/types.ts";
import { createImportRecords } from "../../src/import/maintenance-records.ts";
import { checkCurrentTarget } from "../../src/import/target-config.ts";
import { importOpenclaw } from "../../src/import/importers/openclaw.ts";
import { resolveImportOptions } from "../../src/import/plan-options.ts";
import { memoryAuditSink } from "../../src/rbac/audit.ts";
import { openMaintenanceJournal } from "../../src/import/maintenance-journal.ts";
import { fingerprintImportTarget } from "../../src/import/maintenance-worker.ts";
import { createLocalFs } from "@plur1bus/remote-fs";
import type { SourceRegistryOptions } from "../../src/import/source-registry.ts";

const temp = useTempDirs();
const OWNER: Principal = { kind: "person", role: "owner", userId: "owner" };
const ADMIN: Principal = { kind: "person", role: "admin", userId: "admin" };
const MARKER = "fixture-source-private-persona-and-api-token";

async function fixture(now: () => number = Date.now,
  ssh?: (root: string) => NonNullable<SourceRegistryOptions["ssh"]>) {
  const module = await import("../../src/import/service.ts").catch(() => undefined);
  assert.equal(typeof module?.createImportService, "function", "the actual Core needs import planning handlers");
  const home = temp();
  const source = temp();
  const cfg = defaults();
  writeFileSync(join(home, "config.json"), JSON.stringify(cfg));
  mkdirSync(join(home, "state"));
  mkdirSync(join(source, "workspace"));
  writeFileSync(join(source, "openclaw.json"), JSON.stringify({ meta: { lastTouchedVersion: "2026.9.5" },
    agents: { defaults: { workspace: "./workspace" } } }));
  writeFileSync(join(source, "workspace", "SOUL.md"), MARKER);
  writeFileSync(join(source, ".env"), `OPENAI_API_KEY=${MARKER}\n`);
  const sources = createSourceRegistry({ home, now, ...(ssh ? { ssh: ssh(source) } : {}) });
  const sourceSecrets = createImportSourceSecrets();
  const changes: { dryRun: boolean }[] = [];
  const audit = memoryAuditSink();
  const secrets = { status: async () => ({ backend: "file" as const, degraded: true, keyring: { available: false },
    file: { enabled: true, available: true }, count: 0, activeLeases: 0, secrets: [] }) };
  let revision = "rev";
  const service = module!.createImportService({ home, sources, sourceSecrets, now,
    audit,
    config: { get: async () => ({ config: cfg, revision }), set: async params => {
      changes.push(params);
      return { revision: "rev" };
    } },
    target: async () => ({ roots: [{ id: "state", path: join(home, "state"), kind: "directory" as const,
      preserve: ["core.lock"] }], coldBytes: 4096, availableBytes: 1024 ** 3, writable: true,
    foreignLock: false, completeCoverage: true, exclusiveWriter: true }),
    store: async () => ({ supported: true }), model: async () => ({ present: true, licenceAccepted: true }),
    secrets,
  });
  return { home, source, changes, service, sourceSecrets, sources, secrets, audit, cfg, setRevision: (value: string) => { revision = value; } };
}

const invalidTarget = String.raw`{"schemaVersion":1,"engine":{"captureChunkingJev":{"apiKey":null}},"eng\u0069ne":{}}`;
const targetRefusal = { code: "E_CONFIG_INVALID", reason: "config-invalid" };
const names = (dir: string) => existsSync(dir) ? readdirSync(dir).sort() : [];

function publishUpload(home: string, family: SourceType) {
  const hash = (bytes: Buffer) => createHash("sha256").update(bytes).digest("hex");
  const entries = family === "hermes"
    ? [{ path: "config.yaml", content: Buffer.from("_config_version: 45\n") },
       { path: "SOUL.md", content: Buffer.from("Personal notebook") }]
    : [{ path: family + ".json", content: Buffer.from(JSON.stringify({ meta: { lastTouchedVersion: "2026.9.5" },
         agents: { list: [{ id: "sample", workspace: "./workspace" }] } })) },
       { path: "workspace/SOUL.md", content: Buffer.from("Personal notebook") }];
  const manifest = { version: 1, source: family, sourceRoot: "/fixture", origin: "native", flavour: "posix",
    timestamp: "2026-10-28T12:00:00Z", sqlite: {}, envKeys: {},
    files: entries.map(({ path, content }) => ({ path, sha256: hash(content), size: content.length })) };
  const data = gzipSync(packTarBuffer([{ path: "snapshot.json", content: JSON.stringify(manifest) }, ...entries]));
  const snapshotId = randomBytes(32).toString("base64url");
  const dir = join(home, "run", "import-snapshots");
  mkdirSync(dir, { recursive: true, mode: 0o700 });
  const path = join(dir, snapshotId);
  const receipt = JSON.stringify({ version: 1, userId: OWNER.userId, expiresAt: Date.now() + 600_000,
    sha256: hash(data), size: data.length });
  writeFileSync(path, data, { mode: 0o600 });
  writeFileSync(path + ".json", receipt, { mode: 0o600 });
  return { input: { kind: "snapshot" as const, family, snapshotId }, path, data, receipt };
}

describe("current import target", () => {
  it("checks only the live Supervisor field refusal for an unreadable target", async () => {
    const home = temp();
    const file = join(home, "config.json");
    const field = "/engine/captureChunkingJev/apiKey";
    let errors: unknown = [field];
    let calls = 0;
    const supervisor = await startFakeSupervisor({ home, config: { ...defaults() },
      daemonStatus: () => { calls++; return { config: { rejected: { errors } } }; },
    });
    try {
      await checkCurrentTarget(home);
      writeFileSync(file, "{not json");
      await checkCurrentTarget(home);
      assert.equal(calls, 0);
      rmSync(file);
      mkdirSync(file);
      await assert.rejects(checkCurrentTarget(home), { ...targetRefusal, message: field });
      assert.equal(calls, 1);
      for (errors of [null, field, [], [field, MARKER], [field + "Env"], { 0: field, length: 1 }]) {
        await checkCurrentTarget(home);
      }
      assert.equal(calls, 7);
      assert.equal(supervisor.sets.length + supervisor.watches.length, 0);
    } finally { await supervisor.close(); }
  });

  it("does not claim the upload if a Supervisor status check is cancelled", async () => {
    const f = await fixture();
    const controller = new AbortController();
    let calls = 0;
    const supervisor = await startFakeSupervisor({ home: f.home, config: { ...f.cfg },
      daemonStatus: () => { calls++; controller.abort(); return { config: { rejected: null } }; },
    });
    try {
      const { input, path, data, receipt } = publishUpload(f.home, "hermes");
      writeFileSync(join(f.home, "config.json"), invalidTarget.padEnd(MAX_CONFIG_BYTES + 1));
      await assert.rejects(f.service.detect(input, OWNER, controller.signal), { name: "AbortError" });
      assert.equal(calls, 1);
      assert.deepEqual(readFileSync(path), data);
      assert.equal(readFileSync(path + ".json", "utf8"), receipt);
      assert.deepEqual(names(join(f.home, "imports", "sources")), []);
    } finally { f.service.close(); await supervisor.close(); }
  });

  for (const { id: family } of SOURCE_CATALOG) {
    it(`honours a known Supervisor refusal beyond the Core read limit (${family})`, async () => {
      const f = await fixture();
      const field = "/engine/captureChunkingJev/apiKey";
      let checks = 0;
      const supervisor = await startFakeSupervisor({ home: f.home, config: { ...f.cfg },
        daemonStatus: () => { checks++; return { config: { rejected: { errors: [field] } } }; },
      });
      try {
        const config = join(f.home, "config.json");
        const bindings = join(f.home, "imports", "sources");
        const { input, path, data, receipt } = publishUpload(f.home, family);
        const detect = () => f.service.detect(input, OWNER);
        const refusal = { ...targetRefusal, message: field };
        assert.equal(MAX_CONFIG_BYTES, 8 * 1024 * 1024);
        writeFileSync(config, invalidTarget.padEnd(MAX_CONFIG_BYTES));
        await assert.rejects(detect(), refusal);
        assert.equal(checks, 0);
        writeFileSync(config, invalidTarget.padEnd(MAX_CONFIG_BYTES + 1));
        await assert.rejects(f.service.detect(input, null), { code: "E_DENIED" });
        assert.equal(checks, 0);
        await assert.rejects(detect(), refusal);
        assert.equal(checks, 1);
        assert.deepEqual(names(bindings), []);
        assert.deepEqual(readFileSync(path), data);
        assert.equal(readFileSync(path + ".json", "utf8"), receipt);
        assert.equal(existsSync(join(f.home, "import", input.snapshotId)), false);
        writeFileSync(config, JSON.stringify(f.cfg));
        const detected = await detect();
        assert.equal(detected.sourceType, family);
        assert.equal(checks, 1);
        assert.equal(names(bindings).length, 1);
        await assert.rejects(detect(), { reason: "snapshot-unavailable" });
        const { planId } = await f.service.plan({ sourceId: detected.sourceId }, OWNER);
        writeFileSync(config, invalidTarget.padEnd(MAX_CONFIG_BYTES + 1));
        const result = await f.service.preflight({ planId }, OWNER);
        assert.deepEqual(result.issues, [targetRefusal]);
        assert.equal(Object.hasOwn(result, "preflightId"), false);
        assert.equal(checks, 3);
        assert.equal(supervisor.sets.length, 0);
      } finally { f.service.close(); await supervisor.close(); }
    });

    it(`preserves an unclaimed upload when the target is refused (${family})`, async () => {
      const f = await fixture();
      try {
        const { input, path, data, receipt } = publishUpload(f.home, family);
        const detect = () => f.service.detect(input, OWNER);
        const configPath = join(f.home, "config.json");
        const bindings = join(f.home, "imports", "sources");
        const before = names(bindings);
        for (const raw of [invalidTarget, '{"engine":{"captureChunkingJev":{"apiKey":null}}}']) {
          writeFileSync(configPath, raw);
          await assert.rejects(detect(), targetRefusal);
          assert.deepEqual(names(bindings), before);
          assert.deepEqual(readFileSync(path), data);
          assert.equal(readFileSync(path + ".json", "utf8"), receipt);
          assert.equal(existsSync(join(f.home, "import", input.snapshotId)), false);
        }
        writeFileSync(configPath, JSON.stringify(f.cfg));
        assert.equal((await detect()).sourceType, family);
        assert.equal(names(bindings).length, before.length + 1);
        await assert.rejects(detect(), { reason: "snapshot-unavailable" });
        assert.equal(names(bindings).length, before.length + 1);
      } finally { f.service.close(); }
    });

    it(`reports the edited target before inspecting an unchanged source (${family})`, async () => {
      const f = await fixture();
      try {
        const detected = await f.service.detect(publishUpload(f.home, family).input, OWNER);
        const { planId } = await f.service.plan({ sourceId: detected.sourceId }, OWNER);
        const valid = await f.service.preflight({ planId }, OWNER);
        assert.equal(valid.ok, true, JSON.stringify(valid.issues));
        const get = f.sources.get;
        let calls = 0;
        f.sources.get = (...args) => { calls++; return get(...args); };
        for (const text of [invalidTarget, '{"engine":{"captureChunkingJev":{"apiKey":{}}}}']) {
          writeFileSync(join(f.home, "config.json"), text);
          const result = await f.service.preflight({ planId }, OWNER);
          assert.equal(validateResult("admin.import.preflight", result).ok, true);
          assert.equal(result.ok, false);
          assert.deepEqual(result.issues, [targetRefusal]);
          assert.equal(result.requiredBytes, valid.requiredBytes);
          assert.equal(result.estimatedDowntimeMs, valid.estimatedDowntimeMs);
          assert.equal(Object.hasOwn(result, "preflightId"), false);
          assert.equal(calls, 0);
        }
        writeFileSync(join(f.home, "config.json"), JSON.stringify(f.cfg));
        assert.equal((await f.service.preflight({ planId }, OWNER)).ok, true);
        assert.ok(calls > 0);
      } finally { f.service.close(); }
    });

    it(`reports a target edit during secret status without a ticket (${family})`, async () => {
      const f = await fixture();
      try {
        const configPath = join(f.home, "config.json");
        f.cfg.engine.captureChunkingJev = { apiKeyEnv: "CAPTURE_REFERENCE" };
        const good = JSON.stringify(f.cfg);
        writeFileSync(configPath, good);
        // Only a live source can supply secrets. Uploaded snapshots omit them.
        const source = family === "hermes" ? temp() : f.source;
        if (family === "hermes") {
          writeFileSync(join(source, "config.yaml"), "_config_version: 45\n");
          writeFileSync(join(source, "SOUL.md"), "Personal notebook");
        }
        const { sourceId } = await f.service.detect({ kind: "path", family, path: source }, OWNER);
        const { planId } = await f.service.plan({ sourceId, options: { migrateSecrets: true } }, OWNER);
        const path = join(f.home, "imports", "sources", sourceId + ".json");
        const original = readFileSync(path);
        const status = f.secrets.status;
        const collect = f.sources.collectSecrets;
        let calls = 0;
        f.sources.collectSecrets = (...args) => { calls++; return collect(...args); };
        for (const raw of [invalidTarget, '{"engine":{"captureChunkingJev":{"apiKey":null}}}']) {
          writeFileSync(configPath, good);
          calls = 0;
          f.secrets.status = async () => { writeFileSync(configPath, raw); return status(); };
          const result = await f.service.preflight({ planId }, OWNER);
          assert.equal(calls, 1);
          assert.equal(validateResult("admin.import.preflight", result).ok, true);
          assert.equal(result.ok, false);
          assert.deepEqual(result.issues, [targetRefusal]);
          assert.equal(Object.hasOwn(result, "preflightId"), false);
          assert.deepEqual(names(join(f.home, "imports", "preflight")), []);
          assert.deepEqual(readFileSync(path), original);
          assert.equal(readFileSync(configPath, "utf8"), raw);
          assert.ok(f.changes.every(change => change.dryRun));
        }
        f.secrets.status = status;
        writeFileSync(configPath, good);
        const corrected = await f.service.preflight({ planId }, OWNER);
        assert.ok(corrected.ok && corrected.preflightId, JSON.stringify(corrected.issues));
        const upload = await f.service.detect(publishUpload(f.home, family).input, OWNER);
        const plan = await f.service.plan({ sourceId: upload.sourceId, options: { migrateSecrets: true } }, OWNER);
        const omitted = await f.service.preflight({ planId: plan.planId }, OWNER);
        assert.deepEqual(omitted.issues, [{ code: "E_NOT_AVAILABLE", reason: "secret-store-unavailable" }]);
        assert.equal(Object.hasOwn(omitted, "preflightId"), false);
      } finally { f.service.close(); }
    });

    it(`keeps source directories read-only on rejected preflight (${family})`, async () => {
      const f = await fixture();
      const imports = join(f.home, "imports");
      const sources = join(imports, "sources");
      try {
        const { sourceId } = await f.service.detect(publishUpload(f.home, family).input, OWNER);
        const { planId } = await f.service.plan({ sourceId }, OWNER);
        const get = f.sources.get;
        f.sources.get = (...args) => {
          writeFileSync(join(f.home, "config.json"), invalidTarget);
          return get(...args);
        };
        const dirs = process.platform === "win32" ? [] : [imports, sources];
        try {
          for (const dir of dirs) chmodSync(dir, 0o500);
          const result = await f.service.preflight({ planId }, OWNER);
          assert.deepEqual(result.issues, [targetRefusal]);
          assert.equal(Object.hasOwn(result, "preflightId"), false);
          for (const dir of dirs) assert.equal(statSync(dir).mode & 0o777, 0o500);
        } finally { for (const dir of dirs) chmodSync(dir, 0o700); }
        f.sources.get = get;
        writeFileSync(join(f.home, "config.json"), JSON.stringify(f.cfg));
        rmSync(sources, { recursive: true });
        const missing = await f.service.preflight({ planId }, OWNER);
        assert.deepEqual(missing.issues.map(issue => issue.reason), ["source-unreadable", "source-parse-failed"]);
        assert.equal(Object.hasOwn(missing, "preflightId"), false);
        assert.equal(existsSync(sources), false);
        assert.deepEqual(names(join(imports, "preflight")), []);
      } finally { f.service.close(); }
    });
  }

  it("leaves no source record if the target changes while sealing the copy", async () => {
    const f = await fixture();
    try {
      const copies = join(f.home, "import");
      let changed = false;
      const registry = createSourceRegistry({ home: f.home, now: () => {
        if (!changed && names(copies).length > 0) {
          changed = true;
          writeFileSync(join(f.home, "config.json"), invalidTarget);
        }
        return Date.now();
      } });
      await assert.rejects(registry.detect({ kind: "path", family: "openclaw", path: f.source }, OWNER), targetRefusal);
      assert.equal(changed, true);
      assert.deepEqual(names(join(f.home, "imports", "sources")), []);
      assert.deepEqual(names(copies), []);
    } finally { f.service.close(); }
  });

  it("keeps the original source when the target changes during a mapped copy", async () => {
    const f = await fixture();
    const external = temp();
    writeFileSync(join(external, "SOUL.md"), "additional notes");
    try {
      const detected = await f.service.detect({ kind: "path", family: "openclaw", path: f.source }, OWNER);
      const copies = join(f.home, "import");
      const bindings = join(f.home, "imports", "sources");
      const prior = { copies: names(copies), bindings: names(bindings) };
      let changed = false;
      const registry = createSourceRegistry({ home: f.home, now: () => {
        if (!changed && names(copies).length > prior.copies.length) {
          changed = true;
          writeFileSync(join(f.home, "config.json"), invalidTarget);
        }
        return Date.now();
      } });
      await assert.rejects(registry.map(detected.sourceId, [{ from: "/additional", to: external }], OWNER), targetRefusal);
      assert.equal(changed, true);
      assert.deepEqual({ copies: names(copies), bindings: names(bindings) }, prior);
      writeFileSync(join(f.home, "config.json"), JSON.stringify(f.cfg));
      assert.equal((await registry.get(detected.sourceId, OWNER)).record.sourceSha256, detected.sourceSha256);
    } finally { f.service.close(); }
  });

  it("checks the serialized byte limit before making a source record visible", async () => {
    const f = await fixture();
    try {
      const input = { kind: "path" as const, family: "openclaw" as const, path: f.source };
      const bindings = join(f.home, "imports", "sources");
      await assert.rejects(f.sources.detect(input, { ...OWNER, userId: "ü".repeat(32 * 1024) }));
      assert.deepEqual(names(bindings), []);
      assert.deepEqual(names(join(f.home, "import")), []);
      const accepted = await f.sources.detect(input, OWNER);
      assert.deepEqual(names(bindings), [accepted.sourceId + ".json"]);
    } finally { f.service.close(); }
  });

  it("issues no ticket when the target changes during the last optional preflight stage", async () => {
    const f = await fixture();
    try {
      const { sourceId } = await f.service.detect({ kind: "path", family: "openclaw", path: f.source }, OWNER);
      const { planId } = await f.service.plan({ sourceId, options: { migrateSecrets: true } }, OWNER);
      const collect = f.sources.collectSecrets;
      let completed = false;
      f.sources.collectSecrets = async (...args) => {
        const values = await collect(...args);
        writeFileSync(join(f.home, "config.json"), invalidTarget);
        completed = true;
        return values;
      };
      const result = await f.service.preflight({ planId }, OWNER);
      assert.equal(completed, true);
      assert.equal(result.ok, false);
      assert.deepEqual(result.issues, [targetRefusal]);
      assert.deepEqual(names(join(f.home, "imports", "preflight")), []);
      assert.equal(Object.hasOwn(result, "preflightId"), false);
    } finally { f.service.close(); }
  });
});

describe("live Core import service", () => {
  it("persists an Owner-bound plan and source-secret ticket with no target mutation or public values", async () => {
    const f = await fixture();
    try {
      const detected = await f.service.detect({ kind: "path", family: "openclaw", path: f.source }, OWNER);
      const plan = await f.service.plan({ sourceId: detected.sourceId, options: { migrateSecrets: true } }, OWNER);
      assert.equal(validateResult("admin.import.plan", plan).ok, true);
      const preflight = await f.service.preflight({ planId: plan.planId }, OWNER);
      assert.equal(preflight.ok, true, JSON.stringify(preflight.issues));
      assert.equal(validateResult("admin.import.preflight", preflight).ok, true);
      assert.ok(f.changes.every(change => change.dryRun));
      assert.equal(existsSync(join(f.home, "agents")), false);
      assert.ok(!JSON.stringify({ detected, plan, preflight }).includes(MARKER));
      rmSync(join(f.home, "imports", "preflight", preflight.preflightId! + ".json"));
      const binding = await f.service.binding(plan.planId, preflight.preflightId!);
      assert.equal(binding?.ownerId, OWNER.userId);
      const lease = f.sourceSecrets.take(binding!);
      assert.equal([...lease.entries()][0]![1].toString(), MARKER);
      lease.release();
      await assert.rejects(f.service.plan({ sourceId: detected.sourceId }, ADMIN));
    } finally { f.service.close(); }
  });

  it("denies remote Admin free paths, agent principals, and secret migration before opening a source", async () => {
    const f = await fixture();
    try {
      await assert.rejects(f.service.detect({ kind: "path", family: "openclaw", path: f.source }, ADMIN));
      await assert.rejects(f.service.detect({ kind: "path", family: "openclaw", path: f.source },
        { ...OWNER, kind: "agent" }));
      const source = await f.service.detect({ kind: "path", family: "openclaw", path: f.source }, ADMIN, undefined, true);
      await assert.rejects(f.service.plan({ sourceId: source.sourceId, options: { migrateSecrets: true } }, ADMIN));
      assert.equal(existsSync(join(f.home, "imports", "plans")), false);
    } finally { f.service.close(); }
  });

  it("imports actual skills live, disabled by default, and returns only bounded metadata", async () => {
    const f = await fixture();
    try {
      mkdirSync(join(f.source, "workspace", "skills", "useful"), { recursive: true });
      writeFileSync(join(f.source, "workspace", "skills", "useful", "SKILL.md"), "---\nname: useful\ndescription: useful\n---\n" + MARKER);
      const source = await f.service.detect({ kind: "path", family: "openclaw", path: f.source }, OWNER);
      const preview = await f.service.skills({ sourceId: source.sourceId }, OWNER);
      assert.equal(preview.mode, "dry-run");
      assert.equal(existsSync(join(f.home, "skills")), false);
      const applied = await f.service.skills({ sourceId: source.sourceId, apply: true }, OWNER);
      assert.equal(validateResult("admin.import.skills", applied).ok, true);
      assert.equal(applied.counts.imported, 1);
      assert.equal(applied.skills[0]?.enabled, false);
      assert.match(applied.runId, /^[a-f0-9-]{36}$/);
      assert.ok(readFileSync(join(f.home, "skills", "useful", "SKILL.md"), "utf8").includes(MARKER));
      assert.ok(!JSON.stringify(applied).includes(MARKER));
      assert.equal(f.changes.length, 0);
    } finally { f.service.close(); }
  });

  it("offers every known family candidate and permits a remote Admin only the exact discovered descriptor", async () => {
    const f = await fixture();
    try {
      mkdirSync(join(f.source, ".hermes"));
      writeFileSync(join(f.source, ".hermes", "config.yaml"), "_config_version: 45\n");
      const discovery = await f.service.discover({ kind: "path", family: "openclaw", path: f.source }, ADMIN,
        undefined, true);
      assert.equal(discovery.discovery, true);
      assert.equal(discovery.candidates.length, 2);
      assert.deepEqual(validateResult("admin.import.detect", discovery), { ok: true });
      const approved = discovery.candidates.find(candidate => candidate.source.family === "openclaw")!;
      const selected = await f.service.detect(approved.source, ADMIN);
      assert.equal(selected.sourceType, "openclaw");
      await assert.rejects(f.service.detect({ ...approved.source, path: temp() } as never, ADMIN));
      await assert.rejects(f.service.detect(approved.source, { ...ADMIN, userId: "another-admin" }));
    } finally { f.service.close(); }
  });

  it("allows remote Admin SSH discovery only at configured roots and reading only exact discovered choices", async () => {
    let opened = 0;
    const f = await fixture(Date.now, root => ({
      listConnections: async () => ({ connections: [{ id: "host", roots: ["/configured"] }] }),
      open: async (_id, authority) => {
        assert.equal(authority, "/configured"); opened++;
        const fs = await createLocalFs({ root });
        const canonical = await fs.realpath(".");
        const local = (path: string) => join(canonical, ...posix.relative("/configured", path).split("/"));
        return { close: async () => {}, fs: {
          stat: path => fs.stat(local(path)), lstat: path => fs.lstat(local(path)),
          readdir: path => fs.readdir(local(path)), readFile: (path, max) => fs.readFile(local(path), max),
          realpath: async path => posix.join("/configured", relative(canonical, await fs.realpath(local(path))).split(sep).join("/")),
          readlink: path => fs.readlink(local(path)),
        } };
      },
    }));
    const hidden = join(f.source, "unrelated", "deep");
    mkdirSync(join(hidden, "workspace"), { recursive: true });
    writeFileSync(join(hidden, "openclaw.json"), JSON.stringify({ meta: { lastTouchedVersion: "2026.9.5" },
      agents: { defaults: { workspace: "./workspace" } } }));
    const choice = { kind: "ssh" as const, family: "openclaw", connectionId: "host", path: "/configured/unrelated/deep" };
    try {
      await assert.rejects(f.service.detect(choice, ADMIN));
      await assert.rejects(f.service.discover(choice, ADMIN));
      assert.equal(opened, 0, "arbitrary nested paths are rejected before any SSH opening");
      const discovery = await f.service.discover({ ...choice, path: "/configured" }, ADMIN);
      assert.equal(opened, 1);
      assert.equal(discovery.candidates.length, 1, "bounded discovery never scans the unrelated nested source");
      await f.service.detect(discovery.candidates[0]!.source, ADMIN);
      assert.equal(opened, 2);
      await assert.rejects(f.service.detect(discovery.candidates[0]!.source, { ...ADMIN, userId: "another-admin" }));
      assert.equal(opened, 2);
      await f.service.detect(choice, OWNER);
      await f.service.detect(choice, ADMIN, undefined, true);
      assert.equal(opened, 4, "Owner and trusted local Admin additional paths retain their authorized behavior");
    } finally { f.service.close(); }
  });

  it("seals explicitly authorized external maps before planning and imports their frozen bytes without reopening them", async () => {
    const f = await fixture();
    const external = temp();
    writeFileSync(join(external, "SOUL.md"), "selected external persona");
    writeFileSync(join(external, ".env"), `OPENAI_API_KEY=${MARKER}\n`);
    writeFileSync(join(f.source, "openclaw.json"), JSON.stringify({ meta: { lastTouchedVersion: "2026.9.5" },
      agents: { list: [{ id: "mapped", workspace: "/foreign/workspace" }] } }));
    try {
      const detected = await f.service.detect({ kind: "path", family: "openclaw", path: f.source }, OWNER);
      const planned = await f.service.plan({ sourceId: detected.sourceId,
        options: { maps: [{ from: "/foreign/workspace", to: external }] } }, OWNER);
      assert.notEqual(planned.sourceSha256, detected.sourceSha256);
      const { record } = await createImportRecords(f.home).readPlan(planned.planId, OWNER.userId, planned.planSha256);
      const captured = await f.sources.get(record.sourceId, OWNER);
      assert.ok(!JSON.stringify(captured.metadata).includes(MARKER));
      assert.ok(captured.metadata.omittedCredentials?.some(path => path.endsWith("/.env")));
      writeFileSync(join(external, "SOUL.md"), "changed after plan; must never enter target");
      const report = await importOpenclaw({ home: f.home, source: captured.root, reader: captured.reader, apply: true,
        ...resolveImportOptions(captured, record.options) });
      assert.equal(report.errors.length, 0);
      assert.equal(readFileSync(join(f.home, "agents", "mapped", "workspace", "SOUL.md"), "utf8"), "selected external persona");
    } finally { f.service.close(); }
  });

  it("allows a remote Admin only an owner-bound discovered store mapping and seals its exact bytes", async () => {
    const f = await fixture();
    const store = join(f.source, ".plur1bus", "state", "lancedb");
    mkdirSync(store, { recursive: true });
    writeFileSync(join(store, "SOUL.md"), "discovered store fixture");
    writeFileSync(join(f.source, "openclaw.json"), JSON.stringify({ meta: { lastTouchedVersion: "2026.9.5" },
      agents: { list: [{ id: "mapped", workspace: "/foreign/workspace" }] } }));
    try {
      const discovery = await f.service.discover({ kind: "path", family: "openclaw", path: f.source }, ADMIN, undefined, true);
      const detected = await f.service.detect(discovery.candidates[0]!.source, ADMIN);
      const to = `store:${discovery.stores![0]!.id}`;
      const planned = await f.service.plan({ sourceId: detected.sourceId,
        options: { maps: [{ from: "/foreign/workspace", to }] } }, ADMIN);
      const { record } = await createImportRecords(f.home).readPlan(planned.planId, ADMIN.userId, planned.planSha256);
      assert.ok(record.options.maps?.every(mapping => mapping.to.startsWith(join(f.home, "import"))));
      assert.ok(!JSON.stringify(record.options).includes("store:"));
      await assert.rejects(f.service.plan({ sourceId: detected.sourceId,
        options: { maps: [{ from: "/foreign/workspace", to: store }] } }, ADMIN));
    } finally { f.service.close(); }
  });

  it("reopens an expired source only through its immutable owner-bound plan for a fresh resume preflight", async () => {
    let now = Date.now();
    const f = await fixture(() => now);
    try {
      const detected = await f.service.detect({ kind: "path", family: "openclaw", path: f.source }, OWNER);
      const planned = await f.service.plan({ sourceId: detected.sourceId }, OWNER);
      const file = join(f.home, "imports", "sources", detected.sourceId + ".json");
      const saved = JSON.parse(readFileSync(file, "utf8"));
      writeFileSync(file, JSON.stringify({ ...saved, expiresAt: new Date(now + 60_000).toISOString() }));
      now += 60 * 60 * 1000;
      await assert.rejects(f.sources.get(detected.sourceId, OWNER));
      const preflight = await f.service.preflight({ planId: planned.planId }, OWNER);
      assert.equal(preflight.ok, true, JSON.stringify(preflight.issues));
      await assert.rejects(f.service.plan({ sourceId: detected.sourceId }, OWNER));
      await assert.rejects(f.service.preflight({ planId: planned.planId }, ADMIN));
    } finally { f.service.close(); }
  });

  it("refuses a rollback ticket for a historical inline setting before maintenance", async () => {
    const f = await fixture();
    try {
      const detected = await f.service.detect({ kind: "path", family: "openclaw", path: f.source }, OWNER);
      const plan = await f.service.plan({ sourceId: detected.sourceId }, OWNER);
      const { record } = await createImportRecords(f.home).readPlan(plan.planId, OWNER.userId);
      const runId = plan.runId;
      const journal = openMaintenanceJournal(f.home, runId);
      journal.advance("snapshotting");
      await createColdSnapshot({ home: f.home, runId, roots: record.roots, config: Buffer.from("{}") });
      const snapshotSha256 = priorColdConfig(f.home, runId, '{"engine":{"captureChunkingJev":{"apiKey":null}}}');
      journal.advance("snapshot-complete", { snapshotSha256 });
      journal.advance("applying");
      journal.advance("committed", { targetSha256: await fingerprintImportTarget(f.home, record.roots) });
      const parents = [join(f.home, "imports"), join(f.home, "imports", runId)];
      const modes = () => parents.map(path => statSync(path).mode & 0o777);
      const original = modes();
      try {
        if (process.platform !== "win32") for (const path of parents) chmodSync(path, 0o500);
        const before = modes();
        const result = await f.service.preflight({ planId: plan.planId, operation: "rollback" }, OWNER);
        assert.equal(result.ok, false);
        assert.equal(Object.hasOwn(result, "preflightId"), false);
        assert.deepEqual(result.issues, [{ code: "E_CONFIG_INVALID", reason: "config-invalid" }]);
        assert.equal(journal.read().phase, "committed");
        assert.deepEqual(modes(), before, "preflight leaves read-only import directories untouched");
      } finally {
        if (process.platform !== "win32") parents.forEach((path, i) => chmodSync(path, original[i]!));
      }
    } finally { f.service.close(); }
  });

  it("admits fresh rollback after the import changed configuration and still refuses later target changes", async () => {
    const f = await fixture();
    try {
      const detected = await f.service.detect({ kind: "path", family: "openclaw", path: f.source }, OWNER);
      const planned = await f.service.plan({ sourceId: detected.sourceId }, OWNER);
      const { record } = await createImportRecords(f.home).readPlan(planned.planId, OWNER.userId);
      const old = readFileSync(join(f.home, "config.json"));
      const snapshot = await createColdSnapshot({ home: f.home, runId: planned.runId, roots: record.roots, config: old });
      f.cfg.agents.main = {};
      writeFileSync(join(f.home, "config.json"), JSON.stringify(f.cfg));
      f.setRevision("after-import");
      const journal = openMaintenanceJournal(f.home, planned.runId);
      journal.advance("snapshotting"); journal.advance("snapshot-complete", { snapshotSha256: snapshot.sha256 });
      journal.advance("applying");
      journal.advance("committed", { targetSha256: await fingerprintImportTarget(f.home, record.roots) });
      assert.equal((await f.service.preflight({ planId: planned.planId }, OWNER)).ok, false, "apply still checks original config revision");
      const rollback = await f.service.preflight({ planId: planned.planId, operation: "rollback" }, OWNER);
      assert.equal(rollback.ok, true, JSON.stringify(rollback.issues));
      writeFileSync(join(f.home, "state", "later-user-change"), "retain this later work");
      const changed = await f.service.preflight({ planId: planned.planId, operation: "rollback" }, OWNER);
      assert.equal(changed.ok, false);
      assert.ok(changed.issues.some(issue => issue.reason === "target-changed"));
    } finally { f.service.close(); }
  });

  it("returns a registered RPC error for native and importer-only plan failures", async () => {
    const f = await fixture();
    const { buildImportMethods } = await import("../../src/import/service.ts");
    const ctx = { requestId: "r", connectionId: "c", signal: new AbortController().signal };
    try {
      for (const [cause, expectedCode, expectedReason] of [
        [Object.assign(new Error(MARKER), { code: "EBUSY" }), "E_INTERNAL", "import-unavailable"],
        [new ImportError("E_IMPORT_FAILED", "cold-snapshot-unavailable", MARKER), "E_INTERNAL", "cold-snapshot-unavailable"],
        [new ImportError("E_CONFLICT", "source-changed", MARKER), "E_CONFLICT", "source-changed"],
      ] as const) {
        const methods = buildImportMethods({ ...f.service, plan: async () => { throw cause; } }, () => OWNER);
        await assert.rejects(methods["admin.import.plan"]!({}, ctx), (error: unknown) => {
          assert.ok(error instanceof RpcError);
          assert.deepEqual(error.toJSON().data, { error: expectedCode, reason: expectedReason });
          assert.ok(!JSON.stringify(error.toJSON()).includes(MARKER));
          return true;
        });
      }
    } finally { f.service.close(); }
  });

  it("audits live import admission, plan IDs, preflight and denied authority without source paths or content", async () => {
    const f = await fixture();
    const { buildImportMethods } = await import("../../src/import/service.ts");
    let who: Principal = OWNER;
    const methods = buildImportMethods(f.service, () => who);
    const context = { requestId: "r", connectionId: "c", signal: new AbortController().signal };
    try {
      const detected = await methods["admin.import.detect"]!({ source: {
        kind: "path", family: "openclaw", path: f.source,
      } }, context) as { sourceId: string };
      const plan = await methods["admin.import.plan"]!({ sourceId: detected.sourceId }, context) as { planId: string; runId: string };
      await methods["admin.import.preflight"]!({ planId: plan.planId }, context);
      who = { ...OWNER, kind: "agent" };
      await assert.rejects(methods["admin.import.detect"]!({ source: { kind: "path", family: "openclaw", path: f.source } }, context));
      const events = JSON.stringify(f.audit.events);
      assert.ok(events.includes("import.detect") && events.includes("import.plan") && events.includes("import.preflight"));
      assert.ok(events.includes(plan.runId) && events.includes("denied"));
      assert.ok(!events.includes(MARKER) && !events.includes(f.source));
    } finally { f.service.close(); }
  });
});
