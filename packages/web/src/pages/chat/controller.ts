// One open chat: loads it (session.resume), follows its stream (SSE `session.event`, seq-based), catches up after a gap or
// a reconnect (session.events afterSeq), polls when /events does not exist, submits and cancels. UI-free: signals only.
import { computed, effect, signal } from "@preact/signals";
import type { Api, EventsHandle, EventsStatus, RpcMethods, SseEvent } from "../../api/index.ts";
import type { Key } from "../../i18n.ts";
import { applyEvent, addUser, EMPTY_TRANSCRIPT, fromResume, prepend, type Transcript } from "./model.ts";
import type { SessionEvent, SessionRecord, RewindRecord, RewindAction, RewindProposal } from "./rpc-types.ts";
import { getChatApi as getApi } from "./api.ts";
import { isAborted, refreshList, submitErrorKey, rewindErrorKey } from "./store.ts";

export type LoadState = { status: "loading" } | { status: "ready"; session: SessionRecord } | { status: "error"; error: unknown };

/** Messages per request: a chat opens on its newest ones, earlier ones come when the reader asks for them. */
const PAGE = 200;
const CATCH_UP_PAGE = 500;
const POLL_MS = 1000;

/** Whether the chat goes on above what is shown, and how fetching that is going. */
export type Older = "none" | "more" | "loading" | "failed";

/** The shape of a `session.event` notification (docs/rpc.md); anything else on the stream is ignored. */
export function parseSessionEvent(e: SseEvent): SessionEvent | null {
  if (e.event !== "session.event") return null;
  let body: unknown;
  try { body = JSON.parse(e.data); } catch { return null; }
  const ev = typeof body === "object" && body !== null ? (body as { event?: unknown }).event : undefined;
  if (typeof ev !== "object" || ev === null) return null;
  const o = ev as Record<string, unknown>;
  if (typeof o.sessionId !== "string" || typeof o.seq !== "number" || typeof o.type !== "string") return null;
  if (typeof o.data !== "object" || o.data === null) return null;
  if (!(o.turnId === null || typeof o.turnId === "string")) return null;
  return o as unknown as SessionEvent;
}

export class ChatController {
  readonly sessionId: string;
  readonly modelOptionsVersion = signal(0);
  readonly tr = signal<Transcript>(EMPTY_TRANSCRIPT);
  readonly load = signal<LoadState>({ status: "loading" });
  readonly live = signal<EventsStatus>("connecting");
  readonly notice = signal<Key | null>(null);
  readonly sending = signal(false);
  readonly rewinds = signal<RewindRecord[]>([]);
  readonly rewindProposal = signal<RewindProposal>(null);
  readonly older = signal<Older>("none");
  /** The seq of the first message shown. */
  #first: number | null = null;
  readonly #api: Api;
  readonly #ctl = new AbortController();
  readonly #disposers: (() => void)[] = [];
  #handle: EventsHandle | null = null;
  #catching = false;
  #again = false;
  /** Counts start() calls: only the newest one may apply its answer (Try again, or the quiet reload after a busy refusal). */
  #gen = 0;

