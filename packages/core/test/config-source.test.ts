import { after, describe, it } from "node:test";
import assert from "node:assert/strict";
import { existsSync, readFileSync, utimesSync, writeFileSync } from "node:fs";
import { createAgentRegistry } from "../src/agents.ts";
import { createCoreLog } from "../src/logs/bootstrap.ts";
import { defaults, type HarnessConfig } from "@plur1bus/config-schema";
import { startFakeSupervisor, type FakeSupervisor } from "../../module-api/test/helpers/fake-supervisor.ts";
import { ConfigInvalid } from "../src/config-load.ts";
import { flattenPatch, openConfigSource, type ConfigSource } from "../src/config-source.ts";
import type { HarnessLogger } from "../src/logger.ts";
import { layout } from "../src/paths.ts";
import { tempDir } from "./helpers/temp-dir.ts";

const cleanup: { close(): Promise<void> }[] = [];
after(async () => { for (const c of cleanup.splice(0)) await c.close(); });

function capture(): HarnessLogger & { records: { level: string; msg: string; fields?: Record<string, unknown> }[] } {
  const records: { level: string; msg: string; fields?: Record<string, unknown> }[] = [];
  const make = (): any => ({
    debug: (msg: string, fields?: Record<string, unknown>) => records.push({ level: "debug", msg, ...(fields ? { fields } : {}) }),
    info: (msg: string, fields?: Record<string, unknown>) => records.push({ level: "info", msg, ...(fields ? { fields } : {}) }),
    warn: (msg: string, fields?: Record<string, unknown>) => records.push({ level: "warn", msg, ...(fields ? { fields } : {}) }),
    error: (msg: string, fields?: Record<string, unknown>) => records.push({ level: "error", msg, ...(fields ? { fields } : {}) }),
    child: () => make(), setLevel: () => {}, setRotation: () => {}, close: async () => {},
  });
  return Object.assign(make(), { records });
}

function homeWith(config: HarnessConfig): string {
  const home = tempDir("p1b-cfgsrc-");
  writeFileSync(layout(home).configPath, JSON.stringify(config));
  return home;
}
const until = async (pred: () => boolean, ms = 3000) => { const end = Date.now() + ms; while (!pred()) { if (Date.now() > end) throw new Error("condition not met in time"); await new Promise((r) => setTimeout(r, 10)); } };
const withLevel = (level: HarnessConfig["core"]["logLevel"]): HarnessConfig => { const c = defaults(); c.core.logLevel = level; return c; };

async function supervised(home: string, config: HarnessConfig, logger = capture()): Promise<{ sup: FakeSupervisor; source: ConfigSource; logger: ReturnType<typeof capture> }> {
  const sup = await startFakeSupervisor({ home, config: config as unknown as Record<string, unknown> }); cleanup.push(sup);
  const source = await openConfigSource({ layout: layout(home), supervised: true, logger, attempts: 1, connectTimeoutMs: 500 }); cleanup.push(source);
  return { sup, source, logger };
}

