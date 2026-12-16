import assert from "node:assert/strict";
import { rmSync } from "node:fs";
import { mkdir, mkdtemp, rm, truncate, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test, type TestContext } from "node:test";
import { inspectFinalLogs, scanFiles } from "./fixtures/import-ssh-inspection.ts";

async function temporary(t: TestContext) {
  const home = await mkdtemp(join(tmpdir(), "ssh logs-"));
  t.after(() => rm(home, { recursive: true, force: true }));
  return { home, logs: join(home, "logs") };
}

test("SSH inspection awaits the tested supervisor and includes every final log and sidecar", async t => {
  const { home, logs } = await temporary(t);
  const bin = join(home, "tested CLI");
  const seen: string[] = [];
  await mkdir(logs);
  const journal = join(logs, "core.log.writer-lock-journal");
  await writeFile(journal, "in progress");
  let stopped = false;
  const confirmed = await inspectFinalLogs(bin, home, text => {
    assert.ok(stopped, "the writer is still active");
    seen.push(text);
  }, async (file, args) => {
    assert.equal(file, bin);
    assert.deepEqual(args, ["--json", "--home", home, "daemon", "stop", "--budget-ms", "5000"]);
    await rm(journal);
    await mkdir(join(logs, "nested"));
    await writeFile(join(logs, "nested", "core.log.1"), "rotated");
    await writeFile(join(logs, "core.log"), "last entry");
    await writeFile(journal, "retained journal");
    stopped = true;
    return JSON.stringify({ wasRunning: true, stopped: true });
  });
  assert.equal(confirmed, true);
  assert.deepEqual(seen.sort(), ["last entry", "retained journal", "rotated"]);
});

test("SSH inspection refuses missing or incomplete stop evidence before reading logs", async t => {
  const { home, logs } = await temporary(t);
  await mkdir(logs);
  await writeFile(join(logs, "core.log"), "active");
  let checked = false;
  for (const result of [{}, { stopped: true, wasRunning: false }, { stopped: false, wasRunning: true },
    { stopped: "true", wasRunning: true }, { stopped: true, wasRunning: 1 }]) {
    await assert.rejects(inspectFinalLogs("fixture", home, () => { checked = true; }, async () => JSON.stringify(result)),
      /confirmed supervisor stop/);
  }
  const failure = new Error("could not stop fixture");
  await assert.rejects(inspectFinalLogs("fixture", home, () => { checked = true; }, async () => { throw failure; }),
    error => error === failure);
  await assert.rejects(inspectFinalLogs("fixture", home, () => { checked = true; }, async () => "invalid"), SyntaxError);
  assert.equal(checked, false);
});

test("SSH inspection propagates missing files and rejected final content", async t => {
  const { home, logs } = await temporary(t);
  const stopped = async () => JSON.stringify({ wasRunning: true, stopped: true });
  await assert.rejects(inspectFinalLogs("fixture", home, () => {}, stopped), { code: "ENOENT" });
  await mkdir(logs);
  await writeFile(join(logs, "core.log.writer-lock-journal"), "inspect this too");
  const failure = new Error("rejected final entry");
  await assert.rejects(inspectFinalLogs("fixture", home, text => {
    assert.equal(text, "inspect this too");
    throw failure;
  }, stopped), error => error === failure);
});

test("SSH scan shares its byte limit across levels and accepts exactly the limit", async t => {
  const { logs } = await temporary(t);
  await mkdir(join(logs, "nested"), { recursive: true });
  await writeFile(join(logs, "nested", "one"), "ab");
  await writeFile(join(logs, "two"), "ü");
  const seen: string[] = [];
  await scanFiles(logs, text => seen.push(text), 4);
  assert.deepEqual(seen.sort(), ["ab", "ü"]);
  await assert.rejects(scanFiles(logs, () => {}, 3), /bounded source\/log leak scan/);
  await truncate(join(logs, "two"), 16 * 1024 * 1024 + 1);
  await assert.rejects(scanFiles(logs, () => {}), /bounded source\/log leak scan/);
});

test("SSH scan still rejects an entry that disappears after directory listing", async t => {
  const { home, logs } = await temporary(t);
  await mkdir(logs);
  const files = ["core", "worker"].map(role => join(logs, role + ".log.writer-lock-journal"));
  for (const file of files) await writeFile(file, "temporary");
  let inspected = 0;
  await assert.rejects(inspectFinalLogs("fixture", home, () => {
    inspected++;
    // Remove both, so the second entry is absent regardless of directory order.
    for (const file of files) rmSync(file);
  }, async () => JSON.stringify({ wasRunning: true, stopped: true })), { code: "ENOENT" });
  assert.equal(inspected, 1);
});
