import { closeSync, constants, fstatSync, lstatSync, openSync, readFileSync, readSync, readdirSync } from "node:fs";
import { join } from "node:path";

/** Count the same nonblank lines as the drain probe. A file may move during the scan. */
export function journalFiles(home: string) {
  const dir = join(home, "state", "journal");
  const counts = { ordinary: 0, replaying: 0, unreadable: 0 };
  let entries: string[];
  try { entries = readdirSync(dir); }
  catch { counts.unreadable++; return counts; }
  for (const file of entries) {
    const match = /\.jsonl(\.replaying-\d+)?$/.exec(file);
    if (!match) continue;
    try {
      const lines = readFileSync(join(dir, file), "utf8").split("\n").filter(line => line.trim() !== "").length;
      counts[match[1] ? "replaying" : "ordinary"] += lines;
    } catch { counts.unreadable++; }
  }
  return counts;
}

type ReplayResult = { state: "failed" } |
  { state: "done" | "aborted"; replayed: number; kept: number; passes: number };

function summary(row: Record<string, unknown>): ReplayResult | null {
  const { state, replayed, kept, passes } = row;
  const count = (n: unknown): n is number => typeof n === "number" && Number.isSafeInteger(n) && n >= 0;
  if ((state !== "done" && state !== "aborted") || !count(replayed) || !count(kept) || !count(passes)) return null;
  return { state, replayed, kept, passes };
}

// The structured start and ready events delimit a Core lifetime. The journal
// still emits flat records. Report fixed counters only. No raw errors, ids or
// reasons from the file may reach the runner's log.
function sinceReady() {
  return { starts: 0, handled: 0, incomplete: 0, busy: 0, other: 0, threw: 0,
    skippedFile: 0, invalidLine: 0, result: null as ReplayResult | null };
}

function aggregate(log: string) {
  let counts: ReturnType<typeof sinceReady> | null = null;
  for (const text of log.split("\n")) {
    if (!text.trim()) continue;
    const row = JSON.parse(text);
    if (row?.source?.kind === "harness" && row.source.id === "core") {
      if (row.event === "core.process.started") counts = null;
      if (row.event === "core.process.ready") counts = sinceReady();
    }
    if (!counts || row?.role !== "core") continue;
    switch (row.msg) {
      case "journal: replay start": counts.starts++; counts.result = null; break;
      case "journal: replayed": counts.handled++; break;
      case "journal: capture not handled, line kept":
        if (row.reason === "capture-incomplete") counts.incomplete++;
        else if (row.reason === "engine-busy") counts.busy++;
        else counts.other++;
        break;
      case "journal: capture threw, line kept": counts.threw++; break;
      case "journal: file skipped this start": counts.skippedFile++; counts.result = null; break;
      case "journal: oversize line kept":
      case "journal: torn tail kept":
      case "journal: unparseable line kept":
      case "journal: agent not registered, line kept": counts.invalidLine++; counts.result = null; break;
      case "journal: replay finished": counts.result = summary(row); break;
      case "journal: replay failed": counts.result = { state: "failed" }; break;
    }
  }
  return counts;
}

/** Only after the existing wait failed. Rotated or incomplete logs may lack a usable boundary. */
export function lastReplay(home: string) {
  try {
    const path = join(home, "logs", "core.log");
    const entry = lstatSync(path);
    if (!entry.isFile()) return null;
    const flags = process.platform === "win32" ? constants.O_RDONLY :
      constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK;
    const fd = openSync(path, flags);
    try {
      const stat = fstatSync(fd);
      if (!stat.isFile() || stat.dev !== entry.dev || stat.ino !== entry.ino) return null;
      const start = Math.max(0, stat.size - 1024 * 1024);
      const bytes = Buffer.alloc(stat.size - start);
      if (readSync(fd, bytes, 0, bytes.length, start) !== bytes.length) return null;
      const text = bytes.toString("utf8");
      if (!text.endsWith("\n")) return null;
      return aggregate(start === 0 ? text : text.slice(text.indexOf("\n") + 1));
    } finally { closeSync(fd); }
  } catch { return null; }
}

/** Collect only observations the soak already needs. A probe that throws leaves
 * the name of that step in the report and propagates the original error. */
export function journalDrain(lines: () => number, coreReady: () => boolean, backlog: () => unknown) {
  let samples = 0, empty = 0, ready = 0;
  let remaining: number | null = null, minimum: number | null = null;
  let last = "none";
  function check(): boolean {
    samples++;
    last = "lines";
    remaining = null;
    remaining = lines();
    minimum = minimum === null ? remaining : Math.min(minimum, remaining);
    if (remaining !== 0) {
      last = "pending";
      return false;
    }
    empty++;
    last = "core";
    if (!coreReady()) {
      last = "not-ready";
      return false;
    }
    ready++;
    last = "backlog";
    const status = backlog();
    last = status === "ok" || status === "warn" || status === "fail" ? status : "unknown";
    return status === "ok";
  }
  return { check, report: () => ({ samples, remaining, minimum, empty, ready, last }) };
}

/** A phase describes the scheduled supervisor restart, not the eventual outcome. */
export function slowCall(phase: { adopt: boolean } | null, reply: unknown) {
  const out = reply as { journaled?: unknown; stored?: unknown } | null;
  const restart = phase === null ? "none" : phase.adopt ? "adopt" : "respawn";
  const answer = out?.journaled === true ? "journaled" : out?.stored === 1 ? "stored" : "other";
  return { restart, answer };
}

