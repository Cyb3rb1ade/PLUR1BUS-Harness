import type { ReasoningChoice } from "./model-switch.ts";
// Transcript state of one chat: the persisted messages plus the live events of the session's stream. Pure functions on an
// immutable value, so the page (and the tests) can replace the whole transcript on every change.
import { outputReference } from "../surfaces/data.ts";
import type { SessionEvent, SessionMessage, TurnState } from "./rpc-types.ts";

export type Entry = {
  id: string;
  seq?: number;
  rewound?: boolean;
  command?: boolean;
  role: "user" | "assistant" | "system" | "tool";
  text: string;
  turnId: string | null;
  /** Assistant entries of a turn seen live only (history entries carry no state: they are simply finished). */
  state?: TurnState;
  error?: string;
  outputId?: string;
  /** Structured display metadata; the view translates it in the current language. */
  modelChange?: {model: string; reasoning: ReasoningChoice};
};

export type Transcript = {
  entries: readonly Entry[];
  /** Highest event seq applied; events with seq <= lastSeq are duplicates. */
  lastSeq: number;
  runningTurnId: string | null;
  /** Turns whose assistant message is already in `entries` (from history): their replayed events are skipped. */
  done: ReadonlySet<string>;
  /** Set when the chat was opened in the middle of a turn: the log is read again for that turn's partial reply, up to `until`. Whatever it says
   *  about other turns before that is history: it is in `entries` or further up, never something new at the end. */
  replay: { turnId: string; until: number } | null;
};

export const EMPTY_TRANSCRIPT: Transcript = { entries: [], lastSeq: 0, runningTurnId: null, done: new Set(), replay: null };

const turnKey = (turnId: string): string => `turn:${turnId}`;

/** From session.resume. With a running turn the log is replayed after `from` (the partial reply exists only as events). `older`: the chat
 *  begins before these messages, so model changes from before the first of them are left to the page they belong to. */
export function fromResume(r: { messages: readonly SessionMessage[]; runningTurnId: string | null; lastEventSeq: number; modelChanges?: readonly SessionEvent[]; older?: boolean; from?: number }): Transcript {
  return { ...history(r.messages, r.modelChanges ?? [], r.older === true), runningTurnId: r.runningTurnId,
    lastSeq: r.runningTurnId === null ? r.lastEventSeq : r.from ?? 0, replay: r.runningTurnId === null ? null : { turnId: r.runningTurnId, until: r.lastEventSeq } };
}

/** Puts an earlier page of the chat in front of what is shown. */
export function prepend(tr: Transcript, r: { messages: readonly SessionMessage[]; modelChanges?: readonly SessionEvent[]; older: boolean }): Transcript {
  const shown = new Set(tr.entries.map((e) => e.id));
  const page = history(r.messages.filter((m) => !shown.has(m.id)), (r.modelChanges ?? []).filter((c) => !shown.has(modelNoteId(c))), r.older);
  return { ...tr, entries: [...page.entries, ...tr.entries], done: new Set([...page.done, ...tr.done]) };
}

const modelNoteId = (ev: SessionEvent): string => `model-event:${ev.seq}`;

function history(messages: readonly SessionMessage[], modelChanges: readonly SessionEvent[], older: boolean): Pick<Transcript, "entries" | "done"> {
  const sorted = [...messages].sort((a, b) => a.seq - b.seq);
  const from = older ? (sorted[0]?.seq ?? 0) - 1 : 0;
  const done = new Set<string>();
  const entries: Entry[] = sorted.map((m) => {
    const turnId = m.turnId ?? null;
    if (m.role === "assistant" && turnId !== null) done.add(turnId);
    return { id: m.id, seq: m.seq, role: m.role, text: m.text, turnId, ...(m.rewound ? { rewound: true } : {}),
      ...(m.command ? { command: true } : {}) };
  });
  for (const event of modelChanges) {
    if (event.type !== "session.model.changed") continue;
    const after = typeof event.data.afterMessageSeq === "number" ? event.data.afterMessageSeq : 0;
    if (after < from) continue;
    const following = sorted.find(m=>m.seq > after);
    const index = following ? entries.findIndex(e=>e.id === following.id) : entries.length;
    entries.splice(index < 0 ? entries.length : index, 0, modelChangeEntry(event));
  }
  return { entries, done };
}

function modelChangeEntry(ev: SessionEvent): Entry {
  const choices=["default","off","minimal","low","medium","high","xhigh"];
  const chosen=ev.data.effectiveReasoning ?? ev.data.reasoning;
  const reasoning=typeof chosen === "string" && choices.includes(chosen) ? chosen : "default";
  return {id:modelNoteId(ev),role:"system",turnId:null,text:"",modelChange:{model:String(ev.data.displayName ?? ev.data.model ?? ev.data.profile ?? "?"),reasoning:reasoning as ReasoningChoice}};
}

const indexOfTurn = (entries: readonly Entry[], turnId: string): number => entries.findIndex((e) => e.id === turnKey(turnId));

