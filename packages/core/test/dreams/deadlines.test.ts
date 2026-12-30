// dreams/scheduler deadlines (docs/dreams.md "Deadlines"): `auto-accept-stale` needs no model, so nothing that keeps the
// rest of the deep phase back keeps it. The Rust runner does the same: crates/plur1bus-core/src/dreams/deadline_tests.rs.
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { DAY, harness, HOUR, useTempDirs, type Harness } from "./helpers.ts";

const dirs = useTempDirs();
const DEADLINES = "auto-accept-stale";
const deep = (h: Harness, over: { trigger?: "manual" | "cron"; signal?: AbortSignal } = {}) =>
  h.sched.runPhase("alpha", "deep", { trigger: "manual", ...over });
const ran = (h: Harness) => h.engine.calls.map((c) => c.job);

describe("dreams scheduler: deadlines", () => {
  it("a quiet agent keeps them every night, and what waits for the phase is counted as before", async () => {
    const h = harness(dirs); h.captures("alpha", 2);
    await h.sched.start();
    for (const night of [1, 2]) {
      await h.advance(DAY, HOUR);
      const nights = h.store.listRuns({ agentId: "alpha", phase: "deep", limit: 10 });
      assert.equal(nights.length, night);
      const { outcome, reason, counts } = nights[0]!;
      assert.deepEqual({ outcome, reason, counts }, { outcome: "skipped", reason: "min_corpus", counts: { corpus: 2, minCorpus: 3, jobs: 1 } });
      assert.equal(h.engine.callsOf(DEADLINES), night);
    }
    assert.equal(h.engine.callsOf("consolidate-daily"), 0); assert.equal(h.engine.callsOf("gc-run"), 0);
    assert.equal(h.store.getSchedule("alpha", "deep")!.capturesAcc, 2);
    await h.sched.stop();
  });

  it("neither a missing model route nor an open breaker keeps them back", async () => {
    const h = harness(dirs, { over: { llmRoute: () => false } }); h.captures("alpha", 3);
    const without = await deep(h);
    assert.equal(without.outcome, "skipped"); assert.equal(without.reason, "no_llm_route"); assert.deepEqual(ran(h), [DEADLINES]);

    const b = harness(dirs, { over: { breakerSessions: 0 } }); b.captures("alpha", 3);
    const trips = await deep(b);
    assert.equal(trips.outcome, "aborted"); assert.equal(trips.reason, "breaker_sessions"); assert.deepEqual(ran(b), [DEADLINES]);
    const open = await deep(b);
    assert.equal(open.outcome, "skipped"); assert.equal(open.reason, "breaker_open"); assert.deepEqual(ran(b), [DEADLINES, DEADLINES]);
  });

  it("a job that fails before them ends the phase with its reason, and they are kept", async () => {
    const h = harness(dirs); h.captures("alpha", 3);
    h.engine.behaviours.set("consolidate-daily", () => ({ outcome: "failed", reason: "lancedb_locked" }));
    const r = await deep(h);
    assert.equal(r.outcome, "failed"); assert.equal(r.reason, "lancedb_locked"); assert.equal(r.counts.jobs, 2);
    assert.deepEqual(ran(h), ["consolidate-daily", DEADLINES], "gc-run stays with the phase");
  });

  it("one that is missed keeps nothing else back, and the run tells of it", async () => {
    const h = harness(dirs); h.captures("alpha", 3);
    h.engine.behaviours.set(DEADLINES, () => { throw Object.assign(new Error("kaputt"), { name: "EngineCrash" }); });
    const r = await deep(h);
    assert.equal(r.outcome, "failed"); assert.equal(r.reason, "engine_error"); assert.deepEqual(r.error, { message: "kaputt", name: "EngineCrash" });
    assert.deepEqual(ran(h), ["consolidate-daily", DEADLINES, "gc-run"]);

    const quiet = harness(dirs);
    quiet.engine.behaviours.set(DEADLINES, () => ({ outcome: "incomplete" }));
    const q = await deep(quiet);
    assert.equal(q.outcome, "failed"); assert.equal(q.reason, "incomplete:incomplete");
  });

  it("a run that went through is not repeated for them, and a cancelled one keeps none", async () => {
    const h = harness(dirs); h.captures("alpha", 3);
    assert.equal((await deep(h)).outcome, "completed");
    const again = await deep(h);
    assert.equal(again.reason, "idempotent"); assert.equal(h.engine.callsOf(DEADLINES), 1);

    const c = harness(dirs);
    const r = await deep(c, { signal: AbortSignal.abort() });
    assert.equal(r.outcome, "aborted"); assert.equal(r.reason, "cancelled"); assert.deepEqual(ran(c), []);
  });

  it("the other phases have none", async () => {
    const h = harness(dirs);
    for (const phase of ["light", "rem"] as const) {
      const r = await h.sched.runPhase("alpha", phase, { trigger: "manual" });
      assert.equal(r.reason, "min_corpus"); assert.equal("jobs" in r.counts, false);
    }
    assert.deepEqual(ran(h), []);
  });
});
