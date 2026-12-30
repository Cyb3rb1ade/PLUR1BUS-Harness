// The interface talks about tokens, turns and time, never about money or costs (#932).
import assert from "node:assert/strict";
import { readdirSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { test } from "node:test";
import { fileURLToPath, pathToFileURL } from "node:url";

const DIR = join(resolve(dirname(fileURLToPath(import.meta.url)), "../src"), "i18n");
const MONEY = /\bcosts?\b|\bcharges?\b|\bcharged\b|\bprices?\b|\bpricing\b|\bmoney\b|kosten|kostet|\bpreis|abrechn|abgerechnet|\bgeld\b/iu;

test("no catalogue text talks about money or costs", async () => {
  const found: string[] = [];
  let seen = 0;
  for (const file of readdirSync(DIR)) {
    if (file === "index.ts" || !file.endsWith(".ts")) continue;
    const module = await import(pathToFileURL(join(DIR, file)).href) as Record<string, Record<string, string> | undefined>;
    for (const language of ["en", "de"]) {
      for (const [key, value] of Object.entries(module[language] ?? {})) {
        seen += 1;
        if (MONEY.test(value)) found.push(`${file} ${language} ${key}: ${value}`);
      }
    }
  }
  assert.ok(seen > 1000, "the catalogues were read");
  assert.deepEqual(found, []);
});
