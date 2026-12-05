// Exercise the public Engine facade against real Lance stores and synthetic providers.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { flatEmbedder } from "../helpers/embeddings.mjs";
import { useInstalledEngine } from "../helpers/installed-engine.mjs";

const { pin, root } = useInstalledEngine();
const source = "engine/create-engine.js";
const sourceSha256 = createHash("sha256").update(readFileSync(join(root, source))).digest("hex");
const load = file => import(pathToFileURL(join(root, file)).href);
const [{ createEngine }, { createStubHost }, { normalizeEmbeddingFingerprint }] = await Promise.all([
  load(source),
  load("lib/host-services.js"),
  load("lib/reembedding/fingerprint.js"),
]);

const cases = [
  { name: "ready", count: 2, mode: "flat" },
  { name: "empty", count: 0, mode: "error" },
  { name: "query-error", count: 1, mode: "error" },
  { name: "recall-miss", count: 6, mode: "miss" },
];
const agentId = "anna";
const migrationId = "semantic-validation";
const targetDimensions = 8;
const target = { fingerprint: normalizeEmbeddingFingerprint({
  provider: "openai", model: "synthetic-target", dimensions: targetDimensions,
}, []) };
const denyFetch = async () => { throw new Error("network is disabled during reembedding recording"); };

async function seed(engine, count) {
  if (count === 0) {
    await engine.open(agentId);
    return;
  }
  const principal = {
    agentId,
    workspace: `workspace:v1:${"b".repeat(64)}`,
    channel: "telegram",
    accountId: "fixture",
    chat: { id: "fixture", kind: "direct" },
    trust: "inferred",
  };
  const cards = Array.from({ length: count }, (_, index) => ({
    idempotencyKey: `fact-${index}`,
    text: `VALIDATE_SENTINEL fact number ${index} about the lighthouse keeper`,
    kind: "fact",
    provenance: "imported",
  }));
  const result = await engine.memory.import({ agentId, principal, cards }, principal, { origin: "system", background: false });
  assert.equal(result.created, count, JSON.stringify(result));
}

async function recordCase(scenario) {
  const work = mkdtempSync(join(realpathSync(tmpdir()), "rx5-validation-"));
  let engine;
  try {
    const stateDir = join(work, "state");
    const workspace = join(work, "workspace");
    const baseDbPath = join(work, "source");
    for (const dir of [stateDir, workspace, baseDbPath]) mkdirSync(dir, { mode: 0o700 });
    const configPath = join(stateDir, "config.json");
    const config = {
      baseDbPath,
      embedding: { provider: "local-transformers", local: { dimensions: 384 } },
      autoCapture: false,
      autoRecall: false,
      neo: { enabled: false },
      gc: { enabled: false },
      dreaming: { enabled: false },
      obsidianBridge: { enabled: false },
      skillMiner: { enabled: false },
    };
    writeFileSync(configPath, JSON.stringify(config));
    const host = createStubHost({
      stateDir,
      config: () => config,
      configPath: () => configPath,
      workspaceDir: async id => id === agentId ? workspace : undefined,
      fetch: denyFetch,
      pathOverrides: {
        ["open" + "clawHome"]: () => stateDir,
        stateDirOverride: () => stateDir,
        configPathOverride: () => configPath,
      },
    });
    const axes = new Map();
    const one = axis => Array.from({ length: targetDimensions }, (_, index) => Number(axis === index));
    const passage = text => {
      if (!axes.has(text)) axes.set(text, axes.size);
      return scenario.mode === "miss" ? one(axes.get(text)) : one(0);
    };
    let queries = 0;
    const query = text => {
      queries++;
      if (scenario.mode === "error") throw new Error("synthetic query failed");
      if (scenario.mode !== "miss") return one(0);
      assert.ok(axes.has(text), "the validation query must name an embedded source row");
      const others = [...axes.values()].filter(axis => axis !== axes.get(text));
      return Array.from({ length: targetDimensions }, (_, index) => others.includes(index) ? 1 / Math.sqrt(others.length) : 0);
    };
    engine = createEngine(host, config, { internals: {
      embeddings: flatEmbedder(),
      reranker: null,
      reembeddingTargetProvider: () => ({
        embed: async text => passage(text),
        embedPassage: async text => passage(text),
        embedBatch: async texts => texts.map(passage),
        embedQuery: async text => query(text),
        shutdown: async () => {},
      }),
    } });

    await seed(engine, scenario.count);
    const { reembedding } = engine.admin;
    const planned = await reembedding.plan({ id: migrationId, target });
    const request = { id: migrationId, token: planned.confirmation.token };
    let record = await reembedding.apply(request);
    for (let attempt = 0; attempt < 20 && record.state === "running"; attempt++) {
      record = await reembedding.resume(request);
    }
    assert.equal(record.state, "validating");
    queries = 0;
    let error = null;
    try {
      record = await reembedding.validate({ id: migrationId });
    } catch (failure) {
      error = failure.message;
      record = await reembedding.status(migrationId);
    }
    const validation = record.receipts.validation;
    return { ...scenario, queries, error, state: record.state, validation: validation ? {
      semanticRecall: validation.semanticRecall,
      rows: validation.rows,
      validationMemoryIdPresent: validation.validationMemoryId !== null,
      validationTable: validation.validationTable,
    } : null };
  } finally {
    try { await engine?.close({ budgetMs: 5000 }); }
    finally { rmSync(work, { recursive: true, force: true }); }
  }
}

async function recordAll() {
  const results = [];
  for (const scenario of cases) results.push(await recordCase(scenario));
  return results;
}

const recorded = await recordAll();
assert.deepEqual(await recordAll(), recorded);
const output = { recordedFrom: { engine: "node", pin, source, sourceSha256, node: process.version }, cases: recorded };
writeFileSync(new URL("./golden/reembedding-validation.json", import.meta.url), JSON.stringify(output, null, 2) + "\n");
console.log(`Recorded ${recorded.length} actual Engine validation cases twice`);
