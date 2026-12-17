import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { ConfigInvalid, loadConfig, readConfigFile } from "../src/config-load.ts";
import { tempDir } from "./helpers/temp-dir.ts";

describe("config-load", () => {
  it("refuses an earlier capture setting before a later parent can hide it", () => {
    const path = join(tempDir("p1b-cfg-"), "config.json");
    const raw = '{"schemaVersion":1,"engine":{"captureChunkingJev":{"apiKey":null}},"engine":{}}';
    writeFileSync(path, raw);
    for (const read of [loadConfig, readConfigFile]) {
      assert.throws(() => read(path), { name: "ConfigInvalid", message: "/engine/captureChunkingJev/apiKey" });
      assert.equal(readFileSync(path, "utf8"), raw);
    }
  });
  it("creates defaults when missing and loads them back", () => {
    const p = join(tempDir("p1b-cfg-"), "config.json");
    const first = loadConfig(p); assert.equal(first.created, true); assert.equal(first.config.schemaVersion, 1);
    assert.equal(JSON.parse(readFileSync(p, "utf8")).core.recall.softBudgetMs, 400);
    const second = loadConfig(p); assert.equal(second.created, false); assert.deepEqual(second.config, first.config);
  });
  it("rejects an inline capture credential before migration and reports only its field path", () => {
    const path = join(tempDir("p1b-cfg-"), "config.json");
    // A structured value must never contribute any of its own member names to a diagnostic.
    const raw = '{"engine":{"captureChunkingJev":{"apiKey":{"fixture":{"__proto__":{}}}}}}';
    writeFileSync(path, raw);
    for (const read of [loadConfig, readConfigFile]) {
      assert.throws(() => read(path), (error: unknown) => {
        assert.ok(error instanceof ConfigInvalid);
        assert.equal(error.message, "/engine/captureChunkingJev/apiKey");
        assert.deepEqual(error.errors, ["/engine/captureChunkingJev/apiKey"]);
        return true;
      });
      assert.equal(readFileSync(path, "utf8"), raw);
    }
  });
  it("rejects an invalid file with the schema errors and does not rewrite it", () => {
    const p = join(tempDir("p1b-cfg-"), "config.json");
    writeFileSync(p, '{ "schemaVersion": 1, "core": { "logLevel": "loud" } }');
    assert.throws(() => loadConfig(p), (e: any) => e instanceof ConfigInvalid && e.errors.some((s: string) => s.includes("logLevel")));
    assert.equal(readFileSync(p, "utf8"), '{ "schemaVersion": 1, "core": { "logLevel": "loud" } }');
  });
});

it("security limits are rejected by the actual config loader without rewriting", () => {
 const p=join(tempDir("p1b-cfg-limits-"),"config.json");
 for(const bad of [{approvals:{maxGrantDays:366}},{breakglass:{reasonMinChars:501,reasonMaxChars:500}},{breakglass:{maxWindowMinutes:1441}}]){
  const raw=JSON.stringify({schemaVersion:1,...bad});writeFileSync(p,raw);
  assert.throws(()=>loadConfig(p),ConfigInvalid);assert.equal(readFileSync(p,"utf8"),raw);
 }
});
