import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

/** What a plugin 7.29.3 appends to a table the Rust engine made: every plugin column but the three the engine already
 *  gave it (`sessionKey`, `sensitivity`, `sensitivitySource`), in the plugin's order and with its SQL defaults. */
const APPENDED: [string, string][] = [
  ["sourceMessageId", "''"], ["reminderDeliveryChannel", "''"], ["reminderQuestionText", "''"], ["embeddingTextMode", "'raw'"],
  ["embeddingContextHeader", "''"], ["embeddingContextVersion", "0"], ["speakerName", "''"], ["speakerId", "''"],
  ["speakerKind", "''"], ["groupTitle", "''"], ["threadId", "''"], ["replyToId", "''"], ["addressedToAgent", "''"],
];

/** LanceDB as the pinned engine package brings it; the harness itself has no dependency on it. */
async function openTable(h: string, agent: string): Promise<any> {
  const core = createRequire(resolve("packages/core/package.json"));
  const engine = createRequire(core.resolve("@cyb3rb1ade/plur1bus-memory/package.json"));
  const lancedb = await import(pathToFileURL(engine.resolve("@lancedb/lancedb")).href);
  return (await lancedb.connect(join(h, "state/lancedb", agent))).openTable("memories");
}

/** Turn the agent's table into a plugin's, empty. Nothing may hold the store open. */
export async function extendAsPlugin(h: string, agent: string): Promise<void> {
  const table = await openTable(h, agent);
  await table.delete("true");
  for (const [name, valueSql] of APPENDED) await table.addColumns([{ name, valueSql }]);
  assert.equal((await table.schema()).fields.length, 69 + 16, "the table has all sixteen plugin columns");
}

/** The live cards of a table recall and `memory list` refuse to read (`native-recall-origin-unverified`). */
export async function tableCards(h: string, agent: string): Promise<{ text: string; sessionKey: string | null }[]> {
  const table = await openTable(h, agent);
  const rows = await table.query().where("status = 'active'").select(["text", "sessionKey"]).toArray();
  return rows.map((row: any) => ({ text: row.text, sessionKey: row.sessionKey }));
}
