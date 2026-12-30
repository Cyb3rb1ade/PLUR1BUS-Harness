import { execFileSync } from "node:child_process";
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync, readlinkSync, realpathSync, rmSync } from "node:fs";
import { join } from "node:path";
import { extendAsPlugin, tableCards } from "./plugin-table.ts";
import { journalDrain, journalFiles, lastReplay, slowCall } from "./soak-diagnostics.ts";
import {
  ENGINE_IMPL, REAL, cli, coreChild, coreLegacyPid, corePid, daemonStatus, home, homePids, killPid, logWarnings, reapHome, restartSupervisor, sleep, startDaemon, stopDaemon, supervisorPid, waitFor,
} from "./helpers.ts";

/** S16: 200 turns in the PR system job, 1 000 in the nightly (same file). */
const N = Number(process.env.PLUR1BUS_SOAK_TURNS ?? 200);
/**
 * Ruling H3-R19: criterion 2 is durability under kills, not recall latency. Facts go round-robin to one agent per
 * 100 turns (PR: 2 agents, nightly: 10), so no agent's LanceDB table grows large: at the engine pin every capture
 * adds a fragment and nothing compacts them outside consolidate-daily, so add and recall slow down with every card
 * (an engine follow-up; the per-third percentiles below keep it visible).
 */
const AGENTS = Number(process.env.PLUR1BUS_SOAK_AGENTS ?? Math.max(1, Math.ceil(N / 100)));
const SEED = ((raw) => {
  if (raw === undefined) return Date.now() >>> 0;
  if (!/^\d+$/.test(raw)) throw new Error(`PLUR1BUS_SOAK_SEED must be a non-negative integer, got ${JSON.stringify(raw)}`);
  return Number(raw) >>> 0;
})(process.env.PLUR1BUS_SOAK_SEED);
/** H3-R19: per `memory add`. */
const ADD_BUDGET_MS = 5000;
/**
 * Per `memory recall` (criterion 2): 1 s in PR CI (max seen 758 ms). PLUR1BUS_SOAK_RECALL_BUDGET_MS overrides it; the
 * nightly's 1 000-turn run sets 3000, because per-agent tables grow and recall slows with every LanceDB fragment (the
 * known engine follow-up; the per-third p95/max diagnostic below keeps the growth visible).
 */
const RECALL_BUDGET_MS = ((raw) => {
  if (raw === undefined || raw === "") return 1000;
  if (!/^\d+$/.test(raw) || Number(raw) < 100) throw new Error(`PLUR1BUS_SOAK_RECALL_BUDGET_MS must be an integer >= 100, got ${JSON.stringify(raw)}`);
  return Number(raw);
})(process.env.PLUR1BUS_SOAK_RECALL_BUDGET_MS);
/**
 * PLUR1BUS_SOAK_PLUGIN_TABLE=1 (Rust engine only): every agent's table is a plugin's before the first turn. Capture then
 * fills the plugin columns, and what an interrupted turn wrote has to be taken back with them. The engine refuses to
 * read such a table (`native-recall-origin-unverified`), so recalls answer with that reason and the cards are counted
 * in the table itself.
 */
const PLUGIN_TABLE = ((raw) => {
  if (raw === undefined || raw === "" || raw === "0") return false;
  if (raw !== "1") throw new Error(`PLUR1BUS_SOAK_PLUGIN_TABLE must be 0 or 1, got ${JSON.stringify(raw)}`);
  if (ENGINE_IMPL !== "rust") throw new Error("PLUR1BUS_SOAK_PLUGIN_TABLE=1 needs PLUR1BUS_ENGINE_IMPL=rust");
  return true;
})(process.env.PLUR1BUS_SOAK_PLUGIN_TABLE);
const ORIGIN_LOCK = "native-recall-origin-unverified";
/** S16: the core is SIGKILLed at random with p = 1/20 per turn. */
const KILL_P = 1 / 20;
/**
 * The supervisor's time-scale seam (PLUR1BUS_SUPERVISOR_TIME_SCALE, test internals only). 0.1 turns the restart
 * backoff into 0.1 s … 6 s and the give-up window into 60 s, and keeps the ready timeout (6 s) and the hang
 * threshold (3 s) well above a flat-embedder core's start and a recall.
 */
