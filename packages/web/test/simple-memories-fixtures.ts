// Fills the mock API for the simple view's page "Memories" with the people and sentences of the board S1Memories. The answers follow the rules
// of the real server, so that a call the core would refuse is refused here too: exactly one of `topic` and `since`, `until` only with `since`
// (packages/core/src/memory-ops.ts), at most 100 cards, no `caller` from a browser (docs/web-ui.md, F1). A list is newest first with an
// inclusive `until`, and a search by topic answers with the nearest cards however far away they are (crates/plur1bus-engine/src/ops/memory.rs).
import type { CurationRecord, MemoryCard, MemoryListResult } from "../src/pages/memory/rpc-types.ts";
import type { App } from "./harness.ts";
import { rpcError } from "./mock-rpc.ts";

/** Wednesday, half past two in Berlin. The page gets this as its clock, so "today" does not depend on when the test runs. */
export const NOW = Date.UTC(2026, 11, 30, 13, 20);
const HOUR = 3_600_000;
/** A moment `days` ago at `h`:`m` in Berlin (UTC+1 in winter). */
export const day = (days: number, h: number, m = 0): number => Date.UTC(2026, 11, 30 - days, h - 1, m);

export type World = {
  /** Agent id -> what `memory.list` finds through that agent. */
  cards: Record<string, MemoryCard[]>;
  questions: Record<string, CurationRecord[]>;
  names: Record<string, string>;
};

export function card(id: string, text: string, createdAt: number | null, more: Partial<MemoryCard> = {}): MemoryCard {
  return { id, scope: "agent-private", text, summary: "", createdAt, origin: "user", epistemicStatus: null, ...more };
}
export function dream(id: string, text: string, createdAt: number): MemoryCard {
  return card(id, text, createdAt, { origin: "dream", epistemicStatus: "untrusted", summary: `Traum: ${text.slice(0, text.indexOf(". ") + 1)}` });
}

export const MAIL = "Die Rechnungen vom Büro kommen immer am Monatsanfang. Sie gehören in den Ordner Haushalt, und wenn eine fehlt, soll ich nachfragen. Letztes Jahr fehlte die vom Oktober. Danach hat es drei Wochen gedauert, bis alles stimmte. ";

export function world(): World {
  return {
    names: { bernd: "Bernd", quill: "Quill", atlas: "Atlas", forge: "Forge" },
    cards: {
      bernd: [
        card("m1", "Jonas hat am Freitag um 9:30 Uhr einen Zahnarzttermin.", day(0, 8, 12), { scope: "user" }),
        card("m4", "Du trinkst nachmittags keinen Kaffee mehr.", day(1, 19, 5), { scope: "user" }),
        card("m6", `Post und Rechnungen: So machen wir das ab jetzt.\n\n${MAIL.repeat(5).trim()}`, day(4, 9, 30), { summary: "Rechnungen kommen am Monatsanfang und gehören in den Ordner Haushalt." }),
        dream("d1", "Du brauchst abends mehr Ruhe. In den letzten zwei Wochen hast du nach 21 Uhr oft geschrieben, dass du eigentlich Schluss machen wolltest. Meistens kam dann noch eine Frage von einem Agenten dazwischen. An den Tagen ohne Fragen warst du früher fertig.", day(0, 2, 40)),
        dream("d3", "Freitags geht am meisten. An Freitagen hast du zuletzt am meisten fertig bekommen. Montags waren es vor allem Mails.", day(2, 2, 15)),
      ],
      quill: [
        card("m2", "In der Anleitung sprechen wir die Leser mit „Du“ an.", day(0, 11, 40)),
        dream("d2", "Zwei Projekte, eine Idee. Die Anleitung und der Podcast erklären gerade dasselbe: wie man anfängt. Quill und Atlas arbeiten daran, ohne voneinander zu wissen.", day(1, 1, 20)),
      ],
      atlas: [
        card("m3", "Die nächste Version soll Mitte Januar fertig sein.", day(0, 10, 5)),
        card("m7", "Mara kommt an Silvester zum Essen.", day(12, 18, 0), { scope: "workspace", sharedBy: "bernd", sourceId: "m7-own" }),
      ],
      forge: [card("m5", "Vor dem Aktualisieren immer erst sichern.", day(1, 16, 20))],
    },
    questions: {
      bernd: [
        { id: "q3", status: "candidate", text: "E-Mails nie ohne Rückfrage verschicken.", category: "workflow_preference" },
        { id: "q1", status: "conflict", text: "Mara kommt am Samstag.", category: null },
      ],
      quill: [{ id: "q2", status: "stale", text: "Die Leser sind alle Anfänger.", category: null }],
      atlas: [], forge: [],
    },
  };
}

/** How alike two texts are, very roughly: what a vector search would do is not the point, only that it always answers with something. */
function likeness(a: string, b: string): number {
  const parts = (s: string): Set<string> => { const x = s.toLowerCase(); return new Set(Array.from({ length: Math.max(1, x.length - 2) }, (_, i) => x.slice(i, i + 3))); };
  const x = parts(a), y = parts(b);
  let both = 0;
  for (const p of x) if (y.has(p)) both++;
  return both / Math.max(1, Math.min(x.size, y.size));
}

