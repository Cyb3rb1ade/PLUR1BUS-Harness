// What a conversation shows, made from what the chat's controller knows (pages/chat/model.ts) and from what its transcript has no place for:
// answers that broke off, and the memories an agent looked up. Pure functions.
import type { Entry, Transcript } from "../../pages/chat/model.ts";
import type { SessionEvent } from "../../pages/chat/rpc-types.ts";

/** A memory the server handed to the agent in one turn. */
export type Memory = { id: string; text: string; at: number | null; outdated: boolean };
/** A turn without a finished answer: what had been written by then, and why it ended (null: not known). */
export type Ended = { text: string; error: string | null };

const RECORD = /<memory-record\b([^>]*)>\s*<quoted-evidence>([\s\S]*?)<\/quoted-evidence>/g;
const attribute = (attrs: string, name: string): string | null => new RegExp(`\\s${name}="([^"]*)"`).exec(attrs)?.[1] ?? null;
const plain = (s: string): string => s.replaceAll("&lt;", "<").replaceAll("&gt;", ">").replaceAll("&amp;", "&");

/** The memories of one event: the result of the agent's own look into its memory (`memory.recall`), the only place where the server names the
 *  memories of a turn. What it adds to every question by itself is not named (`turn.completed` says no more than whether that worked). */
export function memoriesIn(ev: SessionEvent): Memory[] {
  const output = ev.type === "tool.result" ? ev.data.output : undefined;
  if (typeof output !== "string" || !output.includes("memory-record")) return [];
  let result: { tool?: unknown; isError?: unknown; value?: { text?: unknown } | null } | null;
  try { result = JSON.parse(output) as typeof result; } catch { return []; }
  const text = result?.tool === "memory.recall" && result.isError === false ? result.value?.text : undefined;
  if (typeof text !== "string") return [];
  const out = new Map<string, Memory>();
  for (const [, attrs = "", evidence = ""] of text.matchAll(RECORD)) {
    const id = attribute(attrs, "id"), outdated = attribute(attrs, "status") === "superseded";
    const said = plain(outdated ? evidence.replace(/^\[superseded\] /, "") : evidence).trim();
    const at = Date.parse(attribute(attrs, "created-at") ?? "");
    if (id !== null && said !== "") out.set(id, { id, text: said, at: Number.isNaN(at) ? null : at, outdated });
  }
  return [...out.values()];
}

/** The turns that ended without an answer in a run of events. Their text counts only when the run holds the turn from its start. */
export function endedIn(events: readonly SessionEvent[]): Map<string, Ended> {
  const text = new Map<string, string>(), out = new Map<string, Ended>();
  for (const { turnId, type, data } of events) {
    if (turnId === null) continue;
    if (type === "turn.started") text.set(turnId, "");
    else if (type === "delta" && typeof data.text === "string" && text.has(turnId)) text.set(turnId, text.get(turnId)! + data.text);
    else if (type === "turn.failed") out.set(turnId, { text: text.get(turnId) ?? "", error: typeof data.error === "string" ? data.error : null });
  }
  return out;
}

/** running; done; stopped: by the person; restarted: the server went away under it; broken: anything else; silent: no answer, nobody knows why. */
export type AnswerState = "running" | "done" | "stopped" | "restarted" | "broken" | "silent";
export type Row =
  | { kind: "mine"; key: string; text: string }
  | { kind: "answer"; key: string; text: string; state: AnswerState; error: string | null; memories: readonly Memory[] }
  | { kind: "picture"; key: string; id: string };

export function stateOf(error: string | null): AnswerState {
  if (error === null) return "silent";
  return error === "cancelled" ? "stopped" : error === "core-restarted" || error === "aborted" ? "restarted" : "broken";
}

export type Known = {
  ended: ReadonlyMap<string, Ended>;
  memories: ReadonlyMap<string, readonly Memory[]>;
  /** The chat no longer exists on the server: nothing in it is running any more. */
  over: boolean;
};

/** Leaves out what belongs to expert mode: tools by name, changes of the model, messages taken back there. */
export function rowsOf(entries: readonly Entry[], running: Transcript["runningTurnId"], known: Known): Row[] {
  const rows: Row[] = [];
  const answered = new Set(entries.filter((e) => e.role === "assistant").map((e) => e.turnId));
  const memoriesOf = (turnId: string | null): readonly Memory[] => (turnId === null ? [] : known.memories.get(turnId) ?? []);
  for (const e of entries) {
    if (e.rewound) continue;
    if (e.outputId !== undefined) rows.push({ kind: "picture", key: e.id, id: e.outputId });
    else if (e.role === "user") {
      rows.push({ kind: "mine", key: e.id, text: e.text });
      if (e.turnId === null || answered.has(e.turnId) || (e.turnId === running && !known.over)) continue;
      const end = known.ended.get(e.turnId);
      rows.push({ kind: "answer", key: `ended:${e.turnId}`, text: end?.text ?? "", state: stateOf(end?.error ?? null), error: end?.error ?? null, memories: memoriesOf(e.turnId) });
    } else if (e.role === "assistant") {
      const error = e.state === "failed" ? (e.error ?? "") : null;
      const state = e.state === "running" ? (known.over ? "restarted" : "running") : error === null ? "done" : stateOf(error);
      rows.push({ kind: "answer", key: e.id, text: e.text, state, error, memories: memoriesOf(e.turnId) });
    }
  }
  return rows;
}

/** The name of a chat: the first words the person wrote in it. */
export function titleFrom(text: string): string {
  const line = (text.split(/\r?\n/).find((l) => l.trim() !== "") ?? "").replace(/\s+/g, " ").trim();
  const letters = [...line];
  if (letters.length <= 60) return line;
  const cut = letters.slice(0, 60).join("");
  const word = cut.lastIndexOf(" ");
  return `${(word > 30 ? cut.slice(0, word) : cut).trimEnd()} …`;
}