const TIME_SCALE = 0.1;
/**
 * Ruling H3-R20: the supervisor gives up after five exits within a trailing 10 min × scale window, counted per
 * supervisor process (spec §6.4, Task 4 `Backoff`). S16's random kill rate would reach that at any usable scale, so a
 * random kill that would be the fifth in the window (plus a margin for the supervisor's own clock) is skipped and
 * counted as throttled, and the soak asserts that the supervisor never gives up. The rule itself is pinned by the
 * second test in this file.
 */
const GIVE_UP_WINDOW_MS = 600_000 * TIME_SCALE * 1.2;
const GIVE_UP_EXITS = 5;
/** Random core kills pause this many turns before each supervisor kill, so that phase starts from a ready core. */
const QUIET_TURNS = 3;
/** How long a core may take to be ready before a supervisor-kill phase. Since B2 (2a-H3b) the journal replays in the
 *  background after `ready`, so this covers the core start only. */
const READY_BUDGET_MS = 60_000;
/**
 * Journal drain budget after the last turn: 2 s (supervisor restart, core start) + 1 s per line still journaled, plus
 * any restart backoff or supervisor restart still pending then. A replayed line is one engine capture, and captures
 * slow down as the agents' tables grow (see the add p50/p95 per third). Measured in the Task 12 fix-round runs, from
 * the last turn to "no journal line left and the core ready": 36 lines in 13.1 s, 29 in 12.4 s, 33 in 8.0 s, i.e.
 * 240–430 ms per line with the core start included (the reviewer measured about 310 ms per line). End-of-run captures
 * reach p95 800–900 ms, so 1 s per line keeps the budget above the slowest replays seen, not only the average.
 */
const DRAIN_BASE_MS = 2000;
const DRAIN_PER_LINE_MS = 1000;

