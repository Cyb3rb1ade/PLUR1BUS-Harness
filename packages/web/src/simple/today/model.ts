// What Today says, worked out from what the API answered (pure: no DOM, no calls). Two rules run through all of it: a sentence is only said
// when an answer proves it ("Alles läuft" needs every part to be known and well), and a part the person may not see is left out, not guessed.
import { parseCoreStatus, type CoreStatus } from "../../pages/doctor/model.ts";
import { parseReport } from "../../pages/doctor/report.ts";

/** One answer the page is made of. `hidden`: this person or this installation does not have it. `failed`: it should be there and did not come. */
export type Part<T> = { kind: "wait" } | { kind: "ok"; value: T } | { kind: "hidden" } | { kind: "failed" };
export const WAIT = { kind: "wait" } as const;

const isObj = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);
const text = (v: unknown): string | null => (typeof v === "string" && v.trim() !== "" ? v : null);

/** Runs one call for a Part; `null` from `read` means the answer had another shape than the documented one. */
export function settle<T>(result: PromiseSettledResult<unknown>, read: (v: unknown) => T | null): Part<T> {
  if (result.status === "fulfilled") {
    const value = read(result.value);
    return value === null ? { kind: "failed" } : { kind: "ok", value };
  }
  const e = isObj(result.reason) || result.reason instanceof Error ? (result.reason as { kind?: unknown; code?: unknown; reason?: unknown }) : {};
  if (e.kind === "forbidden") return { kind: "hidden" };
  // "not served" is about this installation; a lost connection or a core that is down is a failure the person should hear about.
  if (e.kind === "rpc-error" && e.code === -32601) return { kind: "hidden" };
  if (e.kind === "unavailable" && (e.reason === "route" || e.reason === "http-404")) return { kind: "hidden" };
  return { kind: "failed" };
}

// ---- agents ---------------------------------------------------------------------------------------------------------

export const DOINGS = ["idle", "recalling", "capturing", "checkpointing", "dreaming", "consolidating", "maintenance"] as const;
export type Doing = (typeof DOINGS)[number];
export type TodayAgent = { id: string; name: string; paused: boolean; doing: Doing };

export function readDoing(v: unknown): Doing {
  const state = isObj(v) ? v.state : undefined;
  return (DOINGS as readonly unknown[]).includes(state) ? (state as Doing) : "idle";
}

/** `GET /api/v1/agents`: only the agents this person may see. Archived and deleted ones do not belong on the page. */
export function readAgentList(v: unknown): TodayAgent[] | null {
  if (!isObj(v) || !Array.isArray(v.agents)) return null;
  const out: TodayAgent[] = [];
  for (const a of v.agents) {
    if (!isObj(a) || text(a.agentId) === null) continue;
    const life = isObj(a.lifecycle) ? a.lifecycle : {};
    if (life.archived === true || life.deleted === true) continue;
    out.push({ id: a.agentId as string, name: a.agentId as string, paused: life.paused === true, doing: readDoing(a.activity) });
  }
  return out;
}

/** The names people gave their agents (configuration, only for those who may read it); without them the id is the name. */
export function nameAgents(agents: readonly TodayAgent[], names: ReadonlyMap<string, string>): TodayAgent[] {
  return agents.map((a) => ({ ...a, name: names.get(a.id) ?? a.name })).sort((a, b) => a.name.localeCompare(b.name));
}

// ---- channels -------------------------------------------------------------------------------------------------------

export type ChannelLook = "ok" | "retrying" | "broken" | "starting";
export type TodayChannel = { id: string; name: string; look: ChannelLook; agentId: string | null };

/** The channels in use: switched on and set up. One that is off is no problem and no news. */
export function readChannels(v: unknown): TodayChannel[] | null {
  if (!isObj(v) || !Array.isArray(v.channels)) return null;
  if (v.host === false) return [];
  const out: TodayChannel[] = [];
  for (const c of v.channels) {
    if (!isObj(c) || text(c.id) === null || c.enabled !== true || c.configured !== true) continue;
    const look: ChannelLook = c.state === "backoff" ? "retrying"
      : c.state === "failed" || c.state === "misconfigured" || c.state === "not-registered" || c.state === "stopped" ? "broken"
      : c.state === "running" ? (c.health === "failing" ? "broken" : "ok") : "starting";
    out.push({ id: c.id as string, name: text(c.displayName) ?? (c.id as string), look, agentId: null });
  }
  return out;
}