describe("config source (B7)", () => {
  it("makes an acknowledged SSH connection visible even when its watch notification is still in transit", async () => {
    const initial = defaults();
    const home = homeWith(initial);
    const sup = await startFakeSupervisor({ home, config: initial as unknown as Record<string, unknown> });
    cleanup.push(sup);
    const preparing = Promise.withResolvers<void>(), release = Promise.withResolvers<void>();
    const source = await openConfigSource({ layout: layout(home), supervised: true, attempts: 1,
      prepareChange: (_previous, next) => {
        if (next.import?.ssh?.connections?.fixture) { preparing.resolve(); return release.promise; }
      } });
    cleanup.push(source);
    const connection = { host: "127.0.0.1", port: 22, user: "fixture", roots: ["/"], allowPrivate: true };
    const connections = { fixture: connection };
    const next = { ...initial, import: { ...initial.import, ssh: { ...initial.import?.ssh, connections } } };
    const pending = source.set([{ key: "import.ssh.connections", value: connections }]);
    assert.ok(pending);
    const update = sup.push(next as unknown as Record<string, unknown>, {}, "deferred");
    try {
      assert.equal(await Promise.race([preparing.promise.then(() => "preparing"), pending.then(() => "acknowledged")]), "preparing");
      assert.equal(source.current().import?.ssh?.connections?.fixture, undefined);
    } finally { release.resolve(); }
    await pending;
    assert.deepEqual(source.current().import?.ssh?.connections?.fixture, connection);
    assert.equal(source.revision(), update.revision);
  });

  it("refuses confirmed writes whose disclosure metadata Core could not prepare", async () => {
    const initial = withLevel("info");
    const home = homeWith(initial);
    const sup = await startFakeSupervisor({ home, config: initial as unknown as Record<string, unknown> });
    cleanup.push(sup);
    const source = await openConfigSource({ layout: layout(home), supervised: true, attempts: 1,
      prepareChange: async (_previous, next) => { if (next.core.logLevel === "warn") throw new Error("unavailable"); } });
    cleanup.push(source);
    const pending = source.set([{ key: "core.logLevel", value: "warn" }]);
    assert.ok(pending);
    sup.push(withLevel("warn") as unknown as Record<string, unknown>);
    await assert.rejects(pending, { error: "E_NOT_AVAILABLE", reason: "config-policy-unavailable" });
    assert.equal(source.current().core.logLevel, "info");
  });

  it("maintenance model writes use only the run-bound private method and never ordinary config.set", async () => {
    const home = homeWith(defaults());
    const { source, sup } = await supervised(home, defaults());
    const run = { runId: "12345678-1234-4123-8123-123456789011", planId: "12345678-1234-4123-8123-123456789012", planSha256: "a".repeat(64) };
    const changes = [{ key: "embedding.model", value: "fixture/model" }];
    await source.setDuringImport!(run, changes);
    assert.deepEqual(sup.runtimeSets, [{ ...run, changes }]);
    assert.equal(sup.sets.length, 0);
    await sup.close();
    await until(() => source.source === "file");
    await assert.rejects(source.setDuringImport!(run, changes));
    assert.equal(sup.sets.length, 0, "lost private transport never falls back to normal config.set or a file write");
  });

  it("supervised source serves the snapshot, not the file", async () => {
    const home = homeWith(withLevel("info"));
    const { sup, source } = await supervised(home, withLevel("debug"));
    assert.equal(source.source, "supervisor");
    assert.equal(source.current().core.logLevel, "debug");
    assert.equal(source.revision(), sup.revision);
    assert.equal(source.restartPending(), false);
    const seen: string[][] = [];
    source.onChange((prev, next, plan) => { seen.push([prev.core.logLevel, next.core.logLevel, ...plan.restart.live]); });
    sup.push(withLevel("warn") as unknown as Record<string, unknown>);
    await until(() => seen.length === 1);
    assert.deepEqual(seen, [["debug", "warn", "core.logLevel"]]);
    assert.equal(source.revision(), sup.revision);
  });

  it("rejects an inline capture credential at supervised startup before file fallback", async () => {
    const home = homeWith(defaults());
    const config = defaults();
    config.engine.captureChunkingJev = { apiKey: null };
    const sup = await startFakeSupervisor({ home, config: { ...config } });
    cleanup.push(sup);
    await assert.rejects(async () => {
      const source = await openConfigSource({ layout: layout(home), supervised: true, attempts: 1 });
      await source.close();
    }, (error: unknown) => {
      assert.ok(error instanceof ConfigInvalid);
      assert.equal(error.message, "/engine/captureChunkingJev/apiKey");
      assert.deepEqual(error.errors, ["/engine/captureChunkingJev/apiKey"]);
      return true;
    });
  });

  it("keeps the active standalone configuration when a file change includes an inline capture credential", async () => {
    const initial = defaults();
    initial.engine.captureChunkingJev = { apiKeyEnv: "CAPTURE_REFERENCE" };
    const home = homeWith(initial);
    const logger = capture();
    const source = await openConfigSource({ layout: layout(home), supervised: false, logger });
    cleanup.push(source);
    assert.deepEqual(source.current().engine.captureChunkingJev, initial.engine.captureChunkingJev);
    let changes = 0;
    source.onChange(() => { changes++; });
    const updated = structuredClone(initial);
    updated.engine.captureChunkingJev = { apiKey: [] };
    writeFileSync(layout(home).configPath, JSON.stringify(updated));
    assert.deepEqual(source.current().engine.captureChunkingJev, initial.engine.captureChunkingJev);
    assert.equal(changes, 0);
    const fields = logger.records.find(r => r.msg === "config.json unreadable; the running configuration stays")?.fields;
    assert.deepEqual(fields, { errors: ["/engine/captureChunkingJev/apiKey"] });
  });

  it("serializes only the field path in the Core log for a rejected capture credential", async () => {
    const cfg = defaults(), l = layout(homeWith(cfg));
    const logger = createCoreLog({
      dir: l.logs, role: "core", source: { kind: "harness", id: "core", version: "0.1.0" },
      levels: { defaultLevel: cfg.core.logLevel }, maxBytes: cfg.logs.maxBytes, keep: cfg.logs.keep,
    });
    try {
      const source = await openConfigSource({ layout: l, supervised: false, logger });
      try {
        const previous = source.current();
        cfg.engine.captureChunkingJev = { apiKey: { child: null } };
        writeFileSync(l.configPath, JSON.stringify(cfg));
        assert.equal(source.current(), previous);
      } finally { await source.close(); }
    } finally { await logger.close(); }
    const diagnostics = readFileSync(l.logFile("core"), "utf8").trim().split("\n")
      .map(line => JSON.parse(line)).filter(row => row.msg === "config.json unreadable; the running configuration stays");
    assert.ok(diagnostics.length > 0);
    for (const row of diagnostics) {
      assert.deepEqual(row.errors, ["/engine/captureChunkingJev/apiKey"]);
      assert.equal(row.err, undefined);
      assert.doesNotMatch(JSON.stringify(row), /child|stack|config-load\.ts/);
    }
  });

  it("keeps the path-only diagnostic when the independent agent registry reloads the same file", async () => {
    const cfg = defaults(), l = layout(homeWith(cfg));
    const logger = createCoreLog({
      dir: l.logs, role: "core", source: { kind: "harness", id: "core", version: "0.1.0" },
      levels: { defaultLevel: cfg.core.logLevel }, maxBytes: cfg.logs.maxBytes, keep: cfg.logs.keep,
    });
    try {
      const registry = createAgentRegistry({ path: l.configPath }, l, logger);
      const previous = registry.list();
      cfg.agents.changed = {};
      cfg.engine.captureChunkingJev = { apiKey: null };
      writeFileSync(l.configPath, JSON.stringify(cfg));
      const later = new Date(Date.now() + 1000);
      utimesSync(l.configPath, later, later);
      assert.deepEqual(registry.list(), previous);
      assert.equal(registry.has("changed"), false);
    } finally { await logger.close(); }
    const warnings = readFileSync(l.logFile("core"), "utf8").trim().split("\n")
      .map(line => JSON.parse(line)).filter(row => row.msg === "config reload failed, keeping last good config");
    assert.equal(warnings.length, 1);
    assert.deepEqual(warnings[0].errors, ["/engine/captureChunkingJev/apiKey"]);
    assert.equal(warnings[0].err, undefined);
    assert.equal(warnings[0].path, undefined);
    assert.doesNotMatch(JSON.stringify(warnings[0]), /stack|config-load\.ts/);
  });

  it("logs the accepted revision when a rejected capture credential arrives during re-watch preparation", async () => {
    const home = homeWith(defaults()), logger = capture(), release = Promise.withResolvers<void>();
    const sup = await startFakeSupervisor({ home, config: { ...withLevel("info") } });
    cleanup.push(sup);
    let preparing = false;
    const source = await openConfigSource({ layout: layout(home), supervised: true, logger, attempts: 1, connectTimeoutMs: 500,
      prepareChange: (_previous, next) => {
        if (next.core.logLevel === "warn") { preparing = true; return release.promise; }
      },
    });
    cleanup.push(source);
    const first = source.revision();
    const next = sup.handOver({ config: { ...withLevel("warn") } });
    cleanup.push(next);
    const revision = next.revision;
    const pending = source.resubscribe();
    try {
      await until(() => preparing);
      const bad = withLevel("error");
      bad.engine.captureChunkingJev = { apiKey: null };
      next.push({ ...bad });
      await until(() => logger.records.some(row => row.msg === "pushed configuration is invalid; ignored"));
    } finally { release.resolve(); await pending; }
    assert.equal(source.revision(), revision);
    assert.equal(source.current().core.logLevel, "warn");
    assert.deepEqual(logger.records.find(row => row.msg === "configuration re-watched")?.fields,
      { revision, previousRevision: first });
  });

  it("rejects an inline capture credential in a push and accepts the next environment reference", async () => {
    const home = homeWith(defaults());
    const { sup, source, logger } = await supervised(home, defaults());
    const before = source.revision();
    let changes = 0;
    source.onChange(() => { changes++; });
    const bad = defaults();
    let nested: unknown = {};
    for (let depth = 0; depth < 65; depth++) nested = [nested];
    bad.engine.captureChunkingJev = { apiKeyEnv: "CAPTURE_REFERENCE", apiKey: nested };
    sup.push({ ...bad });
    await until(() => changes > 0 || logger.records.some(r => r.msg === "pushed configuration is invalid; ignored"));
    assert.equal(source.revision(), before);
    assert.equal(changes, 0);
    const warning = logger.records.find(r => r.msg === "pushed configuration is invalid; ignored");
    assert.deepEqual(warning?.fields, { errors: ["/engine/captureChunkingJev/apiKey"] });

    const valid = defaults();
    valid.engine.captureChunkingJev = { apiKeyEnv: "CAPTURE_REFERENCE" };
    sup.push({ ...valid });
    await until(() => source.revision() === sup.revision);
    assert.deepEqual(source.current().engine.captureChunkingJev, valid.engine.captureChunkingJev);
    assert.equal(changes, 1);
  });

  it("an invalid pushed config is ignored and logged", async () => {
    const home = homeWith(defaults());
    const { sup, source, logger } = await supervised(home, withLevel("info"));
    const before = source.revision();
    let changes = 0; source.onChange(() => { changes++; });
    sup.pushRaw({ revision: "bad", previousRevision: before, changed: ["core.logLevel"], restart: { live: ["core.logLevel"], core: false, modules: [] }, config: { ...withLevel("info"), core: { logLevel: "loud" } }, source: "file" });
    await until(() => logger.records.some((r) => r.msg === "pushed configuration is invalid; ignored"));
    assert.equal(source.current().core.logLevel, "info");
    assert.equal(source.revision(), before);
    assert.equal(changes, 0);
  });

  it("unreachable supervisor falls back to the file", async () => {
    const home = homeWith(withLevel("warn"));
    const logger = capture();
    const source = await openConfigSource({ layout: layout(home), supervised: true, logger, attempts: 1, connectTimeoutMs: 100 }); cleanup.push(source);
    assert.equal(source.source, "file");
    assert.equal(source.current().core.logLevel, "warn");
    assert.equal(source.revision(), null);
    assert.equal(source.set([{ key: "core.logLevel", value: "info" }]), null, "no supervisor to send a change to");
    assert.ok(logger.records.some((r) => r.level === "warn" && r.msg === "supervisor configuration unavailable; reading config.json"), JSON.stringify(logger.records));
  });

  it("a supervised fallback runs the defaults without creating a missing config.json (M4)", async () => {
    const home = tempDir("p1b-cfgsrc-");
    const source = await openConfigSource({ layout: layout(home), supervised: true, logger: capture(), attempts: 1, connectTimeoutMs: 100 }); cleanup.push(source);
    assert.equal(source.source, "file");
    assert.deepEqual(source.current(), defaults());
    assert.equal(existsSync(layout(home).configPath), false, "only the supervisor writes config.json");
  });

  it("restartPending follows a core-class change", async () => {
    const home = homeWith(defaults());
    const built = defaults();
    const { sup, source } = await supervised(home, built);
    const changed = structuredClone(built); changed.engine = { ...changed.engine, duplicateThreshold: 1.01 };
    sup.push(changed as unknown as Record<string, unknown>);
    await until(() => source.revision() === sup.revision);
    assert.equal(source.restartPending(), true);
    sup.push(withLevel("debug") as unknown as Record<string, unknown>); // back to the engine the core was built with
    await until(() => source.revision() === sup.revision);
    assert.equal(source.restartPending(), false, "a live-only difference is not pending");
  });

  it("re-watching applies a push behind the reply and one sent while the old watch closes (I1)", async () => {
    const home = homeWith(defaults());
    const { sup, source } = await supervised(home, withLevel("info"));
    const seen: string[] = []; source.onChange((_p, next) => { seen.push(next.core.logLevel); });
    // Supervisor A goes away and supervisor B takes the home over; A's connection to the core stays open for now. B
    // answers on A's listener (handOver) rather than a fresh one: a Windows named pipe cannot be re-listened while
    // A's connected instance still exists (EADDRINUSE), and that open connection is the point of this test.
    let b: FakeSupervisor | null = null;
    b = sup.handOver({
      config: withLevel("warn") as unknown as Record<string, unknown>,
      onWatch: () => {
        b!.push(withLevel("error") as unknown as Record<string, unknown>); // same chunk as the reply
        setImmediate(() => b!.push(withLevel("debug") as unknown as Record<string, unknown>)); // during the old close
      },
    }); cleanup.push(b);
    assert.notEqual(b.token, sup.token);
    await source.resubscribe();
    await until(() => source.revision() === b!.revision);
    assert.equal(source.current().core.logLevel, "debug");
    assert.equal(source.source, "supervisor");
    assert.equal(seen.at(-1), "debug");
    assert.deepEqual(b.watches, [b.token], "the re-watch reached B with B's token");
    await sup.close();
    await new Promise((r) => setTimeout(r, 50));
    assert.equal(source.source, "supervisor", "closing A's old connection is not a lost watch");
  });

  it("a lost watch falls back to the file and re-watches with backoff (M1)", async () => {
    const home = homeWith(withLevel("warn"));
    const sup = await startFakeSupervisor({ home, config: withLevel("debug") as unknown as Record<string, unknown> });
    const logger = capture();
    const source = await openConfigSource({ layout: layout(home), supervised: true, logger, attempts: 1, connectTimeoutMs: 200, rewatchMs: { initial: 50, max: 200 } }); cleanup.push(source);
    assert.equal(source.current().core.logLevel, "debug");
    await sup.close();
    await until(() => source.source === "file");
    assert.equal(source.current().core.logLevel, "warn", "config.json runs now");
    assert.equal(source.revision(), null);
    assert.equal(source.set([{ key: "core.logLevel", value: "info" }]), null);
    assert.ok(logger.records.some((r) => r.msg === "supervisor configuration watch lost; reading config.json and re-watching"));
    const next = await startFakeSupervisor({ home, config: withLevel("error") as unknown as Record<string, unknown> }); cleanup.push(next);
    await until(() => source.source === "supervisor", 5000);
    assert.equal(source.current().core.logLevel, "error");
    assert.equal(source.revision(), next.revision);
  });

  it("a failed resubscribe reads the file (M1)", async () => {
    const home = homeWith(withLevel("warn"));
    const logger = capture();
    const source = await openConfigSource({ layout: layout(home), supervised: true, logger, attempts: 1, connectTimeoutMs: 100, rewatchMs: { initial: 60_000, max: 60_000 } }); cleanup.push(source);
    assert.equal(source.source, "file");
    writeFileSync(layout(home).configPath, JSON.stringify(withLevel("error"))); // edited meanwhile
    await source.resubscribe();
    assert.equal(source.source, "file");
    assert.equal(source.current().core.logLevel, "error", "the file is read again");
    assert.ok(logger.records.some((r) => r.msg === "supervisor configuration re-watch failed"));
  });

  it("refuses a capture credential before flattening any patch or sending sibling edits", () => {
    const field = "/engine/captureChunkingJev/apiKey";
    let sent = 0;
    const apply = (prefix: string, patch: Record<string, unknown>) => {
      const changes = flattenPatch(prefix, patch);
      if (changes.length) sent++;
    };
    for (const apiKey of [{}, null, { "untrusted.child": false }, []]) {
      for (const [prefix, patch] of [
        ["engine", { recallMinScore: 0.42, captureChunkingJev: { apiKey } }],
        ["engine.captureChunkingJev", { apiKey }],
        ["engine.captureChunkingJev.apiKey", {}],
        ["engine.captureChunkingJev.apiKey.child", {}],
        ["engine", { "captureChunkingJev.apiKey.child": {} }],
        ["engine.captureChunkingJev", { "apiKey.child": {} }],
        ["engine", { captureChunkingJev: { "apiKey.child": apiKey } }],
        ["engine", { "other.invalid": true, captureChunkingJev: { "apiKey.more.parts": apiKey } }],
      ] as const) {
        assert.throws(() => apply(prefix, patch), { error: "E_CONFIG_INVALID", message: field });
      }
    }
    assert.equal(sent, 0);
    assert.throws(() => apply("engine", { captureChunkingJev: { "apiKeyEnv.child": {} } }),
      /configuration patch key "apiKeyEnv.child" is not a valid key/);
    assert.throws(() => apply("engine", { other: { "apiKey.child": {} } }),
      /configuration patch key "apiKey.child" is not a valid key/);
    assert.deepEqual(flattenPatch("engine", { captureChunkingJev: { apiKeyEnv: "CAPTURE_REFERENCE" } }),
      [{ key: "engine.captureChunkingJev.apiKeyEnv", value: "CAPTURE_REFERENCE" }]);
  });

  it("flattenPatch yields leaf keys", () => {
    assert.deepEqual(flattenPatch("engine", { recall: { x: 1 }, tags: ["a"] }), [{ key: "engine.recall.x", value: 1 }, { key: "engine.tags", value: ["a"] }]);
    assert.deepEqual(flattenPatch("engine", {}), []);
    assert.deepEqual(flattenPatch("engine", { a: null, b: { c: { d: false } } }), [{ key: "engine.a", value: null }, { key: "engine.b.c.d", value: false }]);
  });
});

