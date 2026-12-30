import { SourceReader } from "../source-reader.ts";
// Reading user-authored cron jobs from OpenClaw state database (docs/import.md §2.2, §2.2.1).
// Excludes managed dreaming and feature cron jobs. Zero prompt content, job names, delivery targets or secret values are reported.
import { sqliteTables } from "../readonly.ts";

export interface OpenclawCronJob {
  id: string;
  schedule: string;
  // Platform/keyword prefix of the delivery target only; the target itself (a chat/user id) is never reported.
  deliverKind: string | null;
  status: "deferred";
}

const DELIVER_KINDS = new Set([
  "telegram", "discord", "slack", "whatsapp", "signal", "matrix", "mattermost", "irc", "imessage", "email",
  "webhook", "last", "none", "announce",
]);

export function deliverKind(deliver: string | null): string | null {
  if (!deliver) return null;
  const kind = deliver.split(":", 1)[0]!.trim().toLowerCase();
  return DELIVER_KINDS.has(kind) ? kind : "other";
}

const MANAGED_PREFIXES = ["memory-core:"];
const MANAGED_NAMES = ["managed-dreaming", "memory-dreaming-promotion", "Memory Dreaming Promotion", "Memory Light Dreaming", "Memory REM Dreaming"];
const FEATURE_CRONS = new Set([
  "persona-evolve", "afterthought", "consolidate-daily", "auto-accept-stale",
  "embedding-drain", "emotion-refine", "post-turn-refine", "supersession-scan", "classify-recent", "rem-dream",
  "skill-miner", "discover-semantic-links", "gc-run",
]);
const COMMANDS = new Map([["internal", FEATURE_CRONS], ["obsidian", new Set(["morning-review", "evening-review"])]]);
// How the plugin names its jobs: `plur1bus <feature>`, with the agent behind it where there are several. The reviews and two
// jobs of its earlier setup script have names of their own, and what a host cannot run carries the suffix.
const PLUGIN_NAMES = /^(?:plur1bus (?<feature>[a-z-]+)(?: [\w-]{1,64})?|plur1bus-(?:semantic-discover|rem-dream)-daily|PLUR1BUS (?:Morning|Evening Deep) Review(?: - .*)?)$/;
const BLOCKED_SUFFIX = " [plur1bus:host-dispatch-unavailable]";
const RUNNERS = /(?:^|[\\/])(?:run-feature-cron\.mjs|plur1bus-feature-cron)$/;

function record(value: unknown): Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value) ? value as Record<string, unknown> : {};
}

/** Whether the job runs a command of the plugin, whatever it is called: a chat command, or the script that stands for it. */
function runsFeature(payload: Record<string, unknown>): boolean {
  if (Array.isArray(payload.argv)) return payload.argv.some((word) => RUNNERS.test(String(word)));
  const [command, area = "", feature = ""] = String(payload.message ?? "").split("\n", 1)[0]!.trim().split(" ");
  return command === "/plur1bus" && COMMANDS.get(area)?.has(feature) === true;
}

export function isManagedCron(id: string, name: string, declarationKey = "", payload: Record<string, unknown> = {}): boolean {
  if (MANAGED_PREFIXES.some((p) => id.startsWith(p) || declarationKey.startsWith(p))) return true;
  if (MANAGED_NAMES.includes(name) || MANAGED_NAMES.includes(id)) return true;
  if (FEATURE_CRONS.has(id) || FEATURE_CRONS.has(name)) return true;
  const named = PLUGIN_NAMES.exec(name.endsWith(BLOCKED_SUFFIX) ? name.slice(0, -BLOCKED_SUFFIX.length) : name);
  if (named && (named.groups?.feature === undefined || FEATURE_CRONS.has(named.groups.feature))) return true;
  return runsFeature(payload);
}

/** When a job runs, in words. A schedule that waits for a command says only that: the command is the user's. */
function scheduleText(schedule: Record<string, unknown>): string {
  switch (schedule.kind) {
    case "cron": return schedule.tz ? `${schedule.expr} (${schedule.tz})` : String(schedule.expr ?? "");
    case "every": return `every ${Number(schedule.everyMs) / 1000} s`;
    case "at": return `at ${schedule.at}`;
    default: return typeof schedule.kind === "string" ? schedule.kind : "";
  }
}

/** What OpenClaw keeps of a job beside the columns it searches by. */
function definition(row: Record<string, unknown>): Record<string, unknown> {
  try {
    return record(JSON.parse(String(row.job_json ?? "{}")));
  } catch {
    return {};
  }
}

export async function readOpenclawCronJobs(root: string, sourceReader?: SourceReader): Promise<{ userJobs: OpenclawCronJob[]; excludedCount: number }> {
  const reader = sourceReader ?? await SourceReader.local();
  const p = reader.paths.join(root, "state", "openclaw.sqlite");
  if (!await reader.isFile(p)) return { userJobs: [], excludedCount: 0 };
  return reader.sqlite(p, h => {
    const tables = sqliteTables(h.db);
    if (!tables.includes("cron_jobs")) return { userJobs: [], excludedCount: 0 };
    const rows = h.db.prepare("SELECT * FROM cron_jobs").all() as Record<string, unknown>[];
    const userJobs: OpenclawCronJob[] = [];
    let excludedCount = 0;
    for (const r of rows) {
      const id = String(r.job_id ?? r.id ?? "");
      const name = String(r.name ?? id);
      const job = definition(r);
      const { mode, channel } = record(job.delivery);
      const schedule = r.schedule ? String(r.schedule) : scheduleText(record(job.schedule));
      const deliver = r.deliver ?? r.delivery ?? (mode === "announce" ? channel ?? mode : mode);
      if (isManagedCron(id, name, String(r.declaration_key ?? ""), record(job.payload))) {
        excludedCount++;
        continue;
      }
      userJobs.push({
        id,
        schedule,
        deliverKind: deliverKind(deliver ? String(deliver) : null),
        status: "deferred",
      });
    }
    userJobs.sort((a, b) => a.id.localeCompare(b.id));
    return { userJobs, excludedCount };
  });
}
