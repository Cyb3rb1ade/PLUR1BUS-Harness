// What the page "Memories" asks the API and what it makes of the answers. Nothing is drawn in here.
//
// Of the memory methods a browser may call memory.list, memory.show, memory.forget and memory.curation.* (WEB_CORE_METHODS in
// packages/api/src/rpc-route.ts). Correcting, adding and recalling a memory are not among them, so the page does not offer them.
// No call names a `caller`: who asks is for the API to know from the sign-in (docs/web-ui.md, F1).
import { failureOf, getApi, roleIn, type Failure } from "../../pages/common/load.ts";
import { readAgents } from "../../pages/agents/model.ts";
import type { CurationRecord, MemoryCard, MemoryListResult } from "../../pages/memory/rpc-types.ts";
import type { RpcMethods, RpcOptions } from "../../api/index.ts";

declare module "../../api/index.ts" {
  interface RpcMethods {
    "memory.forget": { params: { agentId: string; id: string }; result: { id: string; archived: boolean; tombstoneId: string | null; alreadyForgotten: boolean } };
  }
}

export type Agent = { id: string; name: string };
/** A memory, and the agent whose memory answered with it. */
export type Known = { card: MemoryCard; agent: Agent };
export type Trouble = { agent: Agent; failure: Failure };

/** Most cards of one answer (rpc.schema.json, memory.list `limit`). */
const MAX = 100;
const STEP = 30;
const AT_ONCE = 4;

const aborted = (e: unknown): boolean => (e as { kind?: unknown } | null)?.kind === "aborted";

/** One call. The page asks every agent on its own, and the API allows 60 calls at once and 10 more a second (packages/api/src/rate-limit.ts).
 *  When it says "slow down", nothing was done yet: the page waits as long as it is told and asks again. */
async function ask<M extends string>(method: M, params: RpcMethods[M]["params"], opts: RpcOptions = {}): Promise<RpcMethods[M]["result"]> {
  for (let tries = 1; ; tries++) {
    try { return await getApi().rpc(method, params, opts); } catch (e) {
      const { status, retryAfterSeconds: wait } = (e ?? {}) as { status?: unknown; retryAfterSeconds?: unknown };
      if (status !== 429 || typeof wait !== "number" || wait > 5 || tries === 5) throw e;
      await new Promise((done) => { setTimeout(done, wait * 1000); });
    }
  }
}

/** Why a call failed, in the kinds the page tells apart. `failureOf` counts a lost connection as "not available"; for a person that is
 *  something to try again. A refusal of the parameters is the other way round: they are what docs/rpc.md asks for except `caller`, so it
 *  means that this server does not offer the call to a browser yet, and asking again does not change that. */
export function reasonOf(e: unknown): Failure {
  const x = (e ?? {}) as { errorCode?: unknown; reason?: unknown };
  if (x.errorCode === "E_INVALID_PARAMS") return { kind: "unavailable", message: "" };
  const f = failureOf(e);
  if (f.kind !== "unavailable" || x.errorCode === "E_NOT_AVAILABLE") return f;
  const missing = (e as { kind?: unknown }).kind === "rpc-error" || ["http-404", "http-405", "http-501", "route"].includes(String(x.reason));
  return missing ? f : { kind: "error", message: f.message };
}

/** `fn` for every item, a few at a time. */
async function each<T>(items: readonly T[], fn: (item: T) => Promise<void>): Promise<void> {
  const queue = [...items];
  await Promise.all(Array.from({ length: Math.min(AT_ONCE, queue.length) }, async () => { for (let x = queue.shift(); x !== undefined; x = queue.shift()) await fn(x); }));
}

/** What an agent is called when its name is not known here. */
export const nameFromId = (id: string): string => id.charAt(0).toUpperCase() + id.slice(1);

/** The agents this person may read (`agent.list`), with the names from the settings for those who may read these. An archived agent is one of
 *  them: what it knows is still there. */
export async function loadAgents(role: string | undefined, signal: AbortSignal): Promise<Agent[]> {
  const [answer, names] = await Promise.all([
    ask("agent.list", {}, { write: false, signal }) as Promise<{ agents?: unknown } | null>,
    roleIn(role, ["owner", "admin"]) ? readAgents(signal).then((d) => new Map(d.agents.map((a) => [a.id, a.name])), () => new Map<string, string>()) : new Map<string, string>(),
  ]);
  const listed = Array.isArray(answer?.agents) ? (answer.agents as { agentId?: unknown; lifecycle?: { deleted?: unknown } }[]) : [];
  return listed.flatMap((a) => {
    if (typeof a?.agentId !== "string" || a.agentId === "" || a.lifecycle?.deleted === true) return [];
    const name = names.get(a.agentId) ?? a.agentId;
    return [{ id: a.agentId, name: name === a.agentId ? nameFromId(name) : name }];
  });
}

