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


describe("a kept home", () => {
  it("fund", async (t) => {
    const from = process.env.FUND!, h = process.env.FUND_AT!;
    rmSync(h, { recursive: true, force: true });
    execFileSync("mkdir", ["-p", "-m", "700", h.slice(0, h.lastIndexOf("/"))]);
    execFileSync("cp", ["-R", from, h]);
    rmSync(join(h, "logs/engine.out.log"), { force: true });
    const texts = Array.from({ length: N }, (_, i) => factText(i));
    t.diagnostic(`before: ${JSON.stringify(look(h, texts))}`);
    const env = { PLUR1BUS_SUPERVISOR_TIME_SCALE: "0.1", RUST_LOG: "debug" };
    startDaemon(h, env);
    try {
      await waitFor("a ready core", () => readyChild(h), 20_000);
      await sleep(Number(process.env.FUND_WAIT ?? 15) * 1000);
      t.diagnostic(`after the start: ${JSON.stringify(look(h, texts))}`);
      t.diagnostic(`check: ${JSON.stringify(firstAid(h).checks.filter((c: any) => c.status !== "ok" && c.status !== "skip").map((c: any) => [c.id, c.status, c.summary]))}`);
      for (let k = 0; k < 3; k++) t.diagnostic(`add: ${JSON.stringify(cli(h, ["memory", "add", "--agent", process.env.FUND_AGENT ?? "soak-3", "--session", "soak", `Please remember the pear number ${k}.`]))}`);
      await sleep(5000);
      const last = look(h, [...texts, ...[0, 1, 2].map((k) => `Please remember the pear number ${k}.`)]);
      t.diagnostic(`after three turns: ${JSON.stringify(last)}`);
    } finally { stopDaemon(h); }
    const { neoState } = await import("./soak-diagnostics.ts");
    const all = [...texts, ...[0, 1, 2].map((k) => `Please remember the pear number ${k}.`)];
    const state = neoState(h, all);
    const times: Record<string, number> = {};
    for (const n of state.counts) times[String(n)] = (times[String(n)] ?? 0) + 1;
    const cards = new Map<string, number>();
    for (let a = 0; a < 10; a++) for (const c of await tableCards(h, `soak-${a}`)) cards.set(`${a}:${c.text}`, (cards.get(`${a}:${c.text}`) ?? 0) + 1);
    t.diagnostic(`STATE ${JSON.stringify({ messagesByCount: times, records: state.records, plans: state.plans, pending: state.pending, cards: [...cards.values()].reduce((x, y) => x + y, 0), cardTexts: cards.size, cardsTwice: [...cards].filter(([, n]) => n > 1).length })}`);
    for (const line of readFileSync(join(h, "logs/engine.out.log"), "utf8").split("\n").filter((l) => l && !l.includes("lifecycle"))) t.diagnostic(line.slice(0, 420));
  });
});
