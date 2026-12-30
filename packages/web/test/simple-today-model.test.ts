// What Today may say and what it must not (src/simple/today/model.ts).
import assert from "node:assert/strict";
import { describe, test } from "node:test";
import { ForbiddenError, RpcError, UnavailableError } from "../src/api/errors.ts";
import {
  BROWSER, coreLook, liveMap, MAX_AGENTS, nameAgents, partOfDay, provenFine, readAgentList, readChannelAgent, readChannels, readChecks, readCore, readCount, readItems,
  readMyName, readNextJob, rowY, settle, troubleOf, wire, type Health, type TodayAgent,
} from "../src/simple/today/model.ts";

const ok = <T>(value: T): { kind: "ok"; value: T } => ({ kind: "ok", value });
const fine: Health = { core: ok("ok"), channels: ok([]), checks: ok({ failed: 0 }) };
const channel = (o: object): object => ({ id: "telegram", displayName: "Telegram", enabled: true, configured: true, state: "running", health: "ok", ...o });
const core = (o: { process?: string; ready?: boolean; degraded?: object | null; embedder?: string } = {}): unknown => ({
  process: { state: o.process ?? "ready" }, engine: { ready: o.ready ?? true, degraded: o.degraded ?? null, models: { embedder: { state: o.embedder ?? "ready", warming: false }, reranker: { state: "disabled", warming: false } } },
});
const agent = (id: string, o: Partial<TodayAgent> = {}): TodayAgent => ({ id, name: id, paused: false, doing: "idle", ...o });

describe("today: is everything running?", () => {
  test("only when every part was asked, answered and is well", () => {
    assert.equal(provenFine(fine), true);
    for (const part of ["core", "channels", "checks"] as const) for (const kind of ["wait", "hidden", "failed"] as const) assert.equal(provenFine({ ...fine, [part]: { kind } }), false, `${part} ${kind}`);
  });

  test("a failed check is trouble even while the core and the engine are well (what the Doctor banner misses)", () => {
    const h: Health = { ...fine, checks: ok({ failed: 2 }) };
    assert.equal(provenFine(h), false);
    assert.deepEqual(troubleOf(h), { kind: "checks", failed: 2 });
  });

  test("the most serious trouble is named first: core, memory, channel, checks", () => {
    const away = readChannels({ host: true, channels: [channel({ state: "backoff" })] })!;
    const all: Health = { core: { kind: "failed" }, channels: ok(away), checks: ok({ failed: 1 }) };
    assert.deepEqual(troubleOf(all), { kind: "core", look: "unreachable" });
    assert.deepEqual(troubleOf({ ...all, core: ok("down") }), { kind: "core", look: "down" });
    assert.deepEqual(troubleOf({ ...all, core: ok("memory-down") }), { kind: "memory", loading: false });
    assert.equal(troubleOf({ ...all, core: ok("ok") })?.kind, "channel");
    assert.equal(troubleOf({ ...all, core: ok("ok"), channels: ok([]) })?.kind, "checks");
    assert.equal(troubleOf({ core: { kind: "hidden" }, channels: { kind: "hidden" }, checks: { kind: "hidden" } }), null, "what a person may not see is no trouble to tell them");
  });

  test("the core's answer", () => {
    assert.equal(readCore(core()), "ok");
    assert.equal(readCore(core({ process: "starting" })), "starting");
    for (const p of ["orphaned", "stopping", "stopped", "crashed", "degraded", "something-new"]) assert.equal(readCore(core({ process: p })), "down", p);
    assert.equal(readCore(core({ ready: false })), "memory-down");
    assert.equal(readCore(core({ degraded: { reason: "x", capability: "recall" } })), "memory-down");
    assert.equal(readCore(core({ embedder: "loading", ready: false })), "memory-loading");
    assert.equal(readCore(core({ embedder: "failed" })), "memory-down");
    assert.equal(readCore({ process: "ready" }), null);
    assert.equal(coreLook({ process: { state: "ready" }, engine: { ready: true, degraded: null } }), "ok", "an engine that names no models yet is judged by `ready`");
  });

  test("a report without one finished check proves nothing", () => {
    assert.equal(readChecks({ groups: [{ id: "a", title: "A", checks: [{ id: "x", status: "skipped", summary: "s" }] }] }), null);
    assert.deepEqual(readChecks({ groups: [{ id: "a", title: "A", checks: [{ id: "x", status: "ok", summary: "s" }, { id: "y", status: "fail", summary: "s" }, { id: "z", status: "warn", summary: "s" }] }] }), { failed: 1 });
    assert.equal(readChecks("nope"), null);
  });
});