/** `topic` or a time window, never both and never neither: the core refuses that (packages/core/src/memory-ops.ts). */
type Query = { topic: string } | { since: number; until?: number };
const list = (agent: Agent, q: Query, limit: number, signal: AbortSignal): Promise<MemoryListResult> => ask("memory.list", { agentId: agent.id, ...q, limit }, { write: false, signal });

export const isDream = (k: Known): boolean => k.card.origin === "dream";
/** What a memory is a copy of, or the memory itself: a shared copy and its original are the same knowledge. */
const originOf = (k: Known): string => k.card.sourceId ?? k.card.id;
const at = (k: Known): number => k.card.createdAt ?? -Infinity;

/** Keeps one of a memory and its shared copies: the original when it is there, as the engine does within one agent. */
function add(to: Map<string, Known>, k: Known): void {
  const had = to.get(originOf(k));
  if (had === undefined || (had.card.sourceId !== undefined && k.card.sourceId === undefined)) to.set(originOf(k), k);
}

type Source = { agent: Agent; until: number | null; more: boolean; failure: Failure | null; ended: boolean };

/** The memories of all agents as one list, newest first, fetched in parts. Every agent is asked on its own and answers with its own page, so
 *  the list shows only what is newer than the oldest answer of each agent that has more: nothing is ever put in between later. */