  constructor(sessionId: string, api: Api = getApi()) { this.sessionId = sessionId; this.#api = api; }

  /** Loads the chat, then follows its stream. Calling it again (Try again) reloads. */
  async start(quiet = false): Promise<void> {
    const gen = ++this.#gen;
    if (!quiet) this.load.value = { status: "loading" };
    try {
      const r = await this.#read(quiet ? this.#first : null);
      const from = r.runningTurnId === null ? 0 : await this.#turnStart(r.runningTurnId, r.lastEventSeq);
      if (gen !== this.#gen) return;
      this.tr.value = fromResume({ ...r, from });
      this.#first = r.messages[0]?.seq ?? null;
      this.older.value = r.older ? "more" : "none";
      this.rewinds.value = r.rewinds ?? [];
      this.rewindProposal.value = r.rewindProposal ?? null;
      this.load.value = { status: "ready", session: r.session };
    } catch (error) {
      if (gen === this.#gen && !isAborted(error) && !quiet) this.load.value = { status: "error", error };
      return;
    }
    if (this.tr.value.runningTurnId !== null) void this.catchUp();
    if (this.#handle === null) this.#follow();
  }

  /** The newest page of the chat; with `downTo`, as many pages as it takes to show that message again. */
  async #read(downTo: number | null): Promise<RpcMethods["session.resume"]["result"] & { older: boolean }> {
    const opts = { write: false, signal: this.#ctl.signal };
    const r = await this.#api.rpc("session.resume", { sessionId: this.sessionId, limit: PAGE }, opts);
    let { messages } = r, older = messages.length >= PAGE;
    while (older && downTo !== null && messages[0]!.seq > downTo) {
      const page = (await this.#api.rpc("session.resume", { sessionId: this.sessionId, limit: PAGE, beforeSeq: messages[0]!.seq }, opts)).messages;
      messages = [...page, ...messages];
      older = page.length >= PAGE;
    }
    return { ...r, messages, older };
  }

  /** After which event to read the log for the partial reply of the running turn. Searched from the end: a long chat has tens of thousands of
   *  events, and only the last turn is still open. */
  async #turnStart(turnId: string, last: number): Promise<number> {
    for (let back = CATCH_UP_PAGE; back < last; back *= 2) {
      const r = await this.#api.rpc("session.events", { sessionId: this.sessionId, afterSeq: last - back, limit: 1 }, { write: false, signal: this.#ctl.signal });
      if (r.events[0]?.turnId !== turnId) return last - back;
    }
    return 0;
  }

  /** Fetches the page before the first message shown and puts it in front. */
  async loadOlder(): Promise<void> {
    if (this.#first === null || (this.older.value !== "more" && this.older.value !== "failed")) return;
    const gen = this.#gen;
    this.older.value = "loading";
    try {
      const r = await this.#api.rpc("session.resume", { sessionId: this.sessionId, limit: PAGE, beforeSeq: this.#first }, { write: false, signal: this.#ctl.signal });
      // The chat was read again meanwhile and says itself what is above it.
      if (gen !== this.#gen) { if (this.older.value === "loading") this.older.value = "more"; return; }
      const older = r.messages.length >= PAGE;
      this.#first = r.messages[0]?.seq ?? this.#first;
      this.tr.value = prepend(this.tr.value, { ...r, older });
      // One draw later: while this says "loading" a screen reader does not read the page out as if it were new.
      await new Promise((drawn) => { setTimeout(drawn, 0); });
      if (gen === this.#gen) this.older.value = older ? "more" : "none";
    } catch (e) {
      if (gen === this.#gen && !isAborted(e)) this.older.value = "failed";
    }
  }

  stop(): void {
    this.#ctl.abort();
    this.#handle?.close();
    for (const d of this.#disposers.splice(0)) d();
  }

  #follow(): void {
    const handle = this.#api.events({
      signal: this.#ctl.signal, onEvent: (e) => { this.#onEvent(e); },
      // The server was started anew: read everything again. What is being typed belongs to the page and stays.
      onRestart: () => { this.modelOptionsVersion.value++; void refreshList(true); void this.start(true); },
    });
    this.#handle = handle;
    // Every (re)connect: whatever was missed while the stream was down is fetched; duplicates fall out by seq.
    this.#disposers.push(effect(() => {
      const s = handle.status.value;
      this.live.value = s;
      if (s === "open") void this.catchUp();
    }));
    // No /events on this harness: poll session.events, but only while a reply is being written.
    const polling = computed(() => this.live.value === "unavailable" && this.tr.value.runningTurnId !== null);
    this.#disposers.push(effect(() => {
      if (!polling.value) return undefined;
      const id = setInterval(() => { void this.catchUp(); }, POLL_MS);
      return () => { clearInterval(id); };
    }));
  }

  #onEvent(e: SseEvent): void {
    let method=e.event;try{method=(JSON.parse(e.data) as {method?:string}).method ?? method;}catch{ /* named SSE event */ }
    if(method==="chat.models.changed"){this.modelOptionsVersion.value++;return;}