/** `channel.get`: the agent that answers there, when it is one agent for sure. */
export function readChannelAgent(v: unknown): string | null {
  return isObj(v) && isObj(v.behaviour) ? text(v.behaviour.agentId) : null;
}

// ---- health ---------------------------------------------------------------------------------------------------------

export type CoreLook = "ok" | "starting" | "down" | "memory-loading" | "memory-down";

export function coreLook(s: CoreStatus): CoreLook {
  if (s.process.state === "starting") return "starting";
  if (s.process.state !== "ready" && s.process.state !== "degraded") return "down";
  const models = s.engine.models ? [s.engine.models.embedder, s.engine.models.reranker] : [];
  if (models.some((m) => m.state === "failed") || s.engine.degraded !== null) return "memory-down";
  if (models.some((m) => m.state === "loading")) return "memory-loading";
  if (!s.engine.ready) return "memory-down";
  return s.process.state === "ready" ? "ok" : "down";
}
export const readCore = (v: unknown): CoreLook | null => { const s = parseCoreStatus(v); return s === null ? null : coreLook(s); };

/** Failed checks of the last report. A report without a single finished check proves nothing. */
export function readChecks(v: unknown): { failed: number } | null {
  const r = parseReport(v);
  const checks = r?.groups.flatMap((g) => g.checks).filter((c) => c.status !== "skipped") ?? [];
  return checks.length === 0 ? null : { failed: checks.filter((c) => c.status === "fail").length };
}

export type Trouble =
  | { kind: "core"; look: "unreachable" | "starting" | "down" }
  | { kind: "memory"; loading: boolean }
  | { kind: "channel"; channels: readonly TodayChannel[] }
  | { kind: "checks"; failed: number };

export type Health = { core: Part<CoreLook>; channels: Part<readonly TodayChannel[]>; checks: Part<{ failed: number }> };

/** The one thing that is wrong and matters most, or null. */
export function troubleOf(h: Health): Trouble | null {
  if (h.core.kind === "failed") return { kind: "core", look: "unreachable" };
  if (h.core.kind === "ok" && (h.core.value === "starting" || h.core.value === "down")) return { kind: "core", look: h.core.value };
  if (h.core.kind === "ok" && h.core.value !== "ok") return { kind: "memory", loading: h.core.value === "memory-loading" };
  if (h.channels.kind === "ok") {
    const away = h.channels.value.filter((c) => c.look === "retrying" || c.look === "broken");
    if (away.length > 0) return { kind: "channel", channels: away };
  }
  if (h.checks.kind === "ok" && h.checks.value.failed > 0) return { kind: "checks", failed: h.checks.value.failed };
  return null;
}

/** "Alles läuft" is only true when every part was asked, answered and is well. */
export function provenFine(h: Health): boolean {
  return h.core.kind === "ok" && h.channels.kind === "ok" && h.checks.kind === "ok" && troubleOf(h) === null;
}
export const healthSettled = (h: Health): boolean => h.core.kind !== "wait" && h.channels.kind !== "wait" && h.checks.kind !== "wait";

// ---- news ----------------------------------------------------------------------------------------------------------

export type NextJob = { name: string; agentId: string; at: number };

/** The person's own scheduled task that runs next, within a week. */
export function readNextJob(v: unknown, now: number): NextJob | "none" | null {
  if (!isObj(v) || !Array.isArray(v.jobs)) return null;
  let next: NextJob | null = null;
  for (const j of v.jobs) {
    if (!isObj(j) || j.kind !== "user" || j.enabled !== true || text(j.name) === null || text(j.agentId) === null || typeof j.nextRunAt !== "number") continue;
    if (j.nextRunAt <= now || j.nextRunAt > now + 7 * 86_400_000) continue;
    if (next === null || j.nextRunAt < next.at) next = { name: j.name as string, agentId: j.agentId as string, at: j.nextRunAt };
  }
  return next ?? "none";
}

