import { test } from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { join, relative, sep } from "node:path";

const repo = join(import.meta.dirname, "../../../..");

/** Every place of the Core that names the origin `system` to the engine, and why its answer reaches no chat. */
const KNOWN: Record<string, { places: number; use: string }> = {
  "packages/core/src/core.ts": { places: 2, use: "dreams choose cards by id, and the import of an agent writes cards" },
  "packages/core/src/dreams/learn/compose.ts": { places: 1, use: "learning compares the card a finding is about, the text goes nowhere" },
  "packages/core/src/identity/engine-rebind.ts": { places: 1, use: "rebinds owners, reads no text" },
  "packages/core/src/import/importers/card-links.ts": { places: 2, use: "looks for a card that is there already and links it, by id" },
  "packages/core/src/import/importers/hermes-memories.ts": { places: 1, use: "writes imported cards" },
  "packages/core/src/import/importers/openclaw-memories.ts": { places: 1, use: "writes imported cards" },
  "packages/core/src/import/prompt/execute.ts": { places: 1, use: "writes imported cards" },
  "packages/core/src/import/rollback.ts": { places: 1, use: "takes imported cards back" },
  "crates/plur1bus-core/src/identity/engine_rebind.rs": { places: 1, use: "rebinds owners, reads no text" },
};

const PLACE = /\borigin\b["']?\s*[:=][^;,}\n]{0,80}?(["'`])system\1|TurnOrigin::System/g;

function sources(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap(entry => {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) return sources(path);
    return /\.(?:ts|mts|rs)$/.test(entry.name) ? [path] : [];
  });
}

test("no new place of the Core asks the engine as `system` without a look at where the answer goes", () => {
  const found: Record<string, number> = {};
  for (const root of ["packages/core/src", "crates/plur1bus-core/src"]) {
    for (const path of sources(join(repo, root))) {
      const code = readFileSync(path, "utf8").replace(/^\s*(?:\/\/|\*|\/\*).*$/gm, "");
      const places = [...code.matchAll(PLACE)].length;
      if (places > 0) found[relative(repo, path).split(sep).join("/")] = places;
    }
  }
  const known = Object.fromEntries(Object.entries(KNOWN).map(([path, { places }]) => [path, places]));
  assert.deepEqual(found, known, [
    "The places that name the origin `system` changed.",
    "For `system`, memory.list, memory.show and memory.stats answer with the cards of ALL chats: the engine does not apply the origin check to them.",
    "Before you add a place to KNOWN, check that:",
    " 1. no text of such an answer reaches a chat, a message, a prompt, a notification or a scheduled task;",
    " 2. it is written to no file a chat can open (the workspace of the agent is open to the file tools) and into no new card;",
    " 3. the caller is the Core itself and not a client, a tool or a plugin that passes the origin on.",
    "If one of these does not hold, ask as `user` in the chat the answer is for. See docs/engine-stores.md, \"What the system may read\".",
  ].join("\n"));
});

test("the pattern finds the ways to write it and leaves other systems alone", () => {
  const count = (code: string) => [...code.matchAll(PLACE)].length;
  for (const code of ['{ origin: "system" }', "{origin:'system'}", '"origin": "system"', 'origin: job ? "system" : "user"',
    'context.origin = "system"', "origin: TurnOrigin::System"]) assert.equal(count(code), 1, code);
  for (const code of ['{ kind: "system" }', '{ origin: "user", kind: "system" }', 'role: "system"']) assert.equal(count(code), 0, code);
});
