import { after, describe, it } from "node:test";
import assert from "node:assert/strict";
import { mkdirSync, readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { defaults } from "@plur1bus/config-schema";
import type { JournalLine } from "@plur1bus/rpc-schema";
import { createAgentRegistry } from "../src/agents.ts";
import { appendJournalLine } from "../src/journal.ts";
import { createLogger, type HarnessLogger } from "../src/logger.ts";
import { layout } from "../src/paths.ts";
import { startJournalReplay, type JournalReplayStatus } from "../src/replay.ts";
import { tempDir } from "./helpers/temp-dir.ts";
import { until } from "./helpers/until.ts";

const caller = { channel: "cli" as const, accountId: "h", userId: "u" };
const line = (n: number): JournalLine => ({ v: 1, id: `${String(n).padStart(8, "0")}-1111-4111-8111-111111111111`, at: 1, agentId: "bernd", sessionKey: "s1", caller, messages: [{ role: "user", content: `line ${n}` }] });
const ok = () => ({ id: "x", acceptedAt: 1, done: Promise.resolve({ stored: 1, skipped: 0 }), abort() {} });

const loggers: HarnessLogger[] = [];
function setup(lines: number) {
  const l = layout(tempDir("p1b-replay-")); mkdirSync(l.journal, { recursive: true });
  const cfg = defaults(); cfg.agents.bernd = {}; const agents = createAgentRegistry(cfg, l); agents.scaffold("bernd");
  const logger = createLogger({ file: l.logFile("core"), level: "debug", role: "core" }); loggers.push(logger);
  for (let i = 1; i <= lines; i++) appendJournalLine(l.journal, line(i));
  return { l, agents, logger };
}

describe("startJournalReplay", () => {
  after(() => Promise.all(loggers.splice(0).map((lg) => lg.close())));

  it("an empty journal is done at once with zeros", async () => {
    const { l, agents, logger } = setup(0); let seen: JournalReplayStatus | null = null;
    const r = startJournalReplay({ dir: l.journal, agents, engine: { capture: () => { throw new Error("no capture expected"); } } as any, logger, clock: () => 7, signal: new AbortController().signal, onDone: (s) => { seen = s; } });
    assert.deepEqual(r.status(), { state: "done", replayed: 0, pendingRemoval: 0, kept: 0, passes: 0, startedAt: 7, finishedAt: 7 });
    assert.deepEqual(seen, r.status());
    await r.done;
  });

  it("finishes with one incomplete line and only retries it on a new replay", async () => {
    const { l, agents, logger } = setup(2);
    const calls: string[] = [];
    const engine = {
      capture({ runId }: { runId: string }) {
        calls.push(runId);
        if (calls.length > 1) return ok();
        return { ...ok(), done: Promise.resolve({ stored: 0, skipped: 1, reason: "capture-incomplete" }) };
      },
    };
    const start = () => startJournalReplay({
      dir: l.journal, agents, engine: engine as any, logger, clock: () => 7,
      signal: new AbortController().signal, parallelAgents: true,
    });
    const first = start();
    await first.done;
    assert.deepEqual(first.status(), { state: "done", passes: 1, replayed: 1, kept: 1,
      pendingRemoval: 0, startedAt: 7, finishedAt: 7 });
    assert.deepEqual(calls, ["journal:" + line(1).id, "journal:" + line(2).id]);
    assert.deepEqual(readdirSync(l.journal), ["bernd.jsonl"]);
    assert.equal(readFileSync(join(l.journal, "bernd.jsonl"), "utf8"), JSON.stringify(line(1)) + "\n");

    const retry = start();
    await retry.done;
    assert.deepEqual(retry.status(), { state: "done", passes: 1, replayed: 1, kept: 0,
      pendingRemoval: 0, startedAt: 7, finishedAt: 7 });
    assert.deepEqual(calls, ["journal:" + line(1).id, "journal:" + line(2).id, "journal:" + line(1).id]);
    assert.deepEqual(readdirSync(l.journal), []);
  });

  it("keeps one in-flight line in the replay file until the capture finishes", async () => {
    const { l, agents, logger } = setup(1);
    const started = Promise.withResolvers<void>(), finish = Promise.withResolvers<void>();
    const engine = { capture() {
      started.resolve();
      return { ...ok(), done: finish.promise.then(() => ({ stored: 1, skipped: 0 })) };
    } };
    const run = startJournalReplay({
      dir: l.journal, agents, engine: engine as any, logger, clock: () => 7,
      signal: new AbortController().signal, parallelAgents: true,
    });
    try {
      await Promise.race([started.promise, run.done]);
      assert.equal(run.status().state, "replaying");
      const file = "bernd.jsonl.replaying-" + process.pid;
      assert.deepEqual(readdirSync(l.journal), [file]);
      assert.equal(readFileSync(join(l.journal, file), "utf8"), JSON.stringify(line(1)) + "\n");
    } finally {
      finish.resolve();
      await run.done;
    }
    assert.deepEqual(run.status(), { state: "done", passes: 1, replayed: 1, kept: 0,
      pendingRemoval: 0, startedAt: 7, finishedAt: 7 });
    assert.deepEqual(readdirSync(l.journal), []);
  });

  it("reports replaying with live progress, then done with the drain's counts", async () => {
    const { l, agents, logger } = setup(3);
    let release!: () => void; const gate = new Promise<void>((res) => { release = res; });
    let calls = 0;
    const engine = { capture: () => { calls += 1; return calls === 2 ? { ...ok(), done: gate.then(() => ({ stored: 1, skipped: 0 })) } : ok(); } } as any;
    let t = 10; let seen: JournalReplayStatus | null = null;
    const r = startJournalReplay({ dir: l.journal, agents, engine, logger, clock: () => t, signal: new AbortController().signal, onDone: (s) => { seen = s; } });
    assert.equal(r.status().state, "replaying"); assert.equal(r.status().startedAt, 10); assert.equal(r.status().finishedAt, null);
    await until(() => calls >= 2, "the second capture", { run: r.done });
    assert.equal(r.status().replayed, 1, "a replayed line counts before the pass ends");
    assert.equal(r.status().pendingRemoval, 1, "and stays in the replaying file until the file is finished");
    t = 20; release(); await r.done;
    assert.deepEqual(r.status(), { state: "done", replayed: 3, pendingRemoval: 0, kept: 0, passes: 1, startedAt: 10, finishedAt: 20 });
    assert.deepEqual(seen, r.status());
  });

  it("is aborted by the signal between lines and keeps the rest", async () => {
    const { l, agents, logger } = setup(4);
    const ac = new AbortController();
    const engine = { capture: () => { ac.abort(); return ok(); } } as any;
    const r = startJournalReplay({ dir: l.journal, agents, engine, logger, clock: () => 1, signal: ac.signal });
    await r.done;
    assert.deepEqual({ ...r.status(), startedAt: 0, finishedAt: 0 }, { state: "aborted", replayed: 1, pendingRemoval: 0, kept: 3, passes: 1, startedAt: 0, finishedAt: 0 });
    assert.equal(readFileSync(join(l.journal, "bernd.jsonl"), "utf8").trim().split("\n").length, 3);
  });

  it("a replay that throws is failed and done still resolves", async () => {
    const { l, agents, logger } = setup(1);
    // The journal path is a file: listing it throws.
    const r = startJournalReplay({ dir: join(l.journal, "bernd.jsonl"), agents, engine: { capture: ok } as any, logger, clock: () => 1, signal: new AbortController().signal });
    await r.done;
    assert.equal(r.status().state, "failed"); assert.equal(r.status().finishedAt, 1);
  });

  it("a stop after the last line was handled is done, not aborted", async () => {
    const { l, agents, logger } = setup(2);
    const ac = new AbortController(); let calls = 0;
    const engine = { capture: () => { calls += 1; if (calls === 2) ac.abort(); return ok(); } } as any;
    const r = startJournalReplay({ dir: l.journal, agents, engine, logger, clock: () => 1, signal: ac.signal });
    await r.done;
    assert.equal(r.status().state, "done"); assert.equal(r.status().replayed, 2);
  });

  // H3B-R2 / review I2, M4: a stop that gave up waiting leaves the file in progress exactly as it is.
  it("abandon() makes it aborted at once, silent, and leaves the replaying file untouched", async () => {
    const { l, agents, logger } = setup(3);
    let release!: () => void; const gate = new Promise<void>((res) => { release = res; });
    const ac = new AbortController(); let calls = 0;
    const engine = { capture: () => { calls += 1; return calls === 2 ? { ...ok(), done: gate.then(() => ({ stored: 1, skipped: 0 })) } : ok(); } } as any;
    let onDone = 0;
    const r = startJournalReplay({ dir: l.journal, agents, engine, logger, clock: () => 5, signal: ac.signal, onDone: () => { onDone += 1; } });
    await until(() => calls >= 2, "the second capture", { run: r.done });
    const files = readdirSync(l.journal); assert.equal(files.length, 1); assert.match(files[0]!, /^bernd\.jsonl\.replaying-\d+$/);
    const content = readFileSync(join(l.journal, files[0]!), "utf8");
    ac.abort(); r.abandon();
    assert.deepEqual(r.status(), { state: "aborted", replayed: 0, pendingRemoval: 0, kept: 0, passes: 0, startedAt: 5, finishedAt: 5 }, "the replayed line stays in the file, so it has not left the journal");
    const logSize = statSync(l.logFile("core")).size;
    release(); await r.done;
    assert.deepEqual(readdirSync(l.journal), files, "no append-back, no delete");
    assert.equal(readFileSync(join(l.journal, files[0]!), "utf8"), content);
    assert.equal(calls, 2, "no capture after the abort");
    assert.equal(statSync(l.logFile("core")).size, logSize, "nothing logged");
    assert.equal(r.status().state, "aborted"); assert.equal(onDone, 0);
  });
});