/** The answer to `memory.list`. */
export function listed(w: World, params: unknown): MemoryListResult {
  const p = params as { agentId: string; topic?: string; since?: number; until?: number; limit?: number; caller?: unknown };
  const wrong = (reason: string): never => { throw rpcError("E_INVALID_PARAMS", reason, reason); };
  if (p.caller !== undefined) wrong("caller");
  if ((p.topic === undefined) === (p.since === undefined) || (p.until !== undefined && p.since === undefined)) wrong("topic-xor-since");
  if (p.topic !== undefined && (p.topic.trim() === "" || p.topic.length > 2000)) wrong("topic");
  if (p.until !== undefined && p.until < p.since!) wrong("until-before-since");
  const limit = p.limit ?? 20;
  if (!Number.isInteger(limit) || limit < 1 || limit > 100) wrong("limit");
  const all = w.cards[p.agentId];
  if (all === undefined) throw rpcError("E_AGENT_UNKNOWN", "unknown agent", "not-registered");
  const found = p.topic !== undefined
    ? all.map((c) => ({ ...c, score: likeness(p.topic!, `${c.text} ${c.summary}`) })).sort((a, b) => b.score - a.score)
    : all.filter((c) => c.createdAt !== null && c.createdAt >= p.since! && c.createdAt <= (p.until ?? NOW)).sort((a, b) => b.createdAt! - a.createdAt!);
  return { agentId: p.agentId, items: found.slice(0, limit), truncated: found.length > limit };
}

const find = (w: World, agentId: string, id: string): MemoryCard | undefined => w.cards[agentId]?.find((c) => c.id === id);

/** Every method the page calls, over `w`; a test changes `w` or replaces a single handler afterwards. */
export function install({ server }: App, w: World): World {
  const { rpc } = server;
  const read = { write: false } as const;
  rpc.handle("approval.list", () => ({ approvals: [] }), read);
  rpc.handle("agent.list", () => ({ agents: Object.keys(w.cards).map((agentId) => ({ agentId, open: true, activity: { state: "idle", since: NOW }, lifecycle: { paused: false, archived: false, deleted: false } })) }), read);
  rpc.handle("config.get", () => ({ value: Object.fromEntries(Object.entries(w.names).map(([id, displayName]) => [id, { displayName }])), revision: "r1" }), read);
  rpc.handle("memory.list", (params) => listed(w, params), read);
  rpc.handle("memory.show", (params) => {
    const { agentId, id } = params as { agentId: string; id: string };
    const c = find(w, agentId, id);
    if (c === undefined) throw rpcError("E_NOT_FOUND", "card not found", "not-found");
    return { card: c };
  }, read);
  rpc.handle("memory.forget", (params) => {
    const { agentId, id } = params as { agentId: string; id: string };
    // A shared copy lies in a common pool: every agent of the workspace sees it, only the one that shared it can withdraw it.
    const holders = Object.keys(w.cards).filter((a) => find(w, a, id) !== undefined);
    const c = holders.length === 0 ? undefined : find(w, holders[0]!, id)!;
    if (c === undefined) throw rpcError("E_NOT_FOUND", "card not found", "not-found");
    if (c.sharedBy !== undefined ? c.sharedBy !== agentId : !holders.includes(agentId)) throw rpcError("E_DENIED", "denied", "denied");
    for (const a of holders) w.cards[a] = w.cards[a]!.filter((x) => x.id !== id);
    return { id, archived: true, tombstoneId: c.sharedBy === undefined ? `t-${id}` : null, alreadyForgotten: false };
  });
  rpc.handle("memory.curation.list", (params) => {
    const { agentId, limit = 100 } = params as { agentId: string; limit?: number };
    const all = w.questions[agentId] ?? [];
    return { agentId, items: all.slice(0, limit), truncated: all.length > limit };
  }, read);
  rpc.handle("memory.curation.resolve", (params) => {
    const { agentId, id, action } = params as { agentId: string; id: string; action: "keep" | "drop" };
    const all = w.questions[agentId] ?? [];
    if (!all.some((q) => q.id === id)) throw rpcError("E_NOT_FOUND", "not found", "not-found");
    w.questions[agentId] = all.filter((q) => q.id !== id);
    return { agentId, id, status: action === "keep" ? "promoted" : "demoted" };
  });
  return w;
}

/** `n` memories of one agent, an hour apart, the newest an hour ago. */
export const many = (agent: string, n: number, from = 1): MemoryCard[] => Array.from({ length: n }, (_, i) => card(`${agent}-${i + from}`, `Notiz ${i + from} von ${agent}.`, NOW - (i + from) * HOUR));

/** For test/simple-shots.ts, and the start of most tests. */
export async function seed(app: App): Promise<void> {
  await app.page.clock.setFixedTime(NOW);
  install(app, world());
}
