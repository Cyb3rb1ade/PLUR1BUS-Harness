// One chat: the conversation, what can be done with it, and the box to write in.
import { h, type ComponentChildren } from "preact";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "preact/hooks";
import { t } from "../../i18n.ts";
import { refreshList } from "../../pages/chat/store.ts";
import { failureOf } from "../../pages/common/load.ts";
import { navigate } from "../../router.ts";
import type { View } from "../../view.ts";
import { streamStatus } from "../events.ts";
import { simplePath, type SimpleItem } from "../nav.ts";
import { openQuestions } from "../questions.ts";
import { Ask, Button, Empty, glyph, Waiting, type AskResult } from "../ui/index.ts";
import { Unloaded } from "./away.ts";
import { failed, moveDraft, sending, settle, taken } from "./drafts.ts";
import { Flow } from "./flow.ts";
import { Head } from "./head.ts";
import { ChatLine } from "./line.ts";
import { archiveChat, restoreChat, shelved } from "./list.ts";
import { mayWrite, nameOf } from "./people.ts";
import { Question, versionOf } from "./question.ts";
import { rowsOf } from "./turns.ts";
import { Problem, Write } from "./write.ts";

/** The address of the chat that has not begun yet; its draft has the same name. */
export const NEW = "new";
/** The last part of that address when the chat is not to be remembered. */
export const QUIET = "quiet";
export const backToList = (): { href: string; label: string } => ({ href: simplePath("chat"), label: t("simpleChat.back") });

/** A part of the page without a conversation: it loads, it failed, it is not there. A narrow window needs the way back and a heading of its own. */
export function Bare({ narrow, children }: { narrow: boolean; children?: ComponentChildren }): View {
  return h("div", { class: "chat-s-talk" },
    narrow ? h("header", { class: "chat-s-head" }, h("a", { class: "chat-s-back", href: `#${simplePath("chat")}`, "aria-label": t("simpleChat.back") }, glyph("back", 24, 2.2)), h("div", { class: "chat-s-who" }, h("h1", { tabIndex: -1 }, t("simpleChat.title")))) : null,
    children);
}

/** A narrow window: the heading that had the focus while a conversation was loading goes away with it. The new one takes the focus over. */
export function useHeadingFocus(narrow: boolean, ready: boolean): void {
  useLayoutEffect(() => {
    if (narrow && ready && (document.activeElement ?? document.body) === document.body) document.querySelector<HTMLElement>(".chat-s-app h1")?.focus();
  }, [ready]);
}

/** True once `on` has lasted for `ms`: a stream that is back at once is not worth a word. */
function useLasting(on: boolean, ms: number): boolean {
  const [late, setLate] = useState(false);
  useEffect(() => {
    if (!on) { setLate(false); return undefined; }
    const id = setTimeout(() => { setLate(true); }, ms);
    return () => { clearTimeout(id); };
  }, [on]);
  return on && late;
}