describe("today: answers", () => {
  test("no right and no such method hide a part; a lost connection and an odd answer are failures", () => {
    const rejected = (reason: unknown): PromiseSettledResult<unknown> => ({ status: "rejected", reason });
    assert.deepEqual(settle(rejected(new ForbiddenError("no", undefined, "E_DENIED")), () => 1), { kind: "hidden" });
    assert.deepEqual(settle(rejected(new RpcError(-32601, "no", undefined, "E_DENIED", "web-method")), () => 1), { kind: "hidden" });
    assert.deepEqual(settle(rejected(new UnavailableError("gone", "http-404")), () => 1), { kind: "hidden" });
    assert.deepEqual(settle(rejected(new UnavailableError("no net", "network")), () => 1), { kind: "failed" });
    assert.deepEqual(settle(rejected("text"), () => 1), { kind: "failed" });
    assert.deepEqual(settle({ status: "fulfilled", value: 1 }, () => null), { kind: "failed" });
    assert.deepEqual(settle({ status: "fulfilled", value: 1 }, (v) => v), ok(1));
  });

  test("agents: without archived and deleted ones, named where a name is known", () => {
    const list = readAgentList({ agents: [
      { agentId: "bernd", activity: { state: "capturing", since: 1 } }, { agentId: "old", activity: { state: "idle", since: 1 }, lifecycle: { paused: false, archived: true, deleted: false } },
      { agentId: "gone", lifecycle: { deleted: true } }, { agentId: "forge", activity: { state: "flying" }, lifecycle: { paused: true } }, { agentId: "" }, null,
    ] })!;
    assert.deepEqual(list, [agent("bernd", { doing: "capturing" }), agent("forge", { paused: true })]);
    assert.deepEqual(nameAgents(list, new Map([["bernd", "Zoe"]])).map((a) => a.name), ["forge", "Zoe"]);
    assert.equal(readAgentList([]), null);
  });

  test("channels: only those in use; one that is off is not away", () => {
    const list = readChannels({ host: true, channels: [
      channel({}), channel({ id: "off", enabled: false, state: "stopped" }), channel({ id: "bare", configured: false, state: "misconfigured" }), channel({ id: "sick", health: "failing" }),
      channel({ id: "lost", state: "failed" }), channel({ id: "again", state: "backoff" }), channel({ id: "soon", state: "starting", displayName: "" }),
    ] })!;
    assert.deepEqual(list.map((c) => [c.id, c.look]), [["telegram", "ok"], ["sick", "broken"], ["lost", "broken"], ["again", "retrying"], ["soon", "starting"]]);
    assert.equal(list[4]!.name, "soon");
    assert.deepEqual(readChannels({ host: false, channels: [channel({ state: "not-registered" })] }), [], "a core without channels has none, and none is away");
    assert.equal(readChannelAgent({ behaviour: { agentId: "bernd" } }), "bernd");
    assert.equal(readChannelAgent({ behaviour: null }), null);
  });

  test("the next task is one of the person's own, switched on and within a week", () => {
    const now = 1_000_000;
    const job = (o: object): object => ({ kind: "user", enabled: true, name: "Tagesblick", agentId: "quill", nextRunAt: now + 5000, ...o });
    assert.deepEqual(readNextJob({ jobs: [job({ name: "later", nextRunAt: now + 9000 }), job({}), job({ enabled: false, nextRunAt: now + 1 }), job({ kind: "agent", nextRunAt: now + 1 }), job({ nextRunAt: null }), job({ nextRunAt: now - 1 })] }, now), { name: "Tagesblick", agentId: "quill", at: now + 5000 });
    assert.equal(readNextJob({ jobs: [job({ nextRunAt: now + 8 * 86_400_000 })] }, now), "none");
    assert.equal(readNextJob({}, now), null);
  });

  test("counts add up; a list that was cut off or did not come makes the sum a lower bound", () => {
    assert.deepEqual(readItems({ items: [1, 2], truncated: false }), { n: 2, more: false });
    assert.deepEqual(readCount([ok({ n: 2, more: false }), ok({ n: 3, more: false })]), ok({ n: 5, more: false }));
    assert.deepEqual(readCount([ok({ n: 2, more: true }), { kind: "hidden" }]), ok({ n: 2, more: true }));
    assert.deepEqual(readCount([ok({ n: 2, more: false }), { kind: "failed" }]), ok({ n: 2, more: true }));
    assert.deepEqual(readCount([{ kind: "hidden" }, { kind: "failed" }]), { kind: "failed" });
    assert.deepEqual(readCount([]), { kind: "hidden" });
    assert.deepEqual(readCount([ok({ n: 1, more: false }), { kind: "wait" }]), { kind: "wait" });
  });

  test("the greeting uses a name a person gave, not a role and not an id", () => {
    const users = (displayName: string): unknown => ({ users: [{ id: "u1", displayName, role: "owner" }, { id: "u2", displayName: "Mara", role: "member" }] });
    assert.equal(readMyName(users("Alex"), "u1"), "Alex");
    for (const n of ["Owner", "owner", "U1", " ", "x".repeat(41)]) assert.equal(readMyName(users(n), "u1"), null, n);
    assert.equal(readMyName(users("Alex"), "nobody"), null);
    assert.deepEqual([4, 5, 10, 11, 17, 18, 23, 0].map((h) => partOfDay(new Date(2026, 11, 30, h))), ["evening", "morning", "morning", "day", "day", "evening", "evening", "evening"]);
  });
});