    const ev = parseSessionEvent(e);
    if (ev === null || ev.sessionId !== this.sessionId) return;
    const before = this.tr.value;
    const r = applyEvent(before, ev);
    this.tr.value = r.tr;
    this.#afterChange(before, r.tr);
    if (r.gap) void this.catchUp();
    else if (ev.seq > before.lastSeq && this.#rewindEvent(ev)) {
      void this.start(true);
    }
  }

  #afterChange(before: Transcript, after: Transcript): void {
    if (before.runningTurnId !== null && after.runningTurnId === null) void refreshList(true);
    if (before.runningTurnId !== null && after.runningTurnId === null && this.rewindProposal.value) void this.start(true);
  }

  #rewindEvent(event: SessionEvent): boolean {
    if (["session.rewind", "session.rewind.undone"].includes(event.type)) return true;
    if (event.type !== "session.rewind.proposed") return false;
    const { parentSeq, failedCycles, lastCheckSeq, agentId } = event.data;
    if (typeof parentSeq === "number" && typeof failedCycles === "number" && typeof lastCheckSeq === "number"
      && typeof agentId === "string") this.rewindProposal.value = { parentSeq, failedCycles, lastCheckSeq, agentId };
    return false;
  }

  /** Fetches the persisted events after the last one applied (paged), applying them in order. One at a time. */
  async catchUp(): Promise<void> {
    if (this.#catching) { this.#again = true; return; }
    this.#catching = true;
    const first = this.tr.value;
    let pathChanged = false;
    try {
      do {
        this.#again = false;
        for (;;) {
          const after = this.tr.value.lastSeq;
          const r = await this.#api.rpc("session.events", { sessionId: this.sessionId, afterSeq: after, limit: CATCH_UP_PAGE }, { write: false, signal: this.#ctl.signal });
          for (const ev of r.events) {
            const before = this.tr.value.lastSeq;
            this.tr.value = applyEvent(this.tr.value, ev).tr;
            // A rewind from before the chat was opened is part of what was loaded; reading the chat again because of it would never end.
            if (ev.seq > before && this.tr.value.lastSeq === ev.seq && ev.seq > (this.tr.value.replay?.until ?? 0)) pathChanged = this.#rewindEvent(ev) || pathChanged;
          }
          if (r.events.length < CATCH_UP_PAGE || this.tr.value.lastSeq === after) break;
        }
      } while (this.#again);
    } catch { /* aborted or transient: the next (re)connect, gap or poll tick tries again */ }
    this.#catching = false;
    this.#afterChange(first, this.tr.value);
    if (pathChanged) await this.start(true);
  }

  /** Submits one message. false: nothing was sent (a hint is in `notice`, the caller keeps the text). */
  async send(text: string): Promise<boolean> {
    if (this.sending.value || this.tr.value.runningTurnId !== null) return false;
    this.sending.value = true;
    this.notice.value = null;
    try {
      const r = await this.#api.rpc("session.submit", { sessionId: this.sessionId, text }, { signal: this.#ctl.signal });
      this.tr.value = addUser(this.tr.value, { id: r.messageId, text, turnId: r.turnId, state: r.state });
      void refreshList(true);
      return true;
    } catch (e) {
      if (isAborted(e)) return false;
      const key = submitErrorKey(e);
      this.notice.value = key;
      if (key === "chat.err.busy") void this.start(true);
      return false;
    } finally {
      this.sending.value = false;
    }
  }

  async cancel(): Promise<void> {
    this.notice.value = null;
    try {
      await this.#api.rpc("session.cancel", { sessionId: this.sessionId }, { signal: this.#ctl.signal });
      await this.catchUp();
    } catch (e) {
      if (!isAborted(e)) this.notice.value = "chat.err.cancel";
    }
  }

  /** Only an explicit person action invokes this write; refresh the server's overlay after apply or undo. */
  async rewind(action: RewindAction): Promise<boolean> {
    if (this.sending.value || this.tr.value.runningTurnId !== null) return false;
    this.sending.value = true;
    this.notice.value = null;
    try {
      await this.#api.rpc("session.rewind", { ...action, sessionId: this.sessionId }, { signal: this.#ctl.signal });
      await this.start(true);
      return true;
    } catch (error) {
      if (!isAborted(error)) this.notice.value = rewindErrorKey(error);
      return false;
    } finally { this.sending.value = false; }
  }
}