export function Talk({ item, sessionId, narrow }: { item: SimpleItem; sessionId: string; narrow: boolean }): View {
  const line = useMemo(() => new ChatLine(sessionId), [sessionId]);
  const { ctl } = line;
  const log = useRef<HTMLDivElement>(null), box = useRef<HTMLTextAreaElement>(null);
  const [toEnd, setToEnd] = useState(0);
  const [asking, setAsking] = useState(false);
  const [stopping, setStopping] = useState(false);
  /** What became of the last question, as long as the answer it belongs to is on its way. */
  const [said, setSaid] = useState("");
  const [stuck, setStuck] = useState(false);
  const reloaded = useRef<string | null>(null);

  const load = ctl.load.value, tr = ctl.tr.value, gone = line.gone.value;
  const ready = load.status === "ready";
  const lost = useLasting(ctl.live.value === "retrying", 1200);

  useEffect(() => {
    void line.start();
    // The stream comes back by itself, but not before its next attempt; a person who looks at the page again should not wait for that.
    const back = (): void => {
      if (document.visibilityState === "visible" && streamStatus.peek() !== "open" && ctl.load.peek().status === "ready" && !ctl.sending.peek()) void line.again();
    };
    window.addEventListener("online", back);
    document.addEventListener("visibilitychange", back);
    return () => { window.removeEventListener("online", back); document.removeEventListener("visibilitychange", back); line.close(); };
  }, [line]);

  useEffect(() => {
    if (settle(sessionId, tr.entries)) line.problem.value = null;
    // An answer to something that was asked elsewhere (another window, another device): the events name the turn, only the chat has the words.
    const alone = ctl.sending.peek() ? undefined : tr.entries.find((e) => e.role === "assistant" && e.state !== undefined && !tr.entries.some((m) => m.role === "user" && m.turnId === e.turnId));
    if (alone === undefined || reloaded.current === alone.turnId) return;
    reloaded.current = alone.turnId;
    void line.again();
  }, [tr]);

  // With a keyboard the cursor waits in the box; on a phone that would open the keyboard over the conversation.
  useLayoutEffect(() => { if (ready && !narrow) box.current?.focus(); }, [ready]);
  useHeadingFocus(narrow, ready);

  if (load.status === "loading") return h(Bare, { narrow }, h(Waiting, {}));
  if (load.status === "error") {
    return h(Bare, { narrow }, gone
      ? h(Empty, { title: t("simpleChat.gone.title"), text: t("simpleChat.gone.text"), icon: "chat" }, mayWrite() ? h(Button, { kind: "primary", onClick: () => { startAnew(); } }, t("simpleChat.gone.new")) : null)
      : h(Unloaded, { failure: failureOf(load.error), again: () => { void line.again(); }, onRetry: () => { void line.start(); } }));
  }

  const { session } = load;
  const name = nameOf(session.agentId), quiet = session.memoryMode === "incognito", archived = session.archivedAt !== null;
  const rows = rowsOf([...line.earlier.value, ...tr.entries], tr.runningTurnId, { ended: line.ended.value, memories: line.memories.value, over: gone });
  const running = tr.runningTurnId !== null && !gone, busy = ctl.sending.value;
  const last = rows.at(-1), writing = running && last?.kind === "answer" && last.text !== "";
  const problem = line.problem.value;
  const question = gone ? undefined : openQuestions.value?.find((q) => q.sessionId === sessionId);

  function startAnew(): void {
    moveDraft(sessionId, NEW);
    if (load.status !== "ready") { navigate(simplePath("chat", NEW)); return; }
    // What was not to be remembered here is not to be remembered there either.
    navigate(simplePath("chat", NEW, load.session.agentId, ...(load.session.memoryMode === "incognito" ? [QUIET] : [])));
  }
  const send = async (text: string): Promise<void> => {
    if (ctl.sending.peek() || ctl.tr.peek().runningTurnId !== null) return;
    setStopping(false); setSaid("");
    sending(sessionId, text, ctl.tr.peek().entries);
    setToEnd((n) => n + 1);
    if (await line.send(text)) taken(sessionId); else failed(sessionId);
  };
  const stop = async (): Promise<void> => {
    setStopping(true);
    await line.stopAnswer();
    if (!narrow) box.current?.focus();
  };
  const archive = async (): Promise<AskResult> => {
    try { await archiveChat(sessionId); } catch (e) {
      const reason = (e as { reason?: unknown }).reason;
      return { ok: false, message: reason === "turn-running" || reason === "turn-in-progress" ? t("simpleChat.problem.busy", { name }) : t("simple.failed.short") };
    }
    shelved.value = { id: sessionId, title: session.title };
    await refreshList(true);
    navigate(simplePath("chat"));
    return { ok: true };
  };
  const restore = async (): Promise<void> => {
    setStuck(false);
    try { await restoreChat(sessionId); } catch { setStuck(true); return; }
    void refreshList(true);
    await line.again();
  };

  const doing = t(writing ? "simpleChat.status.writing" : "simpleChat.status.thinking", { name });
  const status = question !== undefined ? t("simpleChat.ask.waiting", { name }) : running ? doing
    : last?.kind !== "answer" ? "" : last.state === "done" ? t("simpleChat.status.done", { name }) : last.state === "stopped" ? t("simpleChat.answer.stopped") : t("simpleChat.answer.broken");

  return h("div", { class: "chat-s-talk" },
    h(Head, {
      agentId: session.agentId, name, about: session.title || t("simpleChat.untitled"), quiet, ...(narrow ? { back: backToList() } : {}),
      menu: (close) => [
        mayWrite() && !archived && !gone ? h("button", { key: "archive", type: "button", onClick: () => { close(); setAsking(true); } }, t("simpleChat.archive.do")) : null,
        h("a", { key: "expert", href: `#${item.expert}/${encodeURIComponent(sessionId)}` }, t("simple.openExpert"))],
    }),
    asking ? h("div", { class: "chat-s-asking" }, h(Ask, { question: t("simpleChat.archive.question"), detail: t("simpleChat.archive.detail"), yes: t("simpleChat.archive.do"), onYes: archive, onNo: () => { setAsking(false); } })) : null,
    h(Flow, {
      name, rows, busy: running, log, toEnd,
      onEarlier: line.more.value ? () => line.loadEarlier() : undefined,
      onAgain: mayWrite() && !archived && !gone && !running && !busy ? (text) => { void send(text); } : undefined,
    },
      rows.length === 0 && !busy ? h("p", { class: "chat-s-note" }, t("simpleChat.nothingYet")) : null,
      question !== undefined ? h(Question, { key: versionOf(question), a: question, name, onAnswered: (what) => { setSaid(what); log.current?.focus({ preventScroll: true }); } })
        : [
          h("p", { key: "said", class: said !== "" && running ? "chat-s-note" : "sr-only", role: "status" }, running ? said : ""),
          running && !lost ? h("div", { key: "doing", class: "chat-s-writing" }, h("span", { class: "s-dots", "aria-hidden": "true" }, h("i", null), h("i", null), h("i", null)), doing) : null]),
    h("p", { class: "sr-only", role: "status" }, status),
    lost ? h("p", { class: "chat-s-lost", role: "status" }, t("simpleChat.lost")) : null,
    problem === null ? null : h(Problem, { error: problem, name, stopping }),
    gone ? h("div", { class: "chat-s-foot" }, h("p", null, t(quiet ? "simpleChat.gone.quiet" : "simpleChat.gone.now")), h(Button, { kind: "primary", onClick: startAnew }, t("simpleChat.gone.new")))
      : archived ? h("div", { class: "chat-s-foot" }, h("p", null, t("simpleChat.archive.reading")), stuck ? h("p", { role: "alert" }, t("simple.failed.short")) : null, mayWrite() ? h(Button, { onClick: () => { void restore(); } }, t("simpleChat.archive.back")) : null)
        : !mayWrite() ? h("div", { class: "chat-s-foot" }, h("p", null, t("simpleChat.readOnly")))
          : h(Write, { chat: sessionId, name, box, busy, running, onSend: (text) => { void send(text); }, onStop: () => { void stop(); } }));
}