export type Count = { n: number; more: boolean };
/** Sums `{ items, truncated }` answers (memory.list, memory.curation.list); `more` when one of them was cut off. Null when none could be read. */
export function readCount(parts: readonly Part<Count>[]): Part<Count> {
  if (parts.some((p) => p.kind === "wait")) return WAIT;
  const ok = parts.filter((p) => p.kind === "ok");
  if (ok.length === 0) return { kind: parts.some((p) => p.kind === "failed") ? "failed" : "hidden" };
  // A part that failed may hold more: then the number is a lower bound, like a list that was cut off.
  return { kind: "ok", value: { n: ok.reduce((n, p) => n + p.value.n, 0), more: ok.length < parts.length || ok.some((p) => p.value.more) } };
}
export function readItems(v: unknown): Count | null {
  return isObj(v) && Array.isArray(v.items) ? { n: v.items.length, more: v.truncated === true } : null;
}

export type PartOfDay = "morning" | "day" | "evening";
export function partOfDay(at: Date): PartOfDay {
  const h = at.getHours();
  return h >= 5 && h < 11 ? "morning" : h >= 11 && h < 18 ? "day" : "evening";
}

/** The name to greet with, or null when there is none worth saying ("Owner", the bare id). */
export function readMyName(v: unknown, id: string): string | null {
  if (!isObj(v) || !Array.isArray(v.users)) return null;
  const me = v.users.find((u) => isObj(u) && u.id === id) as Record<string, unknown> | undefined;
  const name = text(me?.displayName)?.trim() ?? null;
  if (name === null || name.length > 40) return null;
  const plain = name.toLowerCase();
  return plain === id.toLowerCase() || plain === String(me?.role ?? "").toLowerCase() ? null : name;
}

// ---- the live map --------------------------------------------------------------------------------------------------

export const MAX_AGENTS = 6;
export const MAX_CHANNELS = 5;
/** The browser this page runs in: the way to every agent that has no channel of its own. */
export const BROWSER = "browser";

export type MapAgent = TodayAgent & { waiting: boolean };
export type LiveMap = {
  channels: readonly TodayChannel[];
  agents: readonly MapAgent[];
  /** Agents that did not fit. */
  more: number;
  links: readonly { from: number; to: number; off: boolean }[];
};

/** Who is on the map: agents that wait for the person first, then the busy ones, then the others by name; paused ones last. */
export function liveMap(agents: readonly TodayAgent[], channels: readonly TodayChannel[], waiting: ReadonlySet<string>, browserName: string): LiveMap {
  const rank = (a: MapAgent): number => (a.waiting ? 0 : a.paused ? 3 : a.doing === "idle" ? 2 : 1);
  const all = agents.map((a): MapAgent => ({ ...a, waiting: waiting.has(a.id) }));
  const shown = [...all].sort((a, b) => rank(a) - rank(b) || a.name.localeCompare(b.name)).slice(0, MAX_AGENTS).sort((a, b) => a.name.localeCompare(b.name));
  // A channel that is away stays on the map even when there are many.
  const kept = [...channels].sort((a, b) => Number(a.look === "ok") - Number(b.look === "ok")).slice(0, MAX_CHANNELS - 1).sort((a, b) => a.name.localeCompare(b.name));
  const reached = new Set(kept.map((c) => c.agentId));
  const alone = shown.filter((a) => !reached.has(a.id));
  const rows = alone.length > 0 ? [...kept, { id: BROWSER, name: browserName, look: "ok", agentId: null } satisfies TodayChannel] : kept;
  const leadsTo = (c: TodayChannel): number[] => shown.flatMap((a, i) => ((c.id === BROWSER ? alone.includes(a) : c.agentId === a.id) ? [i] : []));
  // Each channel level with the agents it leads to, so that few wires cross.
  const height = (c: TodayChannel): number => { const to = leadsTo(c); return to.length === 0 ? shown.length : to.reduce((x, y) => x + y, 0) / to.length; };
  const list = [...rows].sort((a, b) => height(a) - height(b));
  const links = list.flatMap((c, from) => leadsTo(c).map((to) => ({ from, to, off: c.look === "broken" || c.look === "retrying" })));
  return { channels: list, agents: shown, more: all.length - shown.length, links };
}

/** The middle of row `i` of `n` equally high rows, in the 0..1000 units of the wires' viewBox. */
export const rowY = (i: number, n: number): number => Math.round(((i + 0.5) / Math.max(1, n)) * 1000);
/** A wire from the left edge to the right edge of its strip. */
export const wire = (y1: number, y2: number): string => `M0 ${y1} C50 ${y1} 50 ${y2} 100 ${y2}`;
