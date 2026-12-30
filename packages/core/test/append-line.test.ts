import { describe, it } from "node:test";
import assert from "node:assert/strict";
import fs, { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { syncBuiltinESMExports } from "node:module";
import { dirname, join } from "node:path";
import { createAuditWriter } from "../src/identity/audit.ts";
import { createSink } from "../src/logs/sink.ts";
import { createJsonlAuditSink } from "../src/rbac/audit.ts";
import { createFileAuditSink } from "../src/secrets/audit.ts";
import { tempDir } from "./helpers/temp-dir.ts";
import { secure } from "./secrets/helpers.ts";

// A crash or a full disk stops a writer in the middle of a line. Whatever it left has no newline at its end.
const TORN = '{"at":1,"action":"half.of.a.li';

const event = (action: string) => ({ at: 2, actor: { user: "u", host: "h" }, action, target: "t", detail: {} });
/** Each writer of the TypeScript core that adds lines to `logs/audit.log`. The Rust one is tested beside it. */
const writers: Record<string, (file: string) => void> = {
  "roles and rights": (file) => createJsonlAuditSink(file).append(event("agent.create")),
  "people and links": (file) => createAuditWriter({ file, securePath: () => {}, clock: () => 2 })({ action: "identity.link", target: "t", detail: {} }),
  secrets: (file) => createFileAuditSink({ file, secure, clock: () => 2 }).record({ action: "secret.list", target: null, principal: { kind: "core" } }),
};

function torn(name: string): string {
  const file = join(tempDir("p1b-torn-"), "logs", name);
  mkdirSync(dirname(file), { recursive: true });
  writeFileSync(file, TORN, { mode: 0o600 });
  return file;
}

describe("a line that was never finished", () => {
  for (const [name, write] of Object.entries(writers)) {
    it(`takes no audit event of ${name} along`, () => {
      const file = torn("audit.log");
      write(file); write(file);
      const [half, first, second, ...rest] = readFileSync(file, "utf8").split("\n");
      assert.equal(half, TORN, "it stays what it is");
      assert.equal(typeof JSON.parse(first!).action, "string");
      assert.equal(typeof JSON.parse(second!).action, "string");
      assert.deepEqual(rest, [""], "no line too many");
    });
  }

  it("is no audit event, so whoever has to audit first is told", (t) => {
    const file = torn("audit.log");
    const sink = createJsonlAuditSink(file);
    sink.append(event("before"));
    // A disk that is nearly full takes the first bytes and answers with their number.
    const whole = fs.writeSync as unknown as (fd: number, bytes: Uint8Array, offset: number, length: number) => number;
    t.mock.method(fs, "writeSync", (fd: number, data: string | Uint8Array) => whole(fd, Buffer.from(data as string), 0, 5));
    syncBuiltinESMExports();
    try { assert.throws(() => sink.append(event("lost"))); }
    finally { t.mock.restoreAll(); syncBuiltinESMExports(); }
    sink.append(event("after"));
    const lines = readFileSync(file, "utf8").split("\n");
    assert.equal(lines.length, 5);
    assert.equal(JSON.parse(lines[1]!).action, "before");
    assert.equal(JSON.parse(lines[3]!).action, "after");
  });

  it("takes no record of the diagnostic log along", () => {
    const file = torn("core.log");
    const sink = createSink({ dir: dirname(file), role: "core", now: Date.now });
    sink.append('{"msg":"first"}\n'); sink.append('{"msg":"second"}\n');
    assert.equal(readFileSync(file, "utf8"), `${TORN}\n{"msg":"first"}\n{"msg":"second"}\n`);
  });
});
