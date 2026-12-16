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
