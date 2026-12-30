// Mock data for the simple view's page "Chat": the chats of the canvas board S1Chat on the in-memory chat server of ./chat-fixtures.ts. This
// one also behaves like the core where the simple page depends on it: which messages a page of the history holds, archived chats, a restart
// (running answers fail, chats that are not to be remembered are gone), the conversations held on channels, the agents, the open questions.
//   seed(app)                                    // the board; used by test/simple-shots.ts
//   const chat = board(app)                      // the same, for a test that goes on with it
//   const chat = new SimpleChat(app); chat.install();     // no chats at all
import type { IncomingMessage, ServerResponse } from "node:http";
import type { ApprovalRecord } from "../src/pages/common/surfaces-rpc.ts";
import type { SessionRecord } from "../src/pages/chat/rpc-types.ts";
import { FakeChat, type SeedSession } from "./chat-fixtures.ts";
import type { App } from "./harness.ts";
import { rpcError } from "./mock-rpc.ts";

export type Person = { id: string; name: string; paused?: true };
export type Channel = { id: string; agentId: string; title: string; channel: string; updatedAt: number; messages: { role: "user" | "assistant" | "tool"; text: string; createdAt: number }[] };

const MINUTE = 60_000, HOUR = 60 * MINUTE, DAY = 24 * HOUR;

const send = (res: ServerResponse, status: number, body: unknown): true => { res.writeHead(status, { "content-type": "application/json", "cache-control": "no-store" }); res.end(JSON.stringify(body)); return true; };
const missing = (res: ServerResponse): true => send(res, 404, { schema: "error/1", error: "E_NOT_FOUND", message: "not found", reason: "request" });

/** What the agent's own tool `memory.recall` answers (packages/core/src/memory: the text of the records in the envelope of a tool). */
export function recalled(memories: readonly { id: string; text: string; at: string; status?: string }[]): string {
  const safe = (s: string): string => s.replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;");
  const text = memories.map((m) => `<memory-record source="stated" trust="stated" status="${m.status ?? "active"}" id="${m.id}" created-at="${m.at}">\n<quoted-evidence>${m.status === "superseded" ? "[superseded] " : ""}${safe(m.text)}</quoted-evidence>\n</memory-record>`).join("\n");
  return JSON.stringify({ tool: "memory.recall", isError: false, value: { text } });
}

export function question(over: Partial<ApprovalRecord> = {}): ApprovalRecord {
  return {
    id: "apr_1", status: "pending", capability: "shell.exec", tool: "exec.run", risk: "medium", reversible: true, principal: "local-owner", subject: { kind: "agent", id: "forge" },
    actionHash: "0".repeat(64), requiredSurface: 2, targets: ["/srv/work/forge"], summary: "pnpm test --filter web", agentReason: "Vor dem Zeigen will ich sicher sein, dass nichts kaputt ist.", delegable: false,
    grantOptions: [{ scope: "once", requiredSurface: 2 }, { scope: "session", requiredSurface: 2 }], createdAt: new Date(Date.now() - MINUTE).toISOString(), expiresAt: new Date(Date.now() + DAY).toISOString(), ...over,
  };
}

export class SimpleChat extends FakeChat {
  people: Person[] = [{ id: "bernd", name: "Bernd" }, { id: "forge", name: "Forge" }, { id: "atlas", name: "Atlas" }, { id: "quill", name: "Quill" }, { id: "sentinel", name: "Sentinel", paused: true }];
  readonly channels: Channel[] = [];
  readonly questions: ApprovalRecord[] = [];
  /** The server keeps a chat although it was asked not to (an older one, or one that does not know the wish). */
  ignoresQuiet = false;
  /** The list says that it holds only the newest chats. */
  truncated = false;
  /** Messages of one page of the history, in place of the 200 asked for. */
  page: number | null = null;
  /** Status codes for the next calls that put a chat away or take it out. */
  failArchive: { status: number; error: string; reason: string } | null = null;

  constructor(app: App) { super(app.server); }

  /** The newest event of a chat; history that has ended is in the log too, as in the core. */
  override seed(s: SeedSession = {}): SessionRecord {
    const rec = super.seed(s);
    for (const m of this.messages.get(rec.id)!) {
      if (m.role === "user") this.emit(rec.id, "turn.started", { turnId: m.turnId }, { turnId: m.turnId ?? null, push: false });
      else this.emit(rec.id, "turn.completed", { turnId: m.turnId, messageId: m.id }, { turnId: m.turnId ?? null, push: false });
    }
    return rec;
  }

