// One open chat of the simple view. The controller of the chat page (pages/chat/controller.ts) does the talking: loading, following, sending,
// stopping, catching up. This hands it the chat API with three differences and keeps what its transcript has no place for.
//  - A chat opens with its newest messages. Without `beforeSeq` the server answers the oldest ones (docs/rpc.md, chat.get); what came before
//    the newest is loaded on request.
//  - An archived chat opens too. It can be read.
//  - The events come from the one stream of the simple view. When the server says that messages were missed (it has restarted), the chat is
//    asked again; the page and what is being typed stay.
import { effect, signal } from "@preact/signals";
import { isApiError, type Api, type EventsHandle, type RpcMethods, type RpcOptions } from "../../api/index.ts";
import { getApi } from "../../api/shared.ts";
import { getChatApi } from "../../pages/chat/api.ts";
import { ChatController, parseSessionEvent } from "../../pages/chat/controller.ts";
import { fromResume, type Entry } from "../../pages/chat/model.ts";
import type { SessionEvent } from "../../pages/chat/rpc-types.ts";
import { refreshList } from "../../pages/chat/store.ts";
import { listen, streamStatus } from "../events.ts";
import { endedIn, memoriesIn, type Ended, type Memory } from "./turns.ts";

type Opened = RpcMethods["session.resume"]["result"];

const PAGE = 200;
/** So many of the last events are read once a chat is open: they tell how its last answers ended and which memories were looked up. Every piece
 *  of an answer is an event of its own, so one call (at most 500) can hold less than one answer. */
const EVENTS = 500, CALLS = 4;

export const chatPath = (id: string, rest = ""): string => `/api/v1/chats/${encodeURIComponent(id)}${rest}`;

/** The server does not have this chat (not: it does not have this function). */
export const isGone = (e: unknown): boolean => isApiError(e) && "errorCode" in e && e.errorCode === "E_NOT_FOUND" && !("reason" in e && e.reason === "route");

/** The server was not reached, or it was not up yet. */
export const isAway = (e: unknown): boolean => isApiError(e) && e.kind === "unavailable" && !("reason" in e && e.reason === "no-provider");

/** The first message of a new chat did not go out: the chat opens with the text in its box and says why. */
const carried = new Map<string, unknown>();
export function carryProblem(id: string, error: unknown): void { carried.set(id, error); }

export class ChatLine {
  readonly ctl: ChatController;
  /** The chat is no longer there: it was not to be remembered and the server has restarted, or it was deleted. */
  readonly gone = signal(false);
  /** Why the last attempt to send or to stop failed. */
  readonly problem = signal<unknown>(null);
  readonly memories = signal<ReadonlyMap<string, readonly Memory[]>>(new Map());
  /** Turns without an answer. The history of the server does not carry how they ended nor what had been written. */
  readonly ended = signal<ReadonlyMap<string, Ended>>(new Map());
  /** Messages before the ones the chat opened with, and whether there are more. */
  readonly earlier = signal<readonly Entry[]>([]);
  readonly more = signal(false);
  readonly #id: string;
  readonly #abort = new AbortController();
  readonly #unwatch: () => void;
  #lastSeq = 0;
  /** When the first message shown was written. */
  #since = 0;
  #reading = 0;

  constructor(id: string) {
    this.#id = id;
    const chat = getChatApi();
    const rpc = async <M extends string>(method: M, params?: RpcMethods[M]["params"], opts?: RpcOptions): Promise<RpcMethods[M]["result"]> => {
      try {
        if (method === "session.resume") return await this.#open(opts?.signal) as RpcMethods[M]["result"];
        const answer = await chat.rpc(method, params, opts);
        if (method === "session.events") this.#hear((answer as { events: readonly SessionEvent[] }).events);
        return answer;
      } catch (e) {
        if (isGone(e)) this.gone.value = true;
        if (method === "session.submit" || method === "session.cancel") this.problem.value = e;
        throw e;
      }
    };
    const events: Api["events"] = (o): EventsHandle => {
      const stop = listen((e) => {
        const ev = parseSessionEvent(e);
        if (ev?.sessionId === id) this.#hear([ev]);
        o.onEvent(e);
      }, () => { void this.again(); void refreshList(true); });
      o.signal?.addEventListener("abort", stop, { once: true });
      return { status: streamStatus, done: new Promise(() => {}), close: stop };
    };
    this.ctl = new ChatController(id, { ...chat, rpc, events });
    const failures = effect(() => {
      for (const e of this.ctl.tr.value.entries) if (e.state === "failed" && e.turnId !== null) this.#end(e.turnId, { text: e.text, error: e.error ?? "" });
    });
    // The connection is back: what it was in the way of can be tried again, so the page stops saying that there is none.
    const back = effect(() => { if (streamStatus.value === "open" && isAway(this.problem.peek())) this.problem.value = null; });
    this.#unwatch = () => { failures(); back(); };
    // Last, so that a problem that was brought along is told even when the connection is fine by now.
    this.problem.value = carried.get(id) ?? null;
    carried.delete(id);
  }

