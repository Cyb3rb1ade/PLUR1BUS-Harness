import { after, describe, it } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { chmodSync, existsSync, readdirSync, readFileSync, renameSync, writeFileSync, mkdirSync } from "node:fs";
import { join } from "node:path";
import { defaults } from "@plur1bus/config-schema";
import type { JournalLine } from "@plur1bus/rpc-schema";
import { createAgentRegistry } from "../src/agents.ts";
import { appendJournalLine, drainJournal, JOURNAL_BACKLOG_MAX_BYTES, journalBacklog, replayJournal } from "../src/journal.ts";
import { createLogger, type HarnessLogger } from "../src/logger.ts";
import { layout } from "../src/paths.ts";
import { callerToPrincipal } from "../src/principal.ts";
import { tempDir } from "./helpers/temp-dir.ts";

const caller = { channel: "cli" as const, accountId: "h", userId: "u" };
// messages must type as JournalLine's non-empty tuple, not a plain array, for strict tsc.
const line = (id: string, content: string): JournalLine => ({ v: 1, id, at: 1, agentId: "bernd", sessionKey: "s1", caller, messages: [{ role: "user", content }] });

const loggers: HarnessLogger[] = [];
const newLogger = (file: string): HarnessLogger => { const lg = createLogger({ file, level: "debug", role: "core" }); loggers.push(lg); return lg; };
// Before helpers/temp-dir.ts removes the homes (a describe's `after` runs ahead of the file-level one).
function closeLoggers(): Promise<unknown> { return Promise.all(loggers.splice(0).map((lg) => lg.close())); }

function setup() {
  const l = layout(tempDir("p1b-journal-")); mkdirSync(l.journal, { recursive: true });
  const cfg = defaults(); cfg.agents.bernd = {}; const agents = createAgentRegistry(cfg, l); agents.scaffold("bernd");
  const logger = newLogger(l.logFile("core"));
  return { l, agents, logger };
}