  /** A question of the person that is being answered. */
  begin(sessionId: string, text: string, o: { push?: boolean } = {}): string {
    const list = this.messages.get(sessionId)!, turnId = `t_live${list.length + 1}`;
    const id = `m_${sessionId}_${list.length + 1}`;
    list.push({ id, seq: list.length + 1, role: "user", text, turnId, createdAt: Date.now() });
    this.running.set(sessionId, turnId);
    this.emit(sessionId, "turn.started", { turnId, turnSeq: 1, messageId: id }, { turnId, ...o });
    return turnId;
  }

  fail(sessionId: string, error: string, o: { push?: boolean } = {}): void {
    const turnId = this.running.get(sessionId)!;
    this.running.delete(sessionId);
    this.partial.delete(sessionId);
    this.emit(sessionId, "turn.failed", { turnId, error }, { turnId, ...o });
  }

  /** What a restart of the core does; the page is told that it has missed messages. */
  restart(): void {
    for (const id of [...this.running.keys()]) this.fail(id, "core-restarted", { push: false });
    for (const s of this.sessions.filter((x) => x.memoryMode === "incognito")) { this.sessions.splice(this.sessions.indexOf(s), 1); this.messages.delete(s.id); this.log.delete(s.id); }
    this.server.events.push({ event: "restart", data: {} });
  }

  ask(a: ApprovalRecord, push = true): void {
    this.questions.push(a);
    if (push) this.server.events.push({ event: "approval.requested", data: { id: a.id } });
  }

  calls(method: string): unknown[] { return this.server.rpc.calls.filter((c) => c.method === method).map((c) => c.params); }

  override install(): void {
    super.install();
    const { rpc } = this.server;
    rpc.handle("session.list", (p) => {
      const only = (p as { archived?: string }).archived === "only";
      return { sessions: this.sessions.filter((s) => (s.archivedAt !== null) === only).sort((a, b) => (b.lastTurnAt ?? 0) - (a.lastTurnAt ?? 0)), truncated: this.truncated };
    }, { write: false });
    rpc.handle("session.create", (p) => {
      const q = p as { agentId: string; title?: string; memoryMode?: "remember" | "incognito" };
      if (!this.people.some((a) => a.id === q.agentId)) throw rpcError("E_AGENT_UNKNOWN", "unknown agent");
      return { session: this.seed({ agentId: q.agentId, title: q.title ?? "", memoryMode: this.ignoresQuiet ? "remember" : q.memoryMode ?? "remember", lastTurnAt: Date.now() }) };
    });
    rpc.handle("session.resume", (p) => {
      const { sessionId: id, limit = 200, beforeSeq } = p as { sessionId: string; limit?: number; beforeSeq?: number };
      const session = this.sessions.find((s) => s.id === id);
      if (!session) throw rpcError("E_NOT_FOUND", "no such session");
      const all = this.messages.get(id) ?? [], n = this.page ?? limit;
      // docs/rpc.md, chat.get: the oldest messages first; with `beforeSeq` the newest ones before it.
      const messages = beforeSeq === undefined ? all.slice(0, n) : all.filter((m) => m.seq < beforeSeq).slice(-n);
      return { session, runningTurnId: this.running.get(id) ?? null, messages, modelChanges: [], lastEventSeq: this.log.get(id)?.at(-1)?.seq ?? 0 };
    }, { write: false });
    rpc.handle("config.get", (p) => {
      const agents = Object.fromEntries(this.people.map((a) => [a.id, { displayName: a.name, createdAt: "2026-09-01T09:00:00.000Z", skills: [] }]));
      return { key: (p as { key?: string }).key ?? null, tier: null, value: agents, restartClass: "live", restart: "live", revision: "r1" };
    }, { write: false });
    rpc.handle("approval.list", () => ({ approvals: this.questions.filter((q) => q.status === "pending").toReversed() }), { write: false });
    rpc.handle("approval.get", (p) => { const a = this.questions.find((q) => q.id === (p as { id: string }).id); if (!a) throw rpcError("E_NOT_FOUND"); return a; }, { write: false });
    rpc.handle("approval.decide", (p) => {
      const { id, decision } = p as { id: string; decision: "approve" | "deny" };
      const a = this.questions.find((q) => q.id === id);
      if (!a) throw rpcError("E_NOT_FOUND");
      if (a.status !== "pending") throw rpcError("E_CONFLICT", "used", "approval-used");
      a.status = decision === "approve" ? "approved" : "denied";
      return { approval: a };
    });
    this.server.extensions.unshift((req, res, path, body) => this.#rest(req, res, path, body));
  }

  #rest(req: IncomingMessage, res: ServerResponse, path: string, body: string): boolean {
    if (!this.server.sessionOf(req)) return false;
    if (path === "/api/v1/agents") {
      return send(res, 200, { schema: "agents.list/1", agents: this.people.map((a) => ({ agentId: a.id, open: true, activity: { state: "idle" }, lifecycle: { paused: a.paused === true, archived: false, deleted: false } })) });
    }
    if (path === "/api/v1/channel-dms") return send(res, 200, { sessions: this.channels.map(({ messages: _messages, ...c }) => c), truncated: false });
    const dm = /^\/api\/v1\/channel-dms\/([^/?]+)$/.exec(path)?.[1];
    if (dm !== undefined) {
      const c = this.channels.find((x) => x.id === decodeURIComponent(dm));
      if (!c) return missing(res);
      const { messages, ...session } = c;
      return send(res, 200, { session, messages: messages.slice(-200) });
    }
    const own = /^\/api\/v1\/chats\/([^/?]+)(?:\/(archive|restore))?$/.exec(path);
    if (own === null || (own[2] === undefined && req.method !== "PATCH")) return false;
    const s = this.sessions.find((x) => x.id === decodeURIComponent(own[1]!));
    if (!s) return missing(res);
    if (own[2] === undefined) { s.title = (JSON.parse(body) as { title: string }).title; return send(res, 200, { session: s }); }
    if (this.failArchive) { const f = this.failArchive; this.failArchive = null; return send(res, f.status, { schema: "error/1", error: f.error, message: f.reason, reason: f.reason }); }
    s.archivedAt = own[2] === "archive" ? Date.now() : null;
    return send(res, 200, { session: s });
  }
}

