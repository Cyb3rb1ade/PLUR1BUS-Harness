import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createHash, randomUUID } from "node:crypto";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { defaults } from "@plur1bus/config-schema";
import { createEngine } from "@cyb3rb1ade/plur1bus-memory/engine/create-engine.js";
import { buildEngineConfig } from "../../src/engine-config.ts";
import { CATALOG } from "../../src/import/catalog.ts";
import { createTempHost } from "../../src/import/store-probe.ts";
import { layout } from "../../src/paths.ts";
import { flatTestInternals } from "../helpers/flat-embedder.ts";

/** What the Rust tests know of the `memories` table of the plugin: its columns, types and order at v7.29.3, and what v7.29.7 adds.
 *  Where they were read is said beside each file. */
const fixture = (version: string) => JSON.parse(readFileSync(
  fileURLToPath(new URL(`../../../../crates/plur1bus-engine/tests/fixtures/plugin-${version}/schema.json`, import.meta.url)), "utf8"));
/** 2026-12-01T00:00:00Z. */
const WRITTEN = 1_796_083_200_000;
const MODEL = "intfloat/multilingual-e5-small";

export interface PluginCard { id: string; text: string; sessionKey: string }

const write = (path: string, text: string) => { mkdirSync(dirname(path), { recursive: true }); writeFileSync(path, text); };
const lines = (rows: unknown[]) => rows.map((row) => `${JSON.stringify(row)}\n`).join("");

/** What the default model of the harness writes into a store as its identity. */
async function identity(): Promise<object> {
  const home = mkdtempSync(join(tmpdir(), "p1b-identity-")), l = layout(home);
  const engine = createEngine(createTempHost(l.state, async (id: string) => l.workspaceDir(id)),
    buildEngineConfig(defaults(), l) as any, { internals: flatTestInternals() });
  try { return (engine.embedding.identities()[0] as any).space; }
  finally { await engine.close({ budgetMs: 1_000 }); rmSync(home, { recursive: true, force: true }); }
}

/**
 * A synthetic installation of the PLUR1BUS plugin 7.29.7 below `root`: its configuration, the workspace and the table of one
 * agent, and beside the store what is gone, `forgotten` by a person and `removed` by the model. Version 7.29.3 created the table,
 * and only the last card is newer than the columns 7.29.7 appended. A card that is gone is still in the table, as after a cut-off
 * deletion, so that nothing but the record hides it. Every value is invented. Returns what `plur1bus` is called with to import it.
 */
export async function pluginInstallation(root: string, agent: string, cards: PluginCard[], forgotten: string[], removed: string[] = []): Promise<string[]> {
  const plugin = createRequire(createRequire(import.meta.url).resolve("@cyb3rb1ade/plur1bus-memory/package.json"));
  const { embeddingIdentity, identityId } = await import(pathToFileURL(plugin.resolve("./lib/providers/embedding-identity.js")).href);
  const lance = plugin.resolve("@lancedb/lancedb");
  const lancedb = await import(pathToFileURL(lance).href);
  const arrow = createRequire(lance)("apache-arrow");
  const workspace = join(root, "workspace"), store = join(root, "memory", "lancedb-namespaced");

  write(join(root, "openclaw.json"), JSON.stringify({
    meta: { lastTouchedVersion: "2026.9.5" },
    agents: { list: [{ id: agent, workspace }] },
    plugins: { entries: { "memory-lancedb-namespaced": { enabled: true, config: {
      embedding: { provider: "local-transformers", local: { model: MODEL, dimensions: 384 } },
    } } } },
  }));
  write(join(root, "extensions", "memory-lancedb-namespaced", "package.json"), JSON.stringify({ name: "@cyb3rb1ade/plur1bus-memory", version: "7.29.7" }));
  // The import tells from the model files beside the plugin which revision wrote the vectors.
  write(join(root, "models", "plur1bus", ...MODEL.split("/"), CATALOG[MODEL]!.revision, "onnx", "model.onnx"), "synthetic");
  write(join(workspace, "SOUL.md"), "# A synthetic agent\n");

  const { columns } = fixture("7293") as { columns: { name: string; type: "Utf8" | "Float64" | "Boolean" | "Vector" }[] };
  const types = { Utf8: () => new arrow.Utf8(), Float64: () => new arrow.Float64(), Boolean: () => new arrow.Bool(),
    Vector: () => new arrow.FixedSizeList(384, new arrow.Field("item", new arrow.Float32(), true)) };
  const empty = { Utf8: "", Float64: 0, Boolean: false, Vector: Array.from({ length: 384 }, (_, i) => (i === 0 ? 1 : 0)) };
  const rows = cards.map((card, at) => ({
    ...Object.fromEntries(columns.map(({ name, type }) => [name, empty[type]])),
    // The capture path of the plugin: `storedBy` alone names the agent.
    type: "memory", origin: "dm", category: "other", mergedFrom: "[]", storedBy: agent, scope: "agent-private",
    emotionalDominant: "neutral", emotionStatus: "final", importanceStatus: "final", memoryStrength: 1, halfLifeDays: 180,
    memoryClass: "standard", versionNumber: 1, status: "active", memoryKind: "memory", embeddingTextMode: "raw", importance: 0.5,
    sensitivity: "banal", sensitivitySource: "rules", sourceMessageRole: "user",
    createdAt: WRITTEN + at, updatedAt: WRITTEN + at, versionCreatedAt: WRITTEN + at, ...card,
  }));
  const db = await lancedb.connect(join(store, agent));
  const schema = new arrow.Schema(columns.map(({ name, type }) => new arrow.Field(name, types[type](), true)));
  const table = await db.createEmptyTable("memories", schema);
  await table.add(rows.slice(0, -1));
  for (const { name, valueSql } of fixture("7297").addColumns) await table.addColumns([{ name, valueSql }]);
  await table.add(rows.slice(-1).map((row) => ({ ...row, retrievalOperationId: randomUUID(), sourceTextHash: "" })));
  const model = embeddingIdentity(await identity());
  await db.createTable("_embedding_identity", [{ identity: JSON.stringify(model), identityId: identityId(model) }]);
  db.close();
  write(join(store, "_schema.json"), JSON.stringify({ schemaVersion: "1", writtenAt: "2026-12-01T00:00:00.000Z", engineVersion: "7.29.7" }));

  write(join(root, "memory", "_tombstones", `${agent}.removals.log`), lines(removed.map((id) => ({
    schemaVersion: 1, memoryId: id, agentId: agent, status: "removed", source: "memory_forget", at: "2026-12-03T00:00:00.000Z", previousVersions: [],
  }))));
  write(join(root, "memory", "_tombstones", `${agent}.jsonl`), lines(cards.filter((card) => forgotten.includes(card.id)).map((card) => ({
    schemaVersion: 1, tombstoneId: randomUUID(), memoryId: card.id, canonicalOriginId: card.id, agentId: agent, scope: "agent-private",
    workspaceId: "", workspaceKey: "", ownerUserId: "", storedBy: agent, deletedAt: "2026-12-02T00:00:00.000Z", actor: agent,
    actorType: "human", reason: "fixture", sourceOp: "forget", archiveRef: "", previousVersion: "",
    contentFingerprint: createHash("sha256").update(card.text.toLowerCase()).digest("hex"), sourceFingerprint: "", refs: {}, status: "committed",
  }))));
  return ["import", "openclaw", "--source", root];
}