export class Feed {
  readonly #sources: Source[];
  readonly #cards = new Map<string, Known>();
  constructor(agents: readonly Agent[]) { this.#sources = agents.map((agent) => ({ agent, until: null, more: true, failure: null, ended: false })); }

  #horizon(): number { return Math.max(-Infinity, ...this.#sources.filter((s) => s.more && s.failure === null && s.until !== null).map((s) => s.until!)); }

  /** The next part. An agent that failed is asked again. */
  async load(signal: AbortSignal, step = STEP): Promise<void> {
    const horizon = this.#horizon();
    await each(this.#sources.filter((s) => s.more && (s.failure !== null || s.until === null || s.until >= horizon)), async (s) => {
      try { await this.#next(s, signal, step); s.failure = null; } catch (e) { if (aborted(e)) throw e; s.failure = reasonOf(e); }
    });
  }

  async #next(s: Source, signal: AbortSignal, step: number): Promise<void> {
    for (let limit = Math.min(step, MAX); ; limit = MAX) {
      const answer = await list(s.agent, { since: 0, ...(s.until === null ? {} : { until: s.until }) }, limit, signal);
      const times = answer.items.flatMap((c) => (c.createdAt === null ? [] : [c.createdAt]));
      for (const card of answer.items) add(this.#cards, { card, agent: s.agent });
      const oldest = times.length === 0 ? null : Math.min(...times);
      if (!answer.truncated) { s.more = false; return; }
      // `until` includes its own moment, so a page overlaps the one before. When a whole page is from that one moment (an import), the
      // largest page is tried; when that does not get past it either, the list ends here and says so.
      if (oldest !== null && (s.until === null || oldest < s.until)) { s.until = oldest; return; }
      if (limit === MAX) { s.more = false; s.ended = true; return; }
    }
  }

  #shown(dreams: boolean): Known[] {
    const horizon = this.#horizon();
    return [...this.#cards.values()].filter((k) => isDream(k) === dreams && at(k) >= horizon).sort((a, b) => at(b) - at(a) || (a.card.id < b.card.id ? -1 : 1));
  }
  get known(): Known[] { return this.#shown(false); }
  get dreams(): Known[] { return this.#shown(true); }
  get more(): boolean { return this.#sources.some((s) => s.more && s.failure === null); }
  /** Something older exists that this list cannot reach. */
  get ended(): boolean { return this.#sources.some((s) => s.ended); }
  /** How far back everything has been looked through; null when that is to the beginning. */
  get back(): number | null { const h = this.#horizon(); return Number.isFinite(h) ? h : null; }
  get troubles(): Trouble[] { return this.#sources.flatMap((s) => (s.failure === null ? [] : [{ agent: s.agent, failure: s.failure }])); }
  get allFailed(): boolean { return this.#cards.size === 0 && this.#sources.length > 0 && this.#sources.every((s) => s.failure !== null); }
}

/** Without accents, capitals and double spaces: "Mueller" is not "Müller", but "muller" is. */
const fold = (s: string): string => s.normalize("NFKD").replace(/\p{M}/gu, "").toLowerCase().replace(/ß/g, "ss").replace(/\s+/g, " ").trim();

/** `truncated`: there are more cards than were asked for; a deeper look (`DEEP_LOOK`) reaches more of them. */
export type Found = { hits: Known[]; near: Known[]; truncated: boolean; limit: number; troubles: Trouble[] };
export const FIRST_LOOK = 40;
export const DEEP_LOOK = MAX;

/** `memory.list` with a topic sorts by similarity and always answers with the nearest cards, however far away they are. So the page keeps two
 *  things apart: memories that contain every word that was typed, and those that are merely close. */
export async function search(agents: readonly Agent[], query: string, signal: AbortSignal, limit = FIRST_LOOK): Promise<Found> {
  const cards = new Map<string, Known>();
  const troubles: Trouble[] = [];
  let truncated = false;
  await each(agents, async (agent) => {
    try {
      const answer = await list(agent, { topic: [...query].slice(0, 500).join("") }, limit, signal);
      for (const card of answer.items) add(cards, { card, agent });
      truncated ||= answer.truncated;
    } catch (e) { if (aborted(e)) throw e; troubles.push({ agent, failure: reasonOf(e) }); }
  });
  const words = fold(query).split(/[^\p{L}\p{N}]+/u).filter((w) => w !== "");
  const hit = (k: Known): boolean => { const s = fold(`${k.card.text} ${k.card.summary}`); return words.length > 0 && words.every((w) => s.includes(w)); };
  const all = [...cards.values()].sort((a, b) => (b.card.score ?? -1) - (a.card.score ?? -1));
  return { hits: all.filter(hit), near: all.filter((k) => !hit(k)), truncated, limit, troubles };
}

const MIN_SHARED = 20;
/** Whether two texts say the same thing in the same words: they are equal, or one contains the other. A long message is stored as a whole and
 *  in pieces (docs/user/de/erinnerungen.md, "Was Vergessen tut"). A few words in common are not enough. */
export function saysTheSame(a: string, b: string): boolean {
  const [short, long] = [a, b].map((s) => fold(s).replace(/^[\s"'„“”»«]+|[\s"'„“”»«.!?…]+$/gu, "")).sort((x, y) => x.length - y.length) as [string, string];
  return short !== "" && (short === long || (short.length >= MIN_SHARED && long.includes(short)));
}

/** Who may forget what (docs/rbac.md, `memory.forget`), as far as a browser can know it: a button that the server would refuse is not shown. */
export class Rights {
  readonly #role: string | undefined;
  readonly #agents: ReadonlyMap<string, Agent>;
  readonly #used = new Set<string>();
  readonly #refused = new Set<string>();
  constructor(role: string | undefined, agents: readonly Agent[]) { this.#role = role; this.#agents = new Map(agents.map((a) => [a.id, a])); }

  /** Memories of the workspace are served only to somebody who may use the agent, so they prove that right for an operator. */
  saw(items: readonly Known[]): void { for (const k of items) if (k.card.scope === "workspace") this.#used.add(k.agent.id); }
  /** The server said no: from now on nothing of this agent has a button. */
  refuse(agent: Agent): void { this.#refused.add(agent.id); }

  /** The agent through which this person can forget the memory, or null. A shared copy can only be withdrawn by the agent that shared it;
   *  everything else, also what is stored for the person alone, lies with the agent that answered with it. */
  through({ card, agent }: Known): Agent | null {
    const owner = card.sharedBy === undefined ? agent : this.#agents.get(card.sharedBy);
    if (owner === undefined || this.#refused.has(owner.id) || this.#role === "viewer") return null;
    return this.#role === "operator" && !this.#used.has(owner.id) ? null : owner;
  }
}

export type Forgotten =
  /** `how`: the server says that it is done, or that it was forgotten before; that there is no such memory; or it did not say anything clear, but
   *  the memory is no longer to be found. `archived`: a copy of the text went to the archive. `copy`: it was a shared copy, the agent that
   *  shared it keeps its own. `rest`: other memories that say the same; `checked` false when not every agent answered that question. */
  | { ok: true; how: "done" | "already" | "gone" | "unconfirmed"; archived: boolean; copy: boolean; rest: Known[]; checked: boolean }
  | { ok: false; why: "denied" | "still-there" | "unclear" };

/** Forgets one memory and finds out what is true afterwards. An error does not mean that nothing happened: the engine reports one as well when
 *  the memory is forgotten and only the entry in its log failed, and an answer can get lost. So the memory itself is asked for. */
export async function forget(k: Known, through: Agent, agents: readonly Agent[]): Promise<Forgotten> {
  const at = { agentId: through.id, id: k.card.id };
  let how: "done" | "already" | "gone" | "unconfirmed" = "unconfirmed", archived = false;
  try {
    const answer = await ask("memory.forget", at) as { archived?: unknown; alreadyForgotten?: unknown } | null;
    archived = answer?.archived === true;
    if (answer?.alreadyForgotten === true) how = "already"; else if (archived) how = "done";
  } catch (e) {
    const { kind } = reasonOf(e);
    if (kind === "forbidden") return { ok: false, why: "denied" };
    if (kind === "not-found") how = "gone";
  }
  if (how === "gone" || how === "unconfirmed") {
    try { await ask("memory.show", at, { write: false }); return { ok: false, why: "still-there" }; } catch (e) { if (reasonOf(e).kind !== "not-found") return { ok: false, why: "unclear" }; }
  }
  return { ok: true, how, archived, copy: k.card.sharedBy !== undefined, ...await sameElsewhere(k, agents) };
}

/** The other memories that say the same as `k`, in every agent. */
async function sameElsewhere(k: Known, agents: readonly Agent[]): Promise<{ rest: Known[]; checked: boolean }> {
  const found = new Map<string, Known>();
  let checked = true;
  await each(agents, async (agent) => {
    try {
      const { items } = await list(agent, { topic: [...k.card.text].slice(0, 1000).join("") }, FIRST_LOOK, AbortSignal.timeout(8000));
      for (const card of items) if (card.id !== k.card.id && saysTheSame(card.text, k.card.text)) found.set(card.id, { card, agent });
    } catch { checked = false; }
  });
  return { rest: [...found.values()], checked };
}

export type Question = { id: string; kind: CurationRecord["status"]; text: string; agent: Agent };
export type Questions = { items: Question[]; more: boolean; troubles: Trouble[] };
/** Contradictions first, then what may be out of date, then what an agent would like to remember. */
const ORDER: Readonly<Record<Question["kind"], number>> = { conflict: 0, stale: 1, candidate: 2 };

/** Whether the role can have questions at all (docs/rbac.md, `agent.manage`): the others are not asked, and no refusal ends up in the audit. */
export const mayReview = (role: string | undefined): boolean => roleIn(role, ["owner", "admin", "member"]);

const questionsOf = async (agent: Agent, signal?: AbortSignal): Promise<{ items: Question[]; truncated: boolean }> => {
  const answer = await ask("memory.curation.list", { agentId: agent.id, limit: MAX }, { write: false, ...(signal ? { signal } : {}) });
  // A kind this page has no words for is left to expert mode.
  return { items: answer.items.filter((r) => Object.hasOwn(ORDER, r.status) && r.text.trim() !== "").map((r) => ({ id: r.id, kind: r.status, text: r.text, agent })), truncated: answer.truncated };
};

/** What the agents want to know (`memory.curation.list`), all agents in one queue. */
export async function loadQuestions(agents: readonly Agent[], signal: AbortSignal): Promise<Questions> {
  const out: Questions = { items: [], more: false, troubles: [] };
  const per = new Map<string, Question[]>();
  await each(agents, async (agent) => {
    try { const r = await questionsOf(agent, signal); per.set(agent.id, r.items); out.more ||= r.truncated; } catch (e) { if (aborted(e)) throw e; out.troubles.push({ agent, failure: reasonOf(e) }); }
  });
  out.items = agents.flatMap((a) => per.get(a.id) ?? []).sort((a, b) => ORDER[a.kind] - ORDER[b.kind]);
  return out;
}

export type Answered = "done" | "already" | "denied" | "still-open" | "unclear";
/** Keeps or drops what a question is about. As with forgetting, an error is followed by a look at what is true now. */
export async function answer(q: Question, action: "keep" | "drop"): Promise<Answered> {
  try { await ask("memory.curation.resolve", { agentId: q.agent.id, id: q.id, action }); return "done"; } catch (e) {
    const kind = reasonOf(e).kind;
    if (kind === "forbidden") return "denied";
    if (kind === "not-found") return "already";
    try { return (await questionsOf(q.agent)).items.some((x) => x.id === q.id) ? "still-open" : "already"; } catch { return "unclear"; }
  }
}