/** The chats of the board. `c2` waits for an answer to a question, `c4` is not to be remembered, `tg` is held on Telegram. */
export function board(app: App): SimpleChat {
  const chat = new SimpleChat(app);
  chat.install();
  const now = Date.now();
  chat.seed({
    id: "c1", agentId: "bernd", title: "Geschenk für Mara", lastTurnAt: now - 20 * MINUTE,
    messages: [
      ["user", "Mara hat im Januar Geburtstag. Hast du eine Idee?"],
      ["assistant", "Ja: ein Töpferkurs. Davon hat sie im Herbst zweimal erzählt. Am 16. Januar beginnt ein neuer Kurs in der Altstadt, samstags um 10 Uhr."],
      ["user", "Perfekt. Erinnere mich Anfang Januar daran."],
      ["assistant", "Mache ich. Am 2. Januar um 9 Uhr melde ich mich bei dir."],
    ],
  });
  chat.emit("c1", "tool.result", { id: "call_1", name: "memory.recall", output: recalled([
    { id: "mem_1", text: "Mara möchte töpfern lernen.", at: "2026-10-12T18:20:00.000Z" },
    { id: "mem_2", text: "Mara hat samstags meistens Zeit.", at: "2026-11-03T09:05:00.000Z" }]) }, { turnId: "t_seed1", push: false });
  chat.seed({ id: "c2", agentId: "forge", title: "Umbau der Startseite", lastTurnAt: now - 3 * MINUTE });
  chat.begin("c2", "Wie weit bist du?", { push: false });
  chat.delta("c2", "Der Umbau ist fertig. Bevor ich ihn dir zeige, möchte ich sicher sein, dass nichts kaputt ist.", { push: false });
  chat.ask(question({ sessionId: "c2", turnId: "t_live1" }), false);
  chat.seed({
    id: "c3", agentId: "quill", title: "Kapitel zwei der Anleitung", lastTurnAt: now - 3 * HOUR,
    messages: [["user", "Ist das zweite Kapitel schon lesbar?"], ["assistant", "Ja. Es ist jetzt halb so lang, und jeder Schritt hat ein Bild. Schau vor allem auf den Anfang, da bin ich unsicher."]],
  });
  chat.seed({
    id: "c4", agentId: "bernd", title: "Eine Überraschung", memoryMode: "incognito", lastTurnAt: now - DAY,
    messages: [["user", "Hilf mir, eine Überraschungsparty zu planen. Das bleibt unter uns."], ["assistant", "Gern. Wie viele Gäste sollen kommen?"]],
  });
  chat.channels.push({
    id: "tg", agentId: "bernd", title: "Einkaufsliste", channel: "telegram", updatedAt: now - DAY - HOUR,
    messages: [{ role: "user", text: "Setz Milch und Kaffee auf die Liste.", createdAt: now - DAY - HOUR - MINUTE }, { role: "tool", text: "list.add", createdAt: now - DAY - HOUR }, { role: "assistant", text: "Steht drauf. Damit sind es sieben Sachen.", createdAt: now - DAY - HOUR }],
  });
  return chat;
}

export function seed(app: App): void { board(app); }