function withTurn(tr: Transcript, turnId: string, change: (e: Entry) => Entry): readonly Entry[] {
  const i = indexOfTurn(tr.entries, turnId);
  if (i === -1) return [...tr.entries, change({ id: turnKey(turnId), role: "assistant", text: "", turnId, state: "running" })];
  return tr.entries.map((e, j) => (j === i ? change(e) : e));
}

export type Applied = { tr: Transcript; gap: boolean };

/** Applies one stream event. A duplicate (seq already seen) returns the same transcript; a gap (a seq was skipped) is
 *  reported and not applied, the caller then fetches the missing events with session.events. */
export function applyEvent(tr: Transcript, ev: SessionEvent): Applied {
  if (ev.seq <= tr.lastSeq) return { tr, gap: false };
  if (ev.seq !== tr.lastSeq + 1) return { tr, gap: true };
  const turnId = ev.turnId;
  if (tr.replay !== null && ev.seq <= tr.replay.until && turnId !== tr.replay.turnId) return { tr: { ...tr, lastSeq: ev.seq }, gap: false };
  let next: Transcript = { ...tr, lastSeq: ev.seq };
  if (ev.type === "session.model.changed") {
    const note=modelChangeEntry(ev);
    if(!tr.entries.some(e=>e.id===note.id))next={...next,entries:[...tr.entries,note]};
  }
  if (turnId !== null && !tr.done.has(turnId)) {
    switch (ev.type) {
      case "turn.started":
        next = { ...next, entries: withTurn(tr, turnId, (e) => e), runningTurnId: turnId };
        break;
      case "delta": {
        const text = ev.data.text;
        next = { ...next, entries: withTurn(tr, turnId, (e) => (typeof text === "string" ? { ...e, text: e.text + text } : e)) };
        break;
      }
      case "tool.call": {
        const name = typeof ev.data.name === "string" ? ev.data.name : "?";
        const id = typeof ev.data.id === "string" ? ev.data.id : String(ev.seq);
        next = { ...next, entries: [...withTurn(tr, turnId, (e) => e), { id: `tool:${turnId}:${id}`, role: "tool", text: name, turnId }] };
        break;
      }
      case "turn.completed":
        next = { ...next, entries: withTurn(tr, turnId, (e) => ({ ...e, state: "completed" })), runningTurnId: tr.runningTurnId === turnId ? null : tr.runningTurnId };
        break;
      case "turn.failed": {
        const error = typeof ev.data.error === "string" ? ev.data.error : "";
        next = { ...next, entries: withTurn(tr, turnId, (e) => ({ ...e, state: "failed", error })), runningTurnId: tr.runningTurnId === turnId ? null : tr.runningTurnId };
        break;
      }
      case "tool.result": {
        let value = ev.data.result ?? ev.data.value;
        if (typeof ev.data.output === "string") { try { value = JSON.parse(ev.data.output); } catch { /* text-only tool result */ } }
        const outputId = outputReference(value);
        if (outputId) next = { ...next, entries: [...next.entries, { id: `output:${ev.seq}`, role: "tool", text: "", turnId, outputId }] };
        break;
      }
    }
  }
  if (turnId !== null && ev.data.provider === "harness-command" && ["turn.started", "turn.completed", "turn.failed"].includes(ev.type)) {
    next = { ...next, entries: next.entries.map(entry => entry.turnId === turnId ? { ...entry, command: true } : entry) };
  }
  return { tr: next, gap: false };
}

/** The user's own message after session.submit answered. It goes before the assistant entry of its turn if the stream
 *  already created one, and never revives a turn that has finished. */
export function addUser(tr: Transcript, m: { id: string; text: string; turnId: string; state: TurnState }): Transcript {
  if (tr.entries.some((e) => e.id === m.id)) return tr;
  const command = tr.entries.some(entry => entry.turnId === m.turnId && entry.command);
  const user: Entry = { id: m.id, role: "user", text: m.text, turnId: m.turnId, ...(command ? { command: true } : {}) };
  const at = indexOfTurn(tr.entries, m.turnId);
  if (at !== -1) return { ...tr, entries: [...tr.entries.slice(0, at), user, ...tr.entries.slice(at)] };
  const placeholder: Entry[] = m.state === "running" && !tr.done.has(m.turnId) ? [{ id: turnKey(m.turnId), role: "assistant", text: "", turnId: m.turnId, state: "running" }] : [];
  return { ...tr, entries: [...tr.entries, user, ...placeholder], runningTurnId: placeholder.length > 0 ? m.turnId : tr.runningTurnId };
}

/** A local note in the transcript (e.g. "Model changed: …"): a system entry with its own id, never tied to a turn. */
export function addNotice(tr: Transcript, id: string, text: string): Transcript {
  if (tr.entries.some((e) => e.id === id)) return tr;
  return { ...tr, entries: [...tr.entries, { id, role: "system", text, turnId: null }] };
}
