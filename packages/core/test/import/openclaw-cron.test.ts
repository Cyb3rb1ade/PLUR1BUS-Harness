// openclaw-cron.test.ts — which jobs of an OpenClaw database are a user's own (docs/import.md §2.2). The table is the one
// OpenClaw has had since 2026: the definition is in `job_json`, beside it the columns it is searched by.
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { readOpenclawCronJobs } from "../../src/import/importers/openclaw-cron.ts";
import { tempDir } from "../helpers/temp-dir.ts";

type Job = { name: string; declarationKey?: string; schedule?: unknown; payload?: unknown; delivery?: unknown };

function openclaw(jobs: Job[]): string {
  const root = tempDir("p1b-openclaw-cron-");
  mkdirSync(join(root, "state"));
  const db = new DatabaseSync(join(root, "state", "openclaw.sqlite"));
  db.exec(`CREATE TABLE cron_jobs (store_key TEXT NOT NULL, job_id TEXT NOT NULL, declaration_key TEXT, name TEXT NOT NULL,
    enabled INTEGER NOT NULL, agent_id TEXT, payload_kind TEXT NOT NULL, job_json TEXT NOT NULL, updated_at INTEGER NOT NULL,
    PRIMARY KEY (store_key, job_id)) STRICT`);
  const insert = db.prepare("INSERT INTO cron_jobs VALUES ('main', ?, ?, ?, 1, 'alpha', ?, ?, 1)");
  jobs.forEach((job, at) => {
    const payload = job.payload ?? { kind: "agentTurn", message: "tidy the inbox" };
    const definition = { id: `job-${at}`, name: job.name, schedule: job.schedule ?? { kind: "cron", expr: "0 9 * * *" }, payload, delivery: job.delivery };
    insert.run(`job-${at}`, job.declarationKey ?? null, job.name, (payload as { kind: string }).kind, JSON.stringify(definition));
  });
  db.close();
  return root;
}

describe("cron jobs of an OpenClaw database", () => {
  it("a user's job has its id, its schedule and the kind of its delivery, and nothing of what it says or to whom", async () => {
    const root = openclaw([
      { name: "inbox", schedule: { kind: "cron", expr: "0 9 * * 1", tz: "Europe/Berlin" }, delivery: { mode: "announce", channel: "telegram", to: "12345678" } },
      { name: "pulse", schedule: { kind: "every", everyMs: 3_600_000 }, delivery: { mode: "none" } },
      { name: "once", schedule: { kind: "at", at: "2027-01-01T08:00:00Z" } },
      { name: "watch", schedule: { kind: "on-exit", command: "make secret-target" } },
    ]);
    const { userJobs, excludedCount } = await readOpenclawCronJobs(root);
    assert.equal(excludedCount, 0);
    assert.deepEqual(userJobs, [
      { id: "job-0", schedule: "0 9 * * 1 (Europe/Berlin)", deliverKind: "telegram", status: "deferred" },
      { id: "job-1", schedule: "every 3600 s", deliverKind: "none", status: "deferred" },
      { id: "job-2", schedule: "at 2027-01-01T08:00:00Z", deliverKind: null, status: "deferred" },
      { id: "job-3", schedule: "on-exit", deliverKind: null, status: "deferred" },
    ]);
  });

  it("the jobs of the plugin and of OpenClaw itself are nobody's own, whatever name they were given", async () => {
    const command = (feature: string) => ({ kind: "command", argv: ["/usr/bin/node", "/x/scripts/run-feature-cron.mjs", "--agent", "alpha", "--feature", feature] });
    const managed: Job[] = [
      { name: "plur1bus consolidate-daily alpha" },
      { name: "plur1bus gc-run" },
      { name: "plur1bus post-turn-refine alpha" },
      { name: "plur1bus supersession-scan alpha" },
      { name: "plur1bus afterthought alpha [plur1bus:host-dispatch-unavailable]" },
      { name: "plur1bus-semantic-discover-daily" },
      { name: "plur1bus-rem-dream-daily" },
      { name: "PLUR1BUS Morning Review" },
      { name: "PLUR1BUS Evening Deep Review - Work" },
      // An operator may give a job of the plugin a name of his own. What it runs says whose it is.
      { name: "nightly memory", payload: { kind: "agentTurn", message: "/plur1bus internal consolidate-daily\n\nDelivery contract: …" } },
      { name: "morning", payload: { kind: "agentTurn", message: "/plur1bus obsidian morning-review" } },
      { name: "nightly", payload: command("rem-dream") },
      { name: "Memory Dreaming Promotion" },
      { name: "renamed", declarationKey: "memory-core:memory-dreaming-promotion" },
    ];
    const own: Job[] = [
      { name: "plur1bus notes for the week" },
      { name: "plur1bus rem-dream alpha and then some" },
      { name: "ask", payload: { kind: "agentTurn", message: "/plur1bus search holidays" } },
      { name: "tell", payload: { kind: "agentTurn", message: "What does /plur1bus internal rem-dream do?" } },
      { name: "script", payload: { kind: "command", argv: ["/usr/bin/node", "/x/backup.mjs", "--feature", "rem-dream"] } },
    ];
    const { userJobs, excludedCount } = await readOpenclawCronJobs(openclaw([...managed, ...own]));
    assert.deepEqual(userJobs.map((job) => job.id), own.map((_, at) => `job-${managed.length + at}`));
    assert.equal(excludedCount, managed.length);
  });

  it("a definition nobody can read is still one job of the user", async () => {
    const root = openclaw([{ name: "inbox" }]);
    const db = new DatabaseSync(join(root, "state", "openclaw.sqlite"));
    db.exec("UPDATE cron_jobs SET job_json = '{'");
    db.close();
    const { userJobs } = await readOpenclawCronJobs(root);
    assert.deepEqual(userJobs, [{ id: "job-0", schedule: "", deliverKind: null, status: "deferred" }]);
  });
});