/** mulberry32: a tiny seeded PRNG, so a failing run can be replayed with PLUR1BUS_SOAK_SEED. */
function mulberry32(seed: number): () => number {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

const agentOf = (i: number): string => `soak-${i % AGENTS}`;
const factText = (i: number): string => `Please remember soak fact ${i}.`;

function percentile(values: number[], p: number): number {
  const sorted = [...values].sort((x, y) => x - y);
  return sorted[Math.min(sorted.length - 1, Math.max(0, Math.ceil((p / 100) * sorted.length) - 1))] ?? 0;
}

/** p50/p95 of each third of the run (start, middle, end). */
function thirds(ms: number[]): string {
  const n = ms.length;
  const cut = [0, Math.floor(n / 3), Math.floor((2 * n) / 3), n];
  return ["start", "middle", "end"].map((name, k) => {
    const part = ms.slice(cut[k], cut[k + 1]);
    return `${name} p50 ${percentile(part, 50).toFixed(0)} p95 ${percentile(part, 95).toFixed(0)}`;
  }).join(", ") + ` (max ${Math.max(...ms).toFixed(0)}) ms`;
}

/** Every live card of `agent`: `memory list --since 0 --until <u> --limit 100` pages back by createdAt (the flat
 *  embedder gives every text the same vector, so `--topic` cannot single out one fact). Returned as a list, so that a
 *  duplicate card stays visible. */
function allCards(h: string, agent: string): any[] {
  const cards = new Map<string, any>();
  let until = Date.now() + 60_000;
  for (;;) {
    const page = cli(h, ["memory", "list", "--agent", agent, "--since", "0", "--until", String(until), "--limit", "100"]);
    let fresh = 0;
    for (const c of page.items) if (!cards.has(c.id)) { cards.set(c.id, c); fresh++; }
    if (!page.truncated) return [...cards.values()];
    const oldest = Math.min(...page.items.map((c: any) => c.createdAt));
    // The page boundary is inclusive, so the next page repeats `oldest`; step past it only if nothing new came back.
    until = fresh === 0 ? oldest - 1 : oldest;
  }
}

/** A recall over a plugin's table: the refusal the engine owes it, or whatever the core answers while it is away. */
function lockedRecall(h: string, args: string[]): any {
  const out = cli(h, args, { allowFail: true });
  if (typeof out.exit !== "number") return out;
  const refusal = JSON.parse(out.stdout);
  assert.equal(refusal.reason, ORIGIN_LOCK, out.stdout);
  return { degraded: { reason: ORIGIN_LOCK } };
}

function journalLines(h: string, sample?: (counts: ReturnType<typeof journalFiles>) => void): number {
  const counts = journalFiles(h);
  sample?.(counts);
  return counts.ordinary + counts.replaying;
}

/** A `1staid check --json` document (it exits 1 when a check fails). */
function firstAid(h: string): any {
  const r = cli(h, ["1staid", "check"], { allowFail: true });
  return typeof r.exit === "number" ? JSON.parse(r.stdout) : r;
}

/** What Neo and the open captures hold on disk. */
function look(h: string, texts: string[]): { gone: number[]; records: number; pending: number; turns: number; ids: number } {
  const base = join(h, "state/lancedb");
  const walk = (dir: string): string[] => { try { return readdirSync(dir, { withFileTypes: true }).flatMap((e) => e.isDirectory() ? walk(join(dir, e.name)) : [join(dir, e.name)]); } catch { return []; } };
  const lines = (file: string): any[] => { try { return readFileSync(file, "utf8").split("\n").filter((l) => l.trim()).flatMap((l) => { try { return [JSON.parse(l)]; } catch { return []; } }); } catch { return []; } };
  const neo = walk(join(base, "_neo"));
  const turns = neo.filter((f) => f.endsWith("turn-journal.jsonl")).flatMap(lines);
  const there = new Set(turns.filter((x) => x.role === "user").map((x) => x.content));
  const last = new Map<string, string>();
  for (const q of neo.filter((f) => f.endsWith("embedding-queue.jsonl")).flatMap(lines)) last.set(q.id, q.status);
  const records = walk(join(base, "_capture-admissions")).filter((f) => f.endsWith(".json") && !f.endsWith("root-id.json"));
  return { gone: texts.flatMap((x, i) => there.has(x) ? [] : [i]), records: records.length, pending: [...last.values()].filter((x) => x !== "done").length, turns: turns.length, ids: new Set(turns.map((x) => x.id)).size };
}

const readyChild = (h: string): any => { const c = coreChild(h); return c?.process?.state === "ready" && c; };

// POSIX signals; the system job is Linux/macOS only.
describe("M1b-2a-H3 acceptance 2 — kill soak", { skip: (process.platform === "win32" && "POSIX signals") || (REAL && "flat embedder only") }, () => {
  it("criterion 2: kill soak", async (t) => {
    t.diagnostic(`turns ${N} over ${AGENTS} agent(s), seed ${SEED} (PLUR1BUS_SOAK_SEED=${SEED} replays the kill schedule only; timing, outages and replays differ), supervisor time scale ${TIME_SCALE}`);
    const rand = mulberry32(SEED);
    const h = home();
    const env = { PLUR1BUS_SUPERVISOR_TIME_SCALE: String(TIME_SCALE) };
    const t0 = performance.now();
    const addMs: number[] = [];
    const recallMs: number[] = [];
    const counts = { adoptions: 0, respawns: 0, stored: 0, journaled: 0, replayedTwice: 0, coreKills: 0, throttledKills: 0, unavailableRecalls: 0, engineDegradedRecalls: 0, lockedRecalls: 0, engineStartingAdds: 0, engineStartingRecalls: 0 };
    /** Fact index → how its add was answered. */
    const kept = new Map<number, "stored" | "journaled">();
    let outageObserved = false;
    try {
      for (let a = 0; a < AGENTS; a++) cli(h, ["agent", "create", `soak-${a}`]);
      // The flat embedder gives every text the same vector; above 1 the duplicate check never matches.
      cli(h, ["config", "set", "engine.duplicateThreshold", "1.01", "--yes"]);
      cli(h, ["config", "set", "supervisor.graceMs", "3000", "--yes"]);
      cli(h, ["config", "set", "supervisor.healthIntervalMs", "1000", "--yes"]);
      startDaemon(h, env);
      if (PLUGIN_TABLE) {
        for (let a = 0; a < AGENTS; a++) cli(h, ["memory", "add", "--agent", `soak-${a}`, "--session", "soak", "Please remember that this card makes the table."]);
        stopDaemon(h);
        for (let a = 0; a < AGENTS; a++) await extendAsPlugin(h, `soak-${a}`);
        startDaemon(h, env);
      }

      /** The OS service manager's pending restart of a SIGKILLed supervisor (performance.now() deadline). */
      let restartAt: number | null = null;
      /** Core exits this test caused during the current supervisor's lifetime (its give-up window counts only its own).
       *  Only the test's own kills are counted: the throttle assumes the supervisor sees no other exit, which the
       *  never-gives-up assertion below would expose if it were wrong. */
      let kills: number[] = [];
      /** The supervisor-kill phase whose restart is pending: its core pid, and whether that core must be adopted. */
      let phase: { core: number; tools: number; adopt: boolean } | null = null;
      /** ms spent waiting for a pending supervisor restart after the last turn (added to the drain budget). */
      let restartWaitMs = 0;
      const restartDue = async (): Promise<void> => {
        if (restartAt === null) return;
        const wait = Math.max(0, restartAt - performance.now());
        await sleep(wait);
        restartWaitMs = wait;
        try {
          await restartSupervisor(h, env);
        } catch (error) {
          // Content-free lifecycle metadata survives cleanup when a supervisor cannot restart.
          let lifecycle: unknown[] = [];
          try {
            lifecycle = readFileSync(join(h, "logs/supervisor.log"), "utf8").trim().split("\n").slice(-30)
              .map((line) => JSON.parse(line))
              .map(({ msg, child, pid, code, signal, state, reason }) => ({ msg, child, pid, code, signal, state, reason }));
          } catch { /* Preserve the original failure even if the log is absent or incomplete. */ }
          t.diagnostic(`restart lifecycle: ${JSON.stringify(lifecycle)}`);
          throw error;
        }
        restartAt = null;
        kills = [];
        const p = phase!;
        phase = null;
        const tools = await waitFor("a ready tools service after supervisor restart", () => {
          const child = daemonStatus(h).children.find((child: any) => child.role === "tools");
          return child?.process?.state === "ready" && child.pid != null && child;
        }, 10_000);
        if (p.adopt) {
          // < grace: the running core is adopted, not respawned.
          const c = await waitFor("the core to be adopted", () => { const c = coreChild(h); return c?.adopted === true && c; }, 10_000);
          assert.equal(c.pid, p.core, `the adopted core is the same process: ${JSON.stringify(c)}`);
          assert.equal(tools.pid, p.tools, "tools is adopted within its orphan grace");
          assert.equal(tools.adopted, true, JSON.stringify(tools));
          counts.adoptions++;
        } else {
          // > grace: the orphaned core stopped on its own, and the new supervisor spawns a new one.
          const c = await waitFor("a new core process", () => { const c = coreChild(h); return c?.pid != null && c; }, 10_000);
          assert.notEqual(c.pid, p.core, `a new core after the grace: ${JSON.stringify(c)}`);
          assert.equal(c.adopted, false, JSON.stringify(c));
          assert.notEqual(tools.pid, p.tools, "tools also expires after the configured 3 s orphan grace");
          assert.equal(tools.adopted, false, JSON.stringify(tools));
          const logs = readdirSync(join(h, "logs")).filter((f) => /^core\.log(\.\d+)?$/.test(f));
          assert.ok(logs.some((f) => readFileSync(join(h, "logs", f), "utf8").includes("orphan grace expired")), `core.log records the grace expiry (${logs.join(", ")})`);
          counts.respawns++;
        }
      };
      const killSupervisor = async (afterMs: number, adopt: boolean): Promise<void> => {
        await restartDue();
        const ready = await waitFor("a ready core before the supervisor kill", () => readyChild(h), READY_BUDGET_MS);
        const tools = await waitFor("a ready tools service before the supervisor kill", () => {
          const child = daemonStatus(h).children.find((child: any) => child.role === "tools");
          return child?.process?.state === "ready" && child.pid != null && child;
        }, READY_BUDGET_MS);
        await killPid(supervisorPid(h)!, "SIGKILL");
        restartAt = performance.now() + afterMs;
        phase = { core: ready.pid, tools: tools.pid, adopt };
      };
      const timed = (args: string[], into: number[], budgetMs: number): any => {
        const s = performance.now();
        const out = PLUGIN_TABLE && args[1] === "recall" ? lockedRecall(h, args) : cli(h, args);
        const ms = performance.now() - s;
        into.push(ms);
        if (ms >= budgetMs) t.diagnostic(`slow call at turn ${into.length - 1}: ${JSON.stringify(slowCall(phase, out))}`);
        assert.ok(ms < budgetMs, `${args.join(" ")} took ${ms.toFixed(0)} ms (budget ${budgetMs} ms)`);
        return out;
      };

      for (let i = 0; i < N; i++) {
        if (restartAt !== null && performance.now() >= restartAt) await restartDue();
        const phaseTurns = [Math.floor(N / 3), Math.floor((2 * N) / 3)];
        if (i === phaseTurns[0]) await killSupervisor(1000, true); // < grace: the core is adopted
        if (i === phaseTurns[1]) await killSupervisor(5000, false); // > grace: the core stops, a new one is spawned
        const quiet = phaseTurns.some((p) => i >= p - QUIET_TURNS && i < p);

        let killedThisTurn = false;
        // rand() is drawn on every turn, so a seed keeps the same schedule whatever is skipped.
        if (rand() < KILL_P && restartAt === null && !quiet) {
          const now = performance.now();
          kills = kills.filter((k) => now - k < GIVE_UP_WINDOW_MS);
          const pid = corePid(h);
          if (pid !== null && kills.length >= GIVE_UP_EXITS - 1) counts.throttledKills++;
          else if (pid !== null) {
            await killPid(pid, "SIGKILL");
            kills.push(performance.now());
            counts.coreKills++;
            killedThisTurn = true;
            if (!outageObserved) {
              // One outage, seen from both sides: the supervisor's status and 1staid check.
              const child = await waitFor("the supervisor to see the core exit", () => {
                const c = coreChild(h);
                return (c?.process?.state !== "ready" || c?.pid !== pid) && c;
              }, 2000, 10);
              const coreState = firstAid(h).checks.find((c: any) => c.id === "core.state");
              const restarting = child.process.state === "crashed" && child.nextRestartAt !== null;
              if (["crashed", "starting"].includes(child.process.state) && coreState?.status !== "ok") {
                outageObserved = true;
                t.diagnostic(`outage at turn ${i}: daemon status ${child.process.state}${restarting ? " (restarting)" : ""}, 1staid core.state ${coreState.status}: ${coreState.summary}`);
              }
            }
          }
        }

        const agent = agentOf(i);
        const add = timed(["memory", "add", "--agent", agent, "--session", "soak", factText(i)], addMs, ADD_BUDGET_MS);
        if (add.journaled === true) {
          assert.equal(add.degraded?.reason, "core-unavailable", JSON.stringify(add));
          assert.ok(add.degraded.detail, `a journaled add names why: ${JSON.stringify(add)}`);
          kept.set(i, "journaled");
          counts.journaled++;
        } else {
          // An add the core answered without storing the fact (nightly of 2026-11-14: `capture-incomplete` at turn
          // 229, nothing kept to say why): the red run names what the processes logged.
          if (add.stored !== 1) for (const line of logWarnings(h)) t.diagnostic(`turn ${i}: ${line}`);
          assert.equal(add.stored, 1, `turn ${i}: ${JSON.stringify(add)}`);
          kept.set(i, "stored");
          counts.stored++;
        }
        const recall = timed(["memory", "recall", "--agent", agent, `soak fact ${i}`], recallMs, RECALL_BUDGET_MS);
        if (recall.degraded?.reason === "core-unavailable") {
          counts.unavailableRecalls++;
          assert.ok(recall.degraded.detail, `a degraded recall names why: ${JSON.stringify(recall.degraded)}`);
        } else if (PLUGIN_TABLE && recall.degraded?.reason === ORIGIN_LOCK) {
          counts.lockedRecalls++;
        } else if (recall.degraded !== null) {
          // H3-R19: the core answered, but the engine did not finish inside the recall's hard budget: accepted, counted.
          assert.ok(["aborted", "timeout"].includes(recall.degraded.reason), `turn ${i}: ${JSON.stringify(recall.degraded)}`);
          counts.engineDegradedRecalls++;
        }
        if (killedThisTurn) {
          // Every outage is visible: the turn right after a kill runs with the core down.
          assert.equal(add.journaled, true, `turn ${i} after a core kill: ${JSON.stringify(add)}`);
          assert.equal(recall.degraded?.reason, "core-unavailable", `turn ${i} after a core kill: ${JSON.stringify(recall.degraded)}`);
        }
        const child = restartAt === null ? coreChild(h) : null;
        assert.ok(!(child?.process?.state === "crashed" && child.nextRestartAt === null), `turn ${i}: the supervisor gave up: ${JSON.stringify(child)}`);
      }
      const lastTurnAt = performance.now();
      const backlogAtEnd = journalLines(h);
      // A core killed in the last turns may still be in its restart backoff (up to 60 s × scale): that wait is the
      // supervisor's, not the replay's, so it is added to both budgets below as reported.
      const endChild = restartAt === null ? coreChild(h) : null;
      const backoffMs = endChild?.nextRestartAt ? Math.max(0, endChild.nextRestartAt - Date.now()) : 0;
      await restartDue();
      assert.ok(outageObserved, "one outage was seen in daemon status and 1staid check");
      assert.ok(counts.coreKills > 0 || N < 20, `no core kill in ${N} turns (seed ${SEED})`);

      assert.equal(counts.adoptions, 1, "the 1 s supervisor outage ended in an adoption");
      assert.equal(counts.respawns, 1, "the 5 s supervisor outage ended in a new core");
      // The journal drains within a budget sized to what was still journaled after the last turn.
      const drainBudgetMs = DRAIN_BASE_MS + DRAIN_PER_LINE_MS * backlogAtEnd + restartWaitMs + backoffMs;
      // Drained: no line left in any journal file (a replay in progress renames `<agent>.jsonl` to
      // `<agent>.jsonl.replaying-<pid>`, which `1staid check` counts too), the core ready, and `1staid check`'s
      // journal.backlog ok. `ready` alone no longer implies drained (B2: the replay runs in the background after
      // ready); journal.backlog is `warn` while `core.status.journalReplay` is replaying.
      let files: ReturnType<typeof journalFiles> | null = null;
      const drain = journalDrain(() => journalLines(h, counts => { files = counts; }), () => Boolean(readyChild(h)),
        () => firstAid(h).checks.find((c: any) => c.id === "journal.backlog")?.status);
      const drainWaitMs = Math.max(0, drainBudgetMs - (performance.now() - lastTurnAt));
      try {
        await waitFor(`the journal to drain (${backlogAtEnd} line(s))`, drain.check, drainWaitMs, 100);
      } catch (error) {
        t.diagnostic(`last journal observations: ${JSON.stringify(drain.report())}`);
        t.diagnostic(`journal drain not verified ${(performance.now() - lastTurnAt).toFixed(0)} ms after the last turn: ${backlogAtEnd} line(s) backlogged, budget ${drainBudgetMs.toFixed(0)} ms, wait ${drainWaitMs.toFixed(0)} ms (restart backoff ${backoffMs.toFixed(0)} ms, supervisor restart ${restartWaitMs.toFixed(0)} ms)`);
        t.diagnostic(`last journal files and Core replay: ${JSON.stringify({ files, core: lastReplay(h) })}`);
        throw error;
      }
      const drainMs = performance.now() - lastTurnAt;
      t.diagnostic(`journal drained ${drainMs.toFixed(0)} ms after the last turn: ${backlogAtEnd} line(s) backlogged, budget ${drainBudgetMs.toFixed(0)} ms (restart backoff ${backoffMs.toFixed(0)} ms, supervisor restart ${restartWaitMs.toFixed(0)} ms)`);
      const ready = readyChild(h);
      assert.ok(ready, "the core is ready");

      // No journal line is lost and none is replayed twice: every stored or journaled fact is exactly one live card.
      const seen = new Map<string, number>();
      if (PLUGIN_TABLE) assert.ok(counts.lockedRecalls > 0, "the engine refuses to read a plugin's table");
      for (let a = 0; a < AGENTS; a++) for (const c of PLUGIN_TABLE ? await tableCards(h, `soak-${a}`) : allCards(h, `soak-${a}`)) {
        if (PLUGIN_TABLE) assert.match(c.sessionKey ?? "", /^agent:soak-\d+:cli:.+:direct:/, `a card names its chat: ${JSON.stringify(c)}`);
        seen.set(`${a}:${c.text}`, (seen.get(`${a}:${c.text}`) ?? 0) + 1);
      }
      const facts = [...kept.keys()].map((i) => ({ i, how: kept.get(i)!, n: seen.get(`${i % AGENTS}:${factText(i)}`) ?? 0 }));
      const lost = facts.filter((f) => f.n === 0);
      assert.deepEqual(lost, [], `facts lost: ${JSON.stringify(lost)}`);
      const storedTwice = facts.filter((f) => f.how === "stored" && f.n !== 1);
      assert.deepEqual(storedTwice, [], `stored facts not present exactly once: ${JSON.stringify(storedTwice)}`);
      const unknown = [...seen.keys()].filter((k) => !facts.some((f) => `${f.i % AGENTS}:${factText(f.i)}` === k));
      assert.deepEqual(unknown, [], "no card the soak did not write");
      // A core killed while it replays the journal replays the same lines again at its next start: the at-least-once
      // gap ADR-012 §7 names. The engine's vector dedup cannot absorb it here (duplicateThreshold 1.01); the turn
      // guard does (Task 15, E4 Q3): replay passes `journal:<line id>` as runId, the same at every start, and the
      // engine answers a turn it already captured with duplicate-turn, which removes the line.
      const replayedTwice = facts.filter((f) => f.how === "journaled" && f.n !== 1);
      counts.replayedTwice = replayedTwice.length;
      const third = (i: number): number => Math.min(2, Math.floor((3 * i) / N));
      const perThird = [0, 1, 2].map((k) => ({
        journaled: facts.filter((f) => f.how === "journaled" && third(f.i) === k).length,
        twice: replayedTwice.filter((f) => third(f.i) === k).length,
      }));
      t.diagnostic(`journaled facts replayed more than once, per third: ${perThird.map((x, k) => `${["first", "middle", "last"][k]} ${x.twice}/${x.journaled}`).join(", ")}`);
      // Engine E4.1 (PR #195): the turn guard records on rows settled, not before, so a core SIGKILLed while a line
      // replays no longer stores it twice. Exactly-once, no tolerance. A SIGKILL after a row's LanceDB commit and
      // before the guard file's write used to store that line twice (it failed once on ubuntu CI, seed 3846737509,
      // fact 160; packages/core/test/core.test.ts reproduces it with a real SIGKILL, "... before its turn guard
      // recorded it ..."). Engine E4.3 (PR #199) closed that window too: the guard now persists the turn as pending,
      // with its planned row ids, before the first row is written, and a replay of a pending turn deletes those rows
      // before it stores again.
      assert.deepEqual(replayedTwice, [], `journaled facts not present exactly once: ${JSON.stringify(replayedTwice)}`);

      // One core, one healthy native tools service, and at most one healthy loopback API remain.
      // Only Core may hold LanceDB files.
      const status = daemonStatus(h);
      const cores = status.children.filter((c: any) => c.role === "core");
      const others = status.children.filter((c: any) => c.role !== "core");
      assert.equal(cores.length, 1, JSON.stringify(status));
      assert.equal(others.filter((c: any) => c.role === "tools").length, 1, "exactly one tools service remains");
      // With the Rust engine the supervisor also runs the `engine` slot (RE-D172): exactly one, healthy.
      const engines = others.filter((c: any) => c.role === "engine");
      assert.equal(engines.length, ENGINE_IMPL === "rust" ? 1 : 0, `engine children: ${JSON.stringify(status)}`);
      assert.ok(others.length <= 2 + engines.length && new Set(others.map((c: any) => c.role)).size === others.length &&
        others.every((c: any) => ["tools", "api", "engine"].includes(c.role) && c.process?.state === "ready"),
        `only healthy fixed companions may run next to Core: ${JSON.stringify(status)}`);
      // P4-10, rust leg: the core is the front door and the one TypeScript core behind it (run/core-legacy.pid).
      const legacy = coreLegacyPid(h);
      const core = [ready.pid, ...(legacy === null ? [] : [legacy])];
      const pids = homePids(h).sort();
      assert.deepEqual(pids, [status.supervisor.pid, ...core, ...others.map((c: any) => c.pid)].sort(), `pgrep -f -- "--home ${h}"`);
      if (process.platform === "linux") {
        const lancedb = `${realpathSync(h)}/state/lancedb`;
        const owners = pids.filter((pid) => readdirSync(`/proc/${pid}/fd`).some((fd) => {
          try { return readlinkSync(`/proc/${pid}/fd/${fd}`).startsWith(lancedb); } catch { return false; }
        }));
        // Exactly the process that owns the stores (P4-10 task review L6): the TypeScript core on the ts leg, the legacy core
        // behind the front door on the rust leg. The front door itself never opens LanceDB (no Rust store opens early, F4).
        // With the Rust engine the stores belong to the engine process (RE-D176; this branch first runs when a Linux
        // system leg with the Rust engine exists).
        const storeOwner = engines[0]?.pid ?? legacy ?? ready.pid;
        assert.ok(owners.every((pid) => pid === storeOwner), `LanceDB fds held by ${owners.join(", ")}; the store owner is ${storeOwner}`);
      }

      stopDaemon(h);
      const texts = facts.map((f) => factText(f.i));
      const first = look(h, texts);
      t.diagnostic(`at the end: ${JSON.stringify(first)}`);
      const bad = first.gone.length > 0 || first.records > 0 || first.pending > 2;
      const kept0 = `/private/tmp/s19keep-${process.env.SOAK_LABEL}`;
      if (bad) { execFileSync("cp", ["-R", h, kept0]); }
      startDaemon(h, env);
      const until = performance.now() + 120_000;
      let last = look(h, texts);
      while (performance.now() < until && (last.gone.length > 0 || last.records > 0 || last.pending > 0)) { await sleep(1000); last = look(h, texts); }
      await sleep(1000);
      stopDaemon(h);
      last = look(h, texts);
      t.diagnostic(`after a restart: ${JSON.stringify(last)}`);
      if (last.gone.length > 0 || last.records > 0) execFileSync("cp", ["-R", h, `${kept0}-after`]);
      t.diagnostic(`VERDICT ${last.gone.length > 0 ? "LOST" : bad ? "LATE" : "OK"}`);
      t.diagnostic(`${N} turns in ${((performance.now() - t0) / 1000).toFixed(1)} s: ${JSON.stringify(counts)}`);
      t.diagnostic(`memory add: ${thirds(addMs)}`);
      t.diagnostic(`memory recall (budget ${RECALL_BUDGET_MS} ms): ${thirds(recallMs)}`);
    } finally {
      try { cli(h, ["daemon", "stop"], { allowFail: true }); } catch { /* best effort */ }
      await reapHome(h);
      rmSync(h, { recursive: true, force: true });
    }
  });

  it("S16: five core exits inside the give-up window make the supervisor give up, visible in daemon status", async (t) => {
    const h = home();
    const env = { PLUR1BUS_SUPERVISOR_TIME_SCALE: String(TIME_SCALE) }; // window 60 s; the five kills take a few seconds
    try {
      cli(h, ["agent", "create", "bernd"]);
      startDaemon(h, env);
      const t0 = performance.now();
      let last: number | null = null;
      for (let k = 1; k <= GIVE_UP_EXITS; k++) {
        // A new generation each time: right after a kill the supervisor may still report the dead pid as ready.
        const pid: number = (await waitFor(`a new core to be ready before kill ${k}`, () => { const c = readyChild(h); return c && c.pid !== last && c; }, 30_000, 20)).pid;
        await killPid(pid, "SIGKILL");
        last = pid;
      }
      const elapsed = performance.now() - t0;
      assert.ok(elapsed < 600_000 * TIME_SCALE, `the five kills took ${elapsed.toFixed(0)} ms, beyond the window`);
      const gaveUp = await waitFor("the supervisor to give up", () => {
        const c = coreChild(h);
        return c?.process?.state === "crashed" && c.nextRestartAt === null && c;
      }, 5000, 20);
      assert.equal(gaveUp.pid, null, JSON.stringify(gaveUp));
      assert.equal(gaveUp.lastExit?.signal, "SIGKILL", JSON.stringify(gaveUp));
      // Sticky: no restart is scheduled later either.
      await sleep(1000);
      const still = coreChild(h);
      assert.equal(still.process.state, "crashed", JSON.stringify(still));
      assert.equal(still.nextRestartAt, null, JSON.stringify(still));
      assert.equal(still.pid, null, JSON.stringify(still));
      // Only `daemon start` resets it (S9, spec §6.4).
      const started = startDaemon(h, env);
      const back = started.status?.children?.find((c: any) => c.role === "core") ?? readyChild(h);
      assert.equal(back?.process?.state, "ready", JSON.stringify(started));
      t.diagnostic(`gave up after ${GIVE_UP_EXITS} kills in ${elapsed.toFixed(0)} ms; daemon start restarted core ${back.pid}`);
      stopDaemon(h);
    } finally {
      try { cli(h, ["daemon", "stop"], { allowFail: true }); } catch { /* best effort */ }
      await reapHome(h);
      rmSync(h, { recursive: true, force: true });
    }
  });
});