describe("journal", () => {
  after(closeLoggers);
  it("replays complete lines and keeps a torn tail", async () => {
    const { l, agents, logger } = setup();
    appendJournalLine(l.journal, line("11111111-1111-4111-8111-111111111111", "one"));
    appendJournalLine(l.journal, line("22222222-2222-4222-8222-222222222222", "two"));
    writeFileSync(join(l.journal, "bernd.jsonl"), '{"v":1,"id":"33333333-3333-4333-8333-3', { flag: "a" });
    const captured: string[] = [];
    const engine = { capture: (t: any) => { captured.push(t.messages[0].content); return { id: "x", acceptedAt: 1, done: Promise.resolve({ stored: 1, skipped: 0 }), abort() {} }; } } as any;
    const warnings: string[] = [];
    const origWarn = logger.warn; logger.warn = (m, f) => { warnings.push(m); origWarn(m, f); };
    const r = await replayJournal({ dir: l.journal, agents, engine, logger, clock: () => 1 });
    assert.deepEqual(r, { replayed: 2, kept: 1 });
    assert.deepEqual(captured, ["one", "two"]);
    // Round 2 fix: a kept torn tail always gets its own trailing "\n" back, so a later CLI append can never glue onto it.
    assert.equal(readFileSync(join(l.journal, "bernd.jsonl"), "utf8"), '{"v":1,"id":"33333333-3333-4333-8333-3\n');
    assert.ok(warnings.some((w) => /torn|unparseable/.test(w)));
  });

  it("keeps a line whose capture failed, and a line for an unregistered agent, with a reason in the log", async () => {
    const { l, agents, logger } = setup();
    appendJournalLine(l.journal, line("11111111-1111-4111-8111-111111111111", "fails"));
    appendJournalLine(l.journal, { ...line("22222222-2222-4222-8222-222222222222", "ghost"), agentId: "ghost" });
    const engine = { capture: () => ({ id: "x", acceptedAt: 1, done: Promise.resolve({ stored: 0, skipped: 1, reason: "engine-closed" }), abort() {} }) } as any;
    const r = await replayJournal({ dir: l.journal, agents, engine, logger, clock: () => 1 });
    assert.deepEqual(r, { replayed: 0, kept: 2 });
    assert.equal(readFileSync(join(l.journal, "bernd.jsonl"), "utf8").trim().split("\n").length, 1);
    assert.equal(readFileSync(join(l.journal, "ghost.jsonl"), "utf8").trim().split("\n").length, 1);
  });

  it("replays two Rust agent files concurrently without reordering a single agent's lines", async () => {
    const { l, logger } = setup();
    const cfg = defaults();
    cfg.agents = { anna: {}, bernd: {} };
    const agents = createAgentRegistry(cfg, l);
    agents.scaffold("anna");
    agents.scaffold("bernd");
    appendJournalLine(l.journal, { ...line("11111111-1111-4111-8111-111111111111", "anna"), agentId: "anna" });
    appendJournalLine(l.journal, line("22222222-2222-4222-8222-222222222222", "first"));
    appendJournalLine(l.journal, line("33333333-3333-4333-8333-333333333333", "second"));
    const seen: string[] = [];
    let release!: () => void;
    const hold = new Promise<void>(resolve => { release = resolve; });
    const engine = { capture: (turn: any) => {
      const content: string = turn.messages[0].content;
      seen.push(content);
      const done = (content === "first" ? hold : Promise.resolve()).then(() => ({ stored: 1, skipped: 0 }));
      return { id: "x", acceptedAt: 1, done, abort() {} };
    } } as any;
    const done = drainJournal({ dir: l.journal, agents, engine, logger, clock: () => 1, parallelAgents: true });
    try {
      await new Promise<void>(resolve => setImmediate(resolve));
      assert.deepEqual(seen.slice().sort(), ["anna", "first"]);
    } finally {
      release();
      await done;
    }
    assert.deepEqual(await done, { replayed: 3, kept: 0, passes: 1 });
    assert.equal(seen.at(-1), "second");
  });

  it("a failing worker does not end the parallel pass while the other agent is still replaying", async () => {
    const { l, logger } = setup();
    const cfg = defaults();
    cfg.agents = { anna: {}, bernd: {} };
    const agents = createAgentRegistry(cfg, l);
    agents.scaffold("anna");
    agents.scaffold("bernd");
    appendJournalLine(l.journal, { ...line("11111111-1111-4111-8111-111111111111", "anna"), agentId: "anna" });
    appendJournalLine(l.journal, line("22222222-2222-4222-8222-222222222222", "first"));
    appendJournalLine(l.journal, line("33333333-3333-4333-8333-333333333333", "second"));
    // A leftover under the name this process would rename anna's file to: the pass skips the file and says so.
    mkdirSync(join(l.journal, `anna.jsonl.replaying-${process.pid}`, "kept"), { recursive: true });
    const seen: string[] = [];
    const engine = { capture: (turn: any) => {
      const content: string = turn.messages[0].content;
      seen.push(content);
      const done = new Promise<void>(resolve => setTimeout(resolve, content === "first" ? 50 : 0)).then(() => ({ stored: 1, skipped: 0 }));
      return { id: "x", acceptedAt: 1, done, abort() {} };
    } } as any;
    const broken = Object.assign(Object.create(logger), { warn(message: string, fields?: unknown) {
      // Only the regular pass's "already exists" skip: the recovery pass before it reports the leftover its own way.
      if (/already exists/.test(String((fields as { err?: Error } | undefined)?.err?.message))) throw new Error("log sink down");
      logger.warn(message, fields as never);
    } });
    await assert.rejects(replayJournal({ dir: l.journal, agents, engine, logger: broken, clock: () => 1, parallelAgents: true }), /log sink down/);
    // The other worker finished its agent before the failure surfaced: nothing is still running behind the caller's back.
    assert.deepEqual(seen, ["first", "second"]);
    assert.equal(existsSync(join(l.journal, `bernd.jsonl.replaying-${process.pid}`)), false);
  });

  // R20.1: "handled" is decided by { reason, stored, skipped } alone, never a regex on the reason text.
  describe("R20.1: handled rule", () => {
    it("keeps a line whose capture resolves {stored:0, skipped:0}", async () => {
      const { l, agents, logger } = setup();
      appendJournalLine(l.journal, line("11111111-1111-4111-8111-111111111111", "zero"));
      const engine = { capture: () => ({ id: "x", acceptedAt: 1, done: Promise.resolve({ stored: 0, skipped: 0 }), abort() {} }) } as any;
      const r = await replayJournal({ dir: l.journal, agents, engine, logger, clock: () => 1 });
      assert.deepEqual(r, { replayed: 0, kept: 1 });
      assert.equal(readFileSync(join(l.journal, "bernd.jsonl"), "utf8").trim().split("\n").length, 1);
    });

    it("keeps a line whose capture resolves {stored:0, skipped:1, reason:\"not_captured\"}", async () => {
      const { l, agents, logger } = setup();
      appendJournalLine(l.journal, line("11111111-1111-4111-8111-111111111111", "notcaptured"));
      const engine = { capture: () => ({ id: "x", acceptedAt: 1, done: Promise.resolve({ stored: 0, skipped: 1, reason: "not_captured" }), abort() {} }) } as any;
      const r = await replayJournal({ dir: l.journal, agents, engine, logger, clock: () => 1 });
      assert.deepEqual(r, { replayed: 0, kept: 1 });
      assert.equal(readFileSync(join(l.journal, "bernd.jsonl"), "utf8").trim().split("\n").length, 1);
    });

    it("removes a line whose capture resolves {stored:0, skipped:1} with no reason (dedup)", async () => {
      const { l, agents, logger } = setup();
      appendJournalLine(l.journal, line("11111111-1111-4111-8111-111111111111", "dedup"));
      const engine = { capture: () => ({ id: "x", acceptedAt: 1, done: Promise.resolve({ stored: 0, skipped: 1 }), abort() {} }) } as any;
      const r = await replayJournal({ dir: l.journal, agents, engine, logger, clock: () => 1 });
      assert.deepEqual(r, { replayed: 1, kept: 0 });
      assert.equal(existsSync(join(l.journal, "bernd.jsonl")) && readFileSync(join(l.journal, "bernd.jsonl"), "utf8").length > 0, false);
    });

    it("keeps a line whose capture's done rejects, and replay continues with the next line and the next file", async () => {
      const { l, agents, logger } = setup();
      appendJournalLine(l.journal, line("11111111-1111-4111-8111-111111111111", "boom"));
      appendJournalLine(l.journal, line("22222222-2222-4222-8222-222222222222", "after-boom"));
      appendJournalLine(l.journal, { ...line("33333333-3333-4333-8333-333333333333", "other-file"), agentId: "otherbernd" });
      const cfg2 = defaults(); cfg2.agents.bernd = {}; cfg2.agents.otherbernd = {};
      const agents2 = createAgentRegistry(cfg2, l); agents2.scaffold("bernd"); agents2.scaffold("otherbernd");
      const captured: string[] = [];
      let calls = 0;
      const engine = {
        capture: (t: any) => {
          calls += 1;
          captured.push(t.messages[0].content);
          if (t.messages[0].content === "boom") return { id: "x", acceptedAt: 1, done: Promise.reject(new Error("engine down")), abort() {} };
          return { id: "x", acceptedAt: 1, done: Promise.resolve({ stored: 1, skipped: 0 }), abort() {} };
        },
      } as any;
      const r = await replayJournal({ dir: l.journal, agents: agents2, engine, logger, clock: () => 1 });
      assert.equal(calls, 3, "capture was attempted for all three lines despite the rejection");
      assert.deepEqual(captured.sort(), ["after-boom", "boom", "other-file"]);
      assert.deepEqual(r, { replayed: 2, kept: 1 });
      assert.equal(readFileSync(join(l.journal, "bernd.jsonl"), "utf8").trim().split("\n").length, 1);
      assert.equal(existsSync(join(l.journal, "otherbernd.jsonl")) && readFileSync(join(l.journal, "otherbernd.jsonl"), "utf8").length > 0, false);
    });
  });

  // R20.2: replay never loses a line the CLI appends while it is running.
  describe("R20.2: concurrent append safety", () => {
    it("keeps a line appended to <agent>.jsonl by the engine mid-replay", async () => {
      const { l, agents, logger } = setup();
      appendJournalLine(l.journal, line("11111111-1111-4111-8111-111111111111", "one"));
      appendJournalLine(l.journal, line("22222222-2222-4222-8222-222222222222", "two"));
      const appended = line("33333333-3333-4333-8333-333333333333", "concurrent");
      let firstCall = true;
      const engine = {
        capture: (t: any) => {
          if (firstCall) { firstCall = false; appendJournalLine(l.journal, appended); } // simulates the CLI writing while <agent>.jsonl is renamed away
          return { id: "x", acceptedAt: 1, done: Promise.resolve({ stored: 1, skipped: 0 }), abort() {} };
        },
      } as any;
      const r = await replayJournal({ dir: l.journal, agents, engine, logger, clock: () => 1 });
      assert.deepEqual(r, { replayed: 2, kept: 0 });
      assert.equal(readFileSync(join(l.journal, "bernd.jsonl"), "utf8"), `${JSON.stringify(appended)}\n`);
    });

    it("recovers a leftover *.jsonl.replaying-* file from a crashed prior replay before the regular scan", async () => {
      const { l, agents, logger } = setup();
      const leftover = line("11111111-1111-4111-8111-111111111111", "leftover");
      writeFileSync(join(l.journal, "bernd.jsonl.replaying-99999"), `${JSON.stringify(leftover)}\n`, { mode: 0o600 });
      const captured: string[] = [];
      const engine = { capture: (t: any) => { captured.push(t.messages[0].content); return { id: "x", acceptedAt: 1, done: Promise.resolve({ stored: 1, skipped: 0 }), abort() {} }; } } as any;
      const r = await replayJournal({ dir: l.journal, agents, engine, logger, clock: () => 1 });
      assert.deepEqual(captured, ["leftover"]);
      assert.equal(r.replayed, 1);
      assert.equal(readdirSync(l.journal).some((f) => f.includes(".replaying-")), false, "leftover replaying file was cleaned up");
    });
  });

  // R20.3 + R20.4: a complete, valid last line with no trailing newline is replayed; CRLF is tolerated.
  describe("R20.3 and R20.4: tail and CRLF handling", () => {
    it("replays a complete valid last line that has no trailing newline", async () => {
      const { l, agents, logger } = setup();
      const only = line("11111111-1111-4111-8111-111111111111", "no-newline-tail");
      writeFileSync(join(l.journal, "bernd.jsonl"), JSON.stringify(only), { mode: 0o600 }); // no trailing "\n"
      const captured: string[] = [];
      const engine = { capture: (t: any) => { captured.push(t.messages[0].content); return { id: "x", acceptedAt: 1, done: Promise.resolve({ stored: 1, skipped: 0 }), abort() {} }; } } as any;
      const r = await replayJournal({ dir: l.journal, agents, engine, logger, clock: () => 1 });
      assert.deepEqual(captured, ["no-newline-tail"]);
      assert.deepEqual(r, { replayed: 1, kept: 0 });
      assert.equal(existsSync(join(l.journal, "bernd.jsonl")) && readFileSync(join(l.journal, "bernd.jsonl"), "utf8").length > 0, false);
    });

    it("keeps an unparseable last line with no trailing newline as a torn tail (not replayed)", async () => {
      const { l, agents, logger } = setup();
      writeFileSync(join(l.journal, "bernd.jsonl"), '{"v":1,"id":"not-json', { mode: 0o600 });
      const engine = { capture: () => { throw new Error("must not be called"); } } as any;
      const r = await replayJournal({ dir: l.journal, agents, engine, logger, clock: () => 1 });
      assert.deepEqual(r, { replayed: 0, kept: 1 });
      // Round 2 fix: the torn fragment comes back with a trailing "\n" — a complete, unparseable line, not a
      // dangling one a future append could glue onto.
      assert.equal(readFileSync(join(l.journal, "bernd.jsonl"), "utf8"), '{"v":1,"id":"not-json\n');
    });

    it("a torn tail written back does not swallow a later CLI append (round 2)", async () => {
      const { l, agents, logger } = setup();
      writeFileSync(join(l.journal, "bernd.jsonl"), '{"v":1,"id":"not-json', { mode: 0o600 }); // no trailing newline: torn
      const noCapture = { capture: () => { throw new Error("must not be called"); } } as any;
      const first = await replayJournal({ dir: l.journal, agents, engine: noCapture, logger, clock: () => 1 });
      assert.deepEqual(first, { replayed: 0, kept: 1 });
      assert.equal(readFileSync(join(l.journal, "bernd.jsonl"), "utf8"), '{"v":1,"id":"not-json\n');

      const fresh = line("22222222-2222-4222-8222-222222222222", "after-torn-tail");
      appendJournalLine(l.journal, fresh); // the CLI writing a new line after the kept fragment
      assert.equal(readFileSync(join(l.journal, "bernd.jsonl"), "utf8"), `{"v":1,"id":"not-json\n${JSON.stringify(fresh)}\n`, "the new line must be on its own line, not glued to the fragment");

      const captured: string[] = [];
      const capturing = { capture: (t: any) => { captured.push(t.messages[0].content); return { id: "x", acceptedAt: 1, done: Promise.resolve({ stored: 1, skipped: 0 }), abort() {} }; } } as any;
      const second = await replayJournal({ dir: l.journal, agents, engine: capturing, logger, clock: () => 1 });
      assert.deepEqual(captured, ["after-torn-tail"], "the new line is captured cleanly, not glued to the fragment");
      assert.deepEqual(second, { replayed: 1, kept: 1 });
      assert.equal(readFileSync(join(l.journal, "bernd.jsonl"), "utf8"), '{"v":1,"id":"not-json\n', "the fragment is still kept, unchanged");
    });

    it("strips a trailing \\r before parsing (CRLF line endings)", async () => {
      const { l, agents, logger } = setup();
      const one = line("11111111-1111-4111-8111-111111111111", "crlf-one");
      const two = line("22222222-2222-4222-8222-222222222222", "crlf-two");
      writeFileSync(join(l.journal, "bernd.jsonl"), `${JSON.stringify(one)}\r\n${JSON.stringify(two)}\r\n`, { mode: 0o600 });
      const captured: string[] = [];
      const engine = { capture: (t: any) => { captured.push(t.messages[0].content); return { id: "x", acceptedAt: 1, done: Promise.resolve({ stored: 1, skipped: 0 }), abort() {} }; } } as any;
      const r = await replayJournal({ dir: l.journal, agents, engine, logger, clock: () => 1 });
      assert.deepEqual(captured, ["crlf-one", "crlf-two"]);
      assert.deepEqual(r, { replayed: 2, kept: 0 });
    });
  });

  // Round 2, finding 1: a per-file rename failure (e.g. Windows EBUSY/EPERM while the CLI holds the file
  // open) must never abort replay of the other files. Reproduced on Linux by pre-creating a directory at the
  // exact path `renameSync` would target (`<agent>.jsonl.replaying-<pid>`, using this test process's own
  // pid, since replay runs in the same process): `renameSync` onto an existing directory fails with EISDIR
  // — a plain, non-ENOENT error, the same shape a locked-file error would have. This avoids adding a
  // test-only rename-injection seam to replayJournal's production signature.
  describe("round 2, finding 1: per-file isolation on a rename failure", () => {
    it("skips a file whose rename fails and still replays another agent's file", async () => {
      const l = layout(tempDir("p1b-journal-")); mkdirSync(l.journal, { recursive: true });
      const cfg = defaults(); cfg.agents.bad = {}; cfg.agents.good = {};
      const agents = createAgentRegistry(cfg, l); agents.scaffold("bad"); agents.scaffold("good");
      const logger = newLogger(l.logFile("core"));
      appendJournalLine(l.journal, { ...line("11111111-1111-4111-8111-111111111111", "bad-content"), agentId: "bad" });
      appendJournalLine(l.journal, { ...line("22222222-2222-4222-8222-222222222222", "good-content"), agentId: "good" });
      mkdirSync(join(l.journal, `bad.jsonl.replaying-${process.pid}`)); // blocks renameSync onto this exact path with EISDIR
      const warnings: string[] = [];
      const origWarn = logger.warn; logger.warn = (m, f) => { warnings.push(m); origWarn(m, f); };
      const captured: string[] = [];
      const engine = { capture: (t: any) => { captured.push(t.messages[0].content); return { id: "x", acceptedAt: 1, done: Promise.resolve({ stored: 1, skipped: 0 }), abort() {} }; } } as any;
      const r = await replayJournal({ dir: l.journal, agents, engine, logger, clock: () => 1 });
      assert.deepEqual(captured, ["good-content"], "capture was never attempted for the file whose rename failed");
      assert.equal(r.replayed, 1);
      assert.ok(r.kept >= 1, "the skipped file's line is counted as kept on a best-effort basis");
      assert.ok(warnings.some((w) => w === "journal: file skipped this start"));
      // bad.jsonl itself is left untouched (never renamed away) so it is retried on the next startup.
      assert.equal(readFileSync(join(l.journal, "bad.jsonl"), "utf8").includes("bad-content"), true);
      assert.equal(existsSync(join(l.journal, "good.jsonl")) && readFileSync(join(l.journal, "good.jsonl"), "utf8").length > 0, false);
    });
  });

  describe("Task 15 (E4): runId, duplicate-turn, backlog", () => {
    it("replay passes the line id as runId, the same across restarts and a partially replayed file", async () => {
      const { l, agents, logger } = setup();
      const a = line("11111111-1111-4111-8111-111111111111", "kept once");
      const b = line("22222222-2222-4222-8222-222222222222", "never handled");
      appendJournalLine(l.journal, a); appendJournalLine(l.journal, b);
      const runIds: string[] = [];
      // Every capture is refused, so both lines are kept and replayed again by the next "start".
      const engine = { capture: (t: any) => { runIds.push(t.runId); return { id: "x", acceptedAt: 1, done: Promise.resolve({ stored: 0, skipped: 1, reason: "engine-closed" }), abort() {} }; } } as any;
      await replayJournal({ dir: l.journal, agents, engine, logger, clock: () => 1 });
      await replayJournal({ dir: l.journal, agents, engine, logger, clock: () => 1 });
      // A core killed mid-replay leaves `<agent>.jsonl.replaying-<pid>`: its lines keep their ids, so their runIds too.
      renameSync(join(l.journal, "bernd.jsonl"), join(l.journal, "bernd.jsonl.replaying-4242"));
      await replayJournal({ dir: l.journal, agents, engine, logger, clock: () => 1 });
      const want = [`journal:${a.id}`, `journal:${b.id}`];
      // The third pass replays the recovered file, appends its kept lines back to bernd.jsonl, and the regular scan
      // then replays those too: four passes over the same two lines, every one with the same runIds.
      assert.deepEqual(runIds, [...want, ...want, ...want, ...want]);
    });

    it("a duplicate-turn result removes the line; any other reason keeps it", async () => {
      const { l, agents, logger } = setup();
      appendJournalLine(l.journal, line("11111111-1111-4111-8111-111111111111", "already captured"));
      appendJournalLine(l.journal, line("22222222-2222-4222-8222-222222222222", "incomplete"));
      const engine = { capture: (t: any) => ({ id: "x", acceptedAt: 1, done: Promise.resolve(t.messages[0].content === "already captured"
        ? { stored: 0, skipped: 1, reason: "duplicate-turn" } : { stored: 0, skipped: 1, reason: "capture-incomplete" }), abort() {} }) } as any;
      const r = await replayJournal({ dir: l.journal, agents, engine, logger, clock: () => 1 });
      assert.deepEqual(r, { replayed: 1, kept: 1 });
      const left = readFileSync(join(l.journal, "bernd.jsonl"), "utf8").trim().split("\n").map((x) => JSON.parse(x).messages[0].content);
      assert.deepEqual(left, ["incomplete"]);
    });

    it("journalBacklog counts lines across live and replaying files and reports the oldest at", () => {
      const { l } = setup();
      assert.deepEqual(journalBacklog(join(l.journal, "missing")), { entries: 0, oldestAt: null });
      assert.deepEqual(journalBacklog(l.journal), { entries: 0, oldestAt: null });
      appendJournalLine(l.journal, { ...line("11111111-1111-4111-8111-111111111111", "live"), at: 3000 });
      appendJournalLine(l.journal, { ...line("22222222-2222-4222-8222-222222222222", "other agent"), agentId: "anna", at: 2000 });
      // A replay in progress: the lines under `.replaying-<pid>` are still backlog.
      writeFileSync(join(l.journal, "bernd.jsonl.replaying-4242"), `${JSON.stringify({ ...line("33333333-3333-4333-8333-333333333333", "replaying"), at: 1000 })}\n${JSON.stringify({ ...line("44444444-4444-4444-8444-444444444444", "replaying 2"), at: 4000 })}\n`);
      // A torn tail (no newline yet) is not a complete line; a kept unparseable line counts but has no `at`.
      writeFileSync(join(l.journal, "anna.jsonl"), '{"v":1,"id":"5555\n{"v":1,"id":"6666', { flag: "a" });
      writeFileSync(join(l.journal, "notes.txt"), "not a journal\n");
      assert.deepEqual(journalBacklog(l.journal), { entries: 5, oldestAt: 1000 });
    });

    it("journalBacklog stops counting at 100 000 lines", () => {
      const { l } = setup();
      // Short (unparseable, still counted) lines, so the line bound is reached well before the byte bound.
      const one = `${JSON.stringify({ ...line("11111111-1111-4111-8111-111111111111", "x"), at: 7 })}\n`;
      // Deterministic proof of the bound (no wall clock): `anna` holds 60 001 lines, so the 100 000th line is line 39 999 of
      // `bernd`. Lines beyond it carry a smaller `at`; they are only seen if the scan runs on past the bound.
      const beyond = `${JSON.stringify({ ...line("99999999-9999-4999-8999-999999999999", "beyond the bound"), at: 1 })}\n`;
      writeFileSync(join(l.journal, "anna.jsonl"), one + "{}\n".repeat(60_000));
      writeFileSync(join(l.journal, "bernd.jsonl"), "{}\n".repeat(39_999) + beyond + "{}\n".repeat(20_000) + beyond);
      const b = journalBacklog(l.journal);
      assert.equal(b.entries, 100_000, "the count stops at the bound, not at the 120 002 lines on disk");
      assert.equal(b.oldestAt, 7, "no line past the bound was looked at");
    });

    it("journalBacklog stops reading at 8 MiB and counts only the complete lines before the cut", () => {
      const { l } = setup();
      const big = `${JSON.stringify({ ...line("11111111-1111-4111-8111-111111111111", "y".repeat(1000)), at: 9 })}\n`;
      const lines = Math.ceil((JOURNAL_BACKLOG_MAX_BYTES * 1.5) / big.length);
      writeFileSync(join(l.journal, "anna.jsonl"), big.repeat(lines));
      writeFileSync(join(l.journal, "bernd.jsonl"), big.repeat(10)); // after the cut: never read
      const b = journalBacklog(l.journal);
      assert.equal(b.entries, Math.floor(JOURNAL_BACKLOG_MAX_BYTES / big.length));
      assert.equal(b.oldestAt, 9);
    });
  });

  describe("I2: drainJournal", () => {
    it("replays a line appended while a pass is running, without a restart", async () => {
      const { l, agents, logger } = setup();
      appendJournalLine(l.journal, line("11111111-1111-4111-8111-111111111111", "first"));
      const captured: string[] = [];
      const engine = { capture: (t: any) => {
        captured.push(t.messages[0].content);
        // the CLI journals while the first pass is running: bernd.jsonl was already renamed away, so this lands in a fresh file
        if (captured.length === 1) appendJournalLine(l.journal, line("22222222-2222-4222-8222-222222222222", "during-replay"));
        return { id: "x", acceptedAt: 1, done: Promise.resolve({ stored: 1, skipped: 0 }), abort() {} };
      } } as any;
      const r = await drainJournal({ dir: l.journal, agents, engine, logger, clock: () => 1 });
      assert.deepEqual(captured, ["first", "during-replay"]);
      assert.deepEqual(r, { replayed: 2, kept: 0, passes: 2 });
      assert.equal(existsSync(join(l.journal, "bernd.jsonl")), false);
    });

    it("stops after one pass when only kept lines remain, and counts them as the backlog", async () => {
      const { l, agents, logger } = setup();
      appendJournalLine(l.journal, line("11111111-1111-4111-8111-111111111111", "refused"));
      let calls = 0;
      const engine = { capture: () => { calls += 1; return { id: "x", acceptedAt: 1, done: Promise.resolve({ stored: 0, skipped: 0, reason: "busy" }), abort() {} }; } } as any;
      const r = await drainJournal({ dir: l.journal, agents, engine, logger, clock: () => 1 });
      assert.deepEqual(r, { replayed: 0, kept: 1, passes: 1 });
      assert.equal(calls, 1, "a kept line is not retried within the same start unless new lines arrived");
    });

    it("is bounded by maxPasses when lines keep arriving", async () => {
      const { l, agents, logger } = setup();
      appendJournalLine(l.journal, line("11111111-1111-4111-8111-111111111111", "x"));
      let n = 0;
      const engine = { capture: () => {
        n += 1; appendJournalLine(l.journal, line(`${String(n).padStart(8, "0")}-2222-4222-8222-222222222222`, "more"));
        return { id: "x", acceptedAt: 1, done: Promise.resolve({ stored: 1, skipped: 0 }), abort() {} };
      } } as any;
      const r = await drainJournal({ dir: l.journal, agents, engine, logger, clock: () => 1 }, 3);
      assert.equal(r.passes, 3); assert.equal(r.replayed, 3); assert.equal(r.kept, 1, "the line appended during the last pass is the backlog");
    });
  });

  // B2 (2a-H3b): the core serves while the journal replays, and a stop aborts the replay between lines.
  describe("B2: abort signal", () => {
    const ids = (n: number) => `${String(n).padStart(8, "0")}-1111-4111-8111-111111111111`;

    it("an aborted signal keeps the rest of the file without calling capture", async () => {
      const { l, agents, logger } = setup();
      for (let i = 1; i <= 5; i++) appendJournalLine(l.journal, line(ids(i), `line ${i}`));
      const ac = new AbortController(); let calls = 0;
      const engine = { capture: () => { calls += 1; ac.abort(new Error("core stopping")); return { id: "x", acceptedAt: 1, done: Promise.resolve({ stored: 1, skipped: 0 }), abort() {} }; } } as any;
      const r = await replayJournal({ dir: l.journal, agents, engine, logger, clock: () => 1, signal: ac.signal });
      assert.equal(calls, 1, "no capture after the abort");
      assert.deepEqual(r, { replayed: 1, kept: 4 });
      const left = readFileSync(join(l.journal, "bernd.jsonl"), "utf8").trim().split("\n").map((x) => JSON.parse(x).messages[0].content);
      assert.deepEqual(left, ["line 2", "line 3", "line 4", "line 5"]);
      assert.deepEqual(readdirSync(l.journal).filter((f) => f.includes(".replaying-")), []);
    });

    it("renames no further file once aborted", async () => {
      const { l, logger } = setup();
      const cfg2 = defaults(); cfg2.agents.anna = {}; cfg2.agents.bernd = {};
      const agents2 = createAgentRegistry(cfg2, l); agents2.scaffold("anna"); agents2.scaffold("bernd");
      appendJournalLine(l.journal, { ...line(ids(1), "anna's"), agentId: "anna" });
      appendJournalLine(l.journal, line(ids(2), "bernd's"));
      const ac = new AbortController(); const captured: string[] = [];
      const engine = { capture: (t: any) => { captured.push(t.messages[0].content); ac.abort(); return { id: "x", acceptedAt: 1, done: Promise.resolve({ stored: 1, skipped: 0 }), abort() {} }; } } as any;
      const r = await replayJournal({ dir: l.journal, agents: agents2, engine, logger, clock: () => 1, signal: ac.signal });
      assert.equal(captured.length, 1); assert.equal(r.replayed, 1);
      assert.deepEqual(readdirSync(l.journal).sort(), [captured[0] === "anna's" ? "bernd.jsonl" : "anna.jsonl"], "the other file was left as it was");
    });

    it("drainJournal runs no further pass after abort", async () => {
      const { l, agents, logger } = setup();
      appendJournalLine(l.journal, line(ids(1), "first"));
      const ac = new AbortController(); let calls = 0;
      const engine = { capture: () => {
        calls += 1;
        // A line arrives during the pass (would earn a second pass), and the core stops.
        appendJournalLine(l.journal, line(ids(100 + calls), "during-replay")); ac.abort();
        return { id: "x", acceptedAt: 1, done: Promise.resolve({ stored: 1, skipped: 0 }), abort() {} };
      } } as any;
      const r = await drainJournal({ dir: l.journal, agents, engine, logger, clock: () => 1, signal: ac.signal });
      assert.equal(calls, 1);
      assert.deepEqual(r, { replayed: 1, kept: 1, passes: 1 });
    });
  });

  // ADR-012 §7: `personOf` names the person a line's writer acts as on a direct call (the core passes it with the Rust engine).
  describe("whose a line is", () => {
    const LOCAL = `user:v2:${createHash("sha256").update("local-owner").digest("hex")}`;
    const id = "11111111-1111-4111-8111-111111111111";
    const WINDOWS = process.platform === "win32" && "Windows does not tell Node who may write a file";
    /** Replays the journal of `l` once and returns the principals the engine was given. */
    async function replayed(s: ReturnType<typeof setup>, personOf?: Parameters<typeof replayJournal>[0]["personOf"]) {
      const principals: unknown[] = [];
      const engine = { capture: (t: any) => { principals.push(t.principal); return { id: "x", acceptedAt: 1, done: Promise.resolve({ stored: 1, skipped: 0 }), abort() {} }; } } as any;
      const r = await replayJournal({ dir: s.l.journal, agents: s.agents, engine, logger: s.logger, clock: () => 1, ...(personOf ? { personOf } : {}) });
      return { principals, r };
    }
    const ofCaller = (s: ReturnType<typeof setup>) => callerToPrincipal(caller, "bernd", s.agents.workspaceOf("bernd")!).principal;

    it("is the person the caller acts as; everything else stays the caller's", { skip: WINDOWS }, async () => {
      const s = setup(); appendJournalLine(s.l.journal, line(id, "one"));
      const asked: unknown[] = [];
      const { principals, r } = await replayed(s, async (c) => { asked.push(c); return "local-owner"; });
      assert.deepEqual(asked, [caller]);
      assert.deepEqual(principals, [{ ...ofCaller(s), user: LOCAL }]);
      assert.deepEqual(r, { replayed: 1, kept: 0 });
    });

    it("is the caller where nobody is named, and without the option (the Node engine)", async () => {
      for (const personOf of [async () => null, undefined]) {
        const s = setup(); appendJournalLine(s.l.journal, line(id, "one"));
        assert.deepEqual((await replayed(s, personOf)).principals, [ofCaller(s)]);
      }
    });

    it("is nobody's for a caller that proves nothing, as on a direct call", async () => {
      const s = setup(); appendJournalLine(s.l.journal, { ...line(id, "one"), caller: { ...caller, accountId: "h\u0000" } });
      const { principals } = await replayed(s, async () => { throw new Error("must not be asked"); });
      assert.equal((principals[0] as { trust: string }).trust, "inferred");
      assert.equal(Object.hasOwn(principals[0] as object, "user"), false);
    });

    it("keeps the line when the question cannot be answered: nothing is stored under a guess", { skip: WINDOWS }, async () => {
      const s = setup(); appendJournalLine(s.l.journal, line(id, "one"));
      const { principals, r } = await replayed(s, async () => { throw new Error("store is busy"); });
      assert.deepEqual(principals, []);
      assert.deepEqual(r, { replayed: 0, kept: 1 });
      assert.equal(readFileSync(join(s.l.journal, "bernd.jsonl"), "utf8"), `${JSON.stringify(line(id, "one"))}\n`);
    });

    it("is the caller where Node does not tell who may write the file (Windows)", async () => {
      const s = setup(); appendJournalLine(s.l.journal, line(id, "one"));
      const { geteuid } = process;
      delete process.geteuid;
      try { assert.deepEqual((await replayed(s, async () => "local-owner")).principals, [ofCaller(s)]); }
      finally { if (geteuid) process.geteuid = geteuid; }
    });

    it("is the caller where somebody else may write the file or its directory", { skip: WINDOWS }, async () => {
      for (const open of [(s: ReturnType<typeof setup>) => chmodSync(join(s.l.journal, "bernd.jsonl"), 0o620),
        (s: ReturnType<typeof setup>) => chmodSync(join(s.l.journal, "bernd.jsonl"), 0o602),
        (s: ReturnType<typeof setup>) => chmodSync(s.l.journal, 0o770)]) {
        const s = setup(); appendJournalLine(s.l.journal, line(id, "one")); open(s);
        const { principals, r } = await replayed(s, async () => "local-owner");
        assert.deepEqual(principals, [ofCaller(s)]);
        assert.deepEqual(r, { replayed: 1, kept: 0 }, "the note is stored all the same");
      }
      // Being readable is no doubt: nobody else can have written a line.
      const s = setup(); appendJournalLine(s.l.journal, line(id, "one")); chmodSync(join(s.l.journal, "bernd.jsonl"), 0o644); chmodSync(s.l.journal, 0o755);
      assert.deepEqual((await replayed(s, async () => "local-owner")).principals, [{ ...ofCaller(s), user: LOCAL }]);
    });
  });
});