  /** Opens the chat; also "Try again". */
  async start(): Promise<void> { await this.ctl.start(); await this.#readTail(); }
  /** Asks for everything again while the page stays as it is. */
  async again(): Promise<void> { await this.ctl.start(true); await this.#readTail(); }
  close(): void { this.#abort.abort(); this.#unwatch(); this.ctl.stop(); }

  /** False: nothing was sent, `problem` says why. */
  send(text: string): Promise<boolean> { this.problem.value = null; return this.ctl.send(text); }
  stopAnswer(): Promise<void> { this.problem.value = null; return this.ctl.cancel(); }

  /** The page of messages before the first one shown. Rejects when it cannot be loaded. */
  async loadEarlier(): Promise<void> {
    const { messages } = await this.#page(this.#firstSeq(), this.#abort.signal);
    this.earlier.value = [...fromResume({ messages, runningTurnId: null, lastEventSeq: 0 }).entries, ...this.earlier.peek()];
    this.more.value = messages.length > 0 && this.#firstSeq() > 1;
  }

  #firstSeq(): number {
    return [...this.earlier.peek(), ...this.ctl.tr.peek().entries].reduce((n, e) => Math.min(n, e.seq ?? n), Number.MAX_SAFE_INTEGER);
  }

  #page(beforeSeq: number, signal?: AbortSignal): Promise<Opened> {
    return getApi().get<Opened>(`${chatPath(this.#id)}?limit=${PAGE}&beforeSeq=${beforeSeq}`, signal ? { signal } : {});
  }

  async #open(signal?: AbortSignal): Promise<Opened> {
    const answer = await this.#page(Number.MAX_SAFE_INTEGER, signal);
    const first = answer.messages.reduce((n, m) => Math.min(n, m.seq), Number.MAX_SAFE_INTEGER);
    const shown = this.ctl.tr.peek().entries, known = new Set(this.earlier.peek().map((e) => e.id));
    // Asked again: messages the new answer no longer reaches back to stay on the page.
    const kept = shown.filter((e) => e.seq !== undefined && e.seq < first && !known.has(e.id));
    if (kept.length > 0) this.earlier.value = [...this.earlier.peek(), ...kept];
    // An answer that was being written, is not any more and is not in the history broke off. How, the last events tell.
    const answered = new Set(answer.messages.filter((m) => m.role === "assistant").map((m) => m.turnId));
    for (const e of shown) if (e.state === "running" && e.turnId !== null && e.turnId !== answer.runningTurnId && !answered.has(e.turnId)) this.#end(e.turnId, { text: e.text, error: null });
    this.more.value = Math.min(first, this.earlier.peek()[0]?.seq ?? first) > 1 && answer.messages.length > 0;
    this.#lastSeq = answer.lastEventSeq;
    this.#since = answer.messages.reduce((n, m) => Math.min(n, m.createdAt), Number.MAX_SAFE_INTEGER);
    return answer;
  }

  /** From the newest events backwards, until the first message shown, the beginning or the limit is reached. */
  async #readTail(): Promise<void> {
    const mine = ++this.#reading, since = this.#since;
    let read: SessionEvent[] = [];
    for (let to = this.#lastSeq, call = 0; to > 0 && call < CALLS; call++) {
      const after = Math.max(0, to - EVENTS);
      let events: readonly SessionEvent[];
      try {
        ({ events } = await getChatApi().rpc("session.events", { sessionId: this.#id, afterSeq: after, limit: to - after }, { write: false, signal: this.#abort.signal }));
      } catch { return; /* the conversation is there without it; an answer that is missing then only says so, not why */ }
      if (mine !== this.#reading || this.#abort.signal.aborted) return;
      read = [...events, ...read];
      this.#hear(events);
      for (const [turnId, e] of endedIn(read)) this.#end(turnId, e);
      if ((events[0]?.at ?? 0) < since) return;
      to = after;
    }
  }

  #hear(events: readonly SessionEvent[]): void {
    for (const ev of events) {
      const found = ev.turnId === null ? [] : memoriesIn(ev);
      if (found.length === 0) continue;
      const known = this.memories.peek().get(ev.turnId!) ?? [];
      const fresh = found.filter((m) => !known.some((k) => k.id === m.id));
      if (fresh.length > 0) this.memories.value = new Map(this.memories.peek()).set(ev.turnId!, [...known, ...fresh]);
    }
  }

  #end(turnId: string, e: Ended): void {
    const was = this.ended.peek().get(turnId);
    const next: Ended = { text: was !== undefined && was.text.length > e.text.length ? was.text : e.text, error: e.error ?? was?.error ?? null };
    if (was?.text !== next.text || was.error !== next.error) this.ended.value = new Map(this.ended.peek()).set(turnId, next);
  }
}