/** For a red run: every row of the Neo journals that says one of `texts`, and every queue entry that is still pending.
 *  IDs, times, runs and the kind of person key only. No text. */
export function neoDetails(home: string, texts: readonly string[]) {
  const root = join(home, "state", "lancedb", "_neo", "workspaces");
  const rows = (file: string): Record<string, any>[] => {
    try {
      return readFileSync(file, "utf8").split("\n").slice(0, -1).filter((line) => line.trim() !== "").map((line) => JSON.parse(line));
    } catch { return []; }
  };
  // `user:v2:` is the local owner of a live call, `user:v1:` the CLI caller of a replayed line.
  const person = (row: Record<string, any>) => String(row.ownerUserId ?? "none").slice(0, 14);
  const wanted = new Set(texts);
  const messages: unknown[] = [], pending: unknown[] = [], plans: unknown[] = [];
  let workspaces: string[] = [];
  try { workspaces = readdirSync(root); } catch { /* nothing to tell */ }
  for (const name of workspaces) {
    const runs = new Map<string, unknown>();
    for (const [line, row] of rows(join(root, name, "turn-journal.jsonl")).entries()) {
      const run = row.captureContext?.runId ?? null;
      runs.set(row.id, run);
      if (wanted.has(row.content)) messages.push({ line, id: row.id, role: row.role, agent: row.agentId, person: person(row), run, createdAt: row.createdAt, vector: row.embeddingStatus ?? null });
    }
    const latest = new Map<string, Record<string, any>>();
    for (const row of rows(join(root, name, "embedding-queue.jsonl"))) latest.set(row.id, row);
    for (const row of latest.values()) if (row.status === "pending") {
      pending.push({ id: row.id, target: row.targetId, type: row.targetType, impact: row.impact, agent: row.agentId, person: person(row), run: runs.get(row.targetId) ?? null, queuedAt: row.queuedAt, attempts: row.attempts ?? row.attemptCount ?? null });
    }
    let files: string[] = [];
    try { files = readdirSync(join(root, name)); } catch { /* gone meanwhile */ }
    plans.push(...files.filter((file) => /^native-.*pending-/.test(file)).map((file) => {
      const bytes = (() => { try { return readFileSync(join(root, name, file)).length; } catch { return null; } })();
      return { file: file.slice(0, 48), bytes };
    }));
  }
  return { messages: messages.slice(0, 20), pending: pending.slice(0, 20), pendingTotal: pending.length, plans: plans.slice(0, 20) };
}

/** The last `count` lines of the engine's and the cores' logs that are about captures or Neo, each cut short. The writers
 *  redact what they write, and the soak stores synthetic facts. */
export function captureLog(home: string, count = 25): string[] {
  let files: string[] = [];
  try { files = readdirSync(join(home, "logs")).filter((file) => /\.log(\.\d+)?$/.test(file)).sort(); } catch { return []; }
  return files.flatMap((file) => {
    try {
      return readFileSync(join(home, "logs", file), "utf8").split("\n")
        .filter((line) => /capture|neo|replay|grace|stopp/i.test(line)).slice(-count).map((line) => `${file}: ${line.slice(0, 300)}`);
    } catch { return []; }
  });
}

/** What Neo made of these messages, read from the files. `counts`: for each text, how many user messages of the journals
 *  say it (a line that is written again under its ID is the same message). The rest is what is still open. */
export function neoState(home: string, texts: readonly string[]) {
  const base = join(home, "state", "lancedb");
  const walk = (dir: string): string[] => {
    let entries;
    try { entries = readdirSync(dir, { withFileTypes: true }); }
    catch (error) { if ((error as NodeJS.ErrnoException).code === "ENOENT") return []; throw error; }
    return entries.flatMap((entry) => entry.isDirectory() ? walk(join(dir, entry.name)) : [join(dir, entry.name)]);
  };
  // The last line may be half written while the engine runs.
  const rows = (file: string): Record<string, unknown>[] => readFileSync(file, "utf8").split("\n").slice(0, -1)
    .filter((line) => line.trim() !== "").map((line) => JSON.parse(line));
  const neo = walk(join(base, "_neo"));
  const named = (name: string) => neo.filter((file) => file.endsWith(name));
  const messages = new Map<string, Set<string>>();
  for (const row of named("/turn-journal.jsonl").flatMap(rows)) {
    if (row.role !== "user") continue;
    const text = String(row.content);
    messages.set(text, (messages.get(text) ?? new Set()).add(`${row.agentId} ${row.id}`));
  }
  const embeddings = new Map<string, unknown>();
  for (const file of named("/embedding-queue.jsonl")) for (const row of rows(file)) embeddings.set(`${file} ${row.id}`, row.status);
  return {
    counts: texts.map((text) => messages.get(text)?.size ?? 0),
    records: walk(join(base, "_capture-admissions")).filter((file) => /[0-9a-f]{64}\.json$/.test(file)).length,
    plans: neo.filter((file) => /native-(episode|embedding)-pending-[0-9a-f]{64}\.json$/.test(file))
      .filter((file) => JSON.parse(readFileSync(file, "utf8")).plan !== null).length,
    pending: [...embeddings.values()].filter((status) => status === "pending").length,
  };
}