describe("config source hardening (c10)", () => {
  it("flattenPatch refuses keys that would address a different path", () => {
    assert.throws(() => flattenPatch("engine", { "a.b": 1 }), /key/);
    assert.throws(() => flattenPatch("engine", { "": 1 }), /key/);
    assert.throws(() => flattenPatch("engine", { a: JSON.parse('{"__proto__":{"x":1}}') }), /key/);
    assert.deepEqual(flattenPatch("engine", { a: { b: 1 }, c: [1] }), [{ key: "engine.a.b", value: 1 }, { key: "engine.c", value: [1] }]);
  });
  it("flattenPatch fails cleanly on a cyclic patch", () => {
    const p: any = { a: {} }; p.a.b = p;
    assert.throws(() => flattenPatch("engine", p), (e: any) => e instanceof Error && !(e instanceof RangeError));
  });
  it("a pushed config with a __proto__ key is ignored and logged without values", async () => {
    const home = homeWith(defaults());
    const { sup, source, logger } = await supervised(home, withLevel("info"));
    const before = source.revision();
    const bad = JSON.parse(JSON.stringify(defaults())); bad.engine = JSON.parse('{"__proto__":{"zxq":1}}');
    sup.push(bad as Record<string, unknown>);
    await until(() => logger.records.some((r) => r.level === "warn" && r.msg.includes("invalid")));
    assert.equal(source.revision(), before);
    assert.equal(Object.hasOwn(source.current().engine, "__proto__"), false);
  });
});