describe("today: the live map", () => {
  const telegram = { id: "telegram", name: "Telegram", look: "ok", agentId: "bernd" } as const;

  test("a channel leads to the agent that answers there, the browser to those without a channel", () => {
    const m = liveMap([agent("bernd"), agent("forge")], [telegram], new Set(["forge"]), "Browser");
    assert.deepEqual(m.channels.map((c) => c.id), ["telegram", BROWSER]);
    assert.deepEqual(m.links, [{ from: 0, to: 0, off: false }, { from: 1, to: 1, off: false }]);
    assert.deepEqual(m.agents.map((a) => a.waiting), [false, true]);
    assert.deepEqual(liveMap([agent("bernd")], [telegram], new Set(), "Browser").channels.map((c) => c.id), ["telegram"], "no browser row when every agent has a channel");
  });

  test("with many agents those who wait and those who work stay; the rest is counted", () => {
    const many = [..."abcdefghij"].map((id) => agent(id, id === "j" ? { doing: "dreaming" } : id === "a" ? { paused: true } : {}));
    const m = liveMap(many, [], new Set(["i"]), "Browser");
    assert.equal(m.agents.length, MAX_AGENTS);
    assert.deepEqual(m.agents.map((a) => a.id), ["b", "c", "d", "e", "i", "j"]);
    assert.equal(m.more, 4);
  });

  test("a channel that is away keeps its place, and its wire is marked", () => {
    const m = liveMap([agent("bernd")], [...["a", "b", "c", "d", "e"].map((id) => ({ ...telegram, id, name: id })), { ...telegram, id: "z", name: "z", look: "broken" as const }], new Set(), "Browser");
    assert.ok(m.channels.some((c) => c.id === "z"));
    assert.equal(m.links.find((l) => m.channels[l.from]!.id === "z")?.off, true);
  });

  test("wires meet the middle of their rows", () => {
    assert.deepEqual([rowY(0, 1), rowY(0, 2), rowY(1, 2), rowY(4, 5)], [500, 250, 750, 900]);
    assert.equal(wire(250, 500), "M0 250 C50 250 50 500 100 500");
  });
});
