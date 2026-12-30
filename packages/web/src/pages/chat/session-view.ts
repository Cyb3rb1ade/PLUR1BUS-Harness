import { StoredImage } from "../surfaces/stored-image.ts";
import { h } from "preact";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "preact/hooks";
import { isApiError } from "../../api/index.ts";
import { Badge } from "../../components/card.ts";
import { PageState } from "../../components/page-state.ts";
import { t } from "../../i18n.ts";
import type { View } from "../../view.ts";
import { PromotionDialog } from "./promotion-dialog.ts";
import { ModelSwitch } from "./model-switch-view.ts";
import { Composer } from "./composer.ts";
import { ChatController } from "./controller.ts";
import { type Entry } from "./model.ts";
import { stateFor, takeDraft } from "./store.ts";

function Message({ e, agent, onRewind, busy }: {
  e: Entry; agent: string; onRewind?: () => void; busy: boolean;
}): View {
  const who = e.role === "user" ? t("chat.role.user") : e.role === "assistant" ? agent : e.role === "tool" ? t("chat.role.tool") : t("chat.role.system");
  const cancelled = e.state === "failed" && e.error === "cancelled";
  const content = h("div", { class: "msg", "data-role": e.role },
    h("div", { class: "msg-who" }, who,
      e.state === "running" ? h(Badge, { tone: "info" }, t("chat.state.running")) : null,
      e.state === "completed" ? h(Badge, { tone: "ok" }, t("chat.state.completed")) : null,
      e.state === "failed" ? h(Badge, { tone: cancelled ? "neutral" : "err" }, cancelled ? t("chat.state.cancelled") : t("chat.state.failed")) : null),
    h("div", { class: "msg-text" }, e.modelChange ? t("chat.model.changed",{model:e.modelChange.model,reasoning:t(`chat.reasoning.${e.modelChange.reasoning}`)}) : e.text),
    e.outputId ? h(StoredImage, { id: e.outputId, download: true }) : null,
    onRewind ? h("button", { class: "btn", disabled: busy, onClick: onRewind,
      "aria-label": t("chat.rewind.target", { seq: e.seq ?? 0 }) }, t("chat.rewind.here")) : null,
    e.state === "failed" && !cancelled && e.error ? h("p", { class: "msg-detail" }, t("chat.failed.detail", { error: e.error })) : null);
  return e.rewound ? h("details", { class: "msg-rewound" },
    h("summary", null, t("chat.rewind.discarded")), content) : content;
}

function LoadFailure({ error, onRetry }: { error: unknown; onRetry: () => void }): View {
  if (isApiError(error) && error.kind === "rpc-error") {
    if (error.errorCode === "E_NOT_FOUND") return h(PageState, { state: "empty", title: t("chat.notFound.title"), detail: t("chat.notFound.body") });
    if (error.errorCode === "E_CONFLICT") return h(PageState, { state: "empty", title: t("chat.archived.title"), detail: t("chat.archived.body") });
  }
  const state = stateFor(error);
  if (state === "unavailable") return h(PageState, { state, title: t("chat.unavailable.title"), detail: t("chat.unavailable.body") });
  return h(PageState, state === "error" ? { state, onRetry } : { state });
}

export function SessionView({ sessionId }: { sessionId: string }): View {
  const [promotionOpen, setPromotionOpen] = useState(false);
  const ctl = useMemo(() => new ChatController(sessionId), [sessionId]);
  const carried = useMemo(() => takeDraft(sessionId), [sessionId]);
  const [draft, setDraft] = useState(carried?.text ?? "");
  const box = useRef<HTMLTextAreaElement>(null);
  const logEl = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  // What the reader had in front of them at the last draw or scroll.
  const seen = useRef({ first: "", height: 0, top: 0 });
  // Synchronous guard: a second Enter/click can arrive before the re-render that greys out Send.
  const submitting = useRef(false);

  useEffect(() => {
    if (carried?.error) ctl.notice.value = carried.error;
    void ctl.start();
    return () => { ctl.stop(); };
  }, [ctl, carried]);

  const load = ctl.load.value;
  const tr = ctl.tr.value;
  const ready = load.status === "ready";

  // Opening a chat puts the cursor in the composer; once, when it has loaded. Layout effect: the composer has the focus in the draw that
  // shows it, so a key pressed right after it appears is not overridden by a focus() that runs after the paint.
  useLayoutEffect(() => { if (ready) box.current?.focus(); }, [ready, ctl]);
  // Follow the end of the transcript unless the reader scrolled up. Earlier messages come in above: the ones being read stay where they are.
  useLayoutEffect(() => {
    const el = logEl.current;
    if (!el) return;
    const first = tr.entries[0]?.id ?? "", before = seen.current;
    if (first !== before.first && tr.entries.some((e) => e.id === before.first)) el.scrollTop = before.top + el.scrollHeight - before.height;
    else if (stick.current) el.scrollTop = el.scrollHeight;
    seen.current = { first, height: el.scrollHeight, top: el.scrollTop };
  }, [tr]);

  if (load.status === "loading") return h(PageState, { state: "loading", title: t("chat.loadingSession") });
  if (load.status === "error") return h(LoadFailure, { error: load.error, onRetry: () => { void ctl.start(); } });

  const { session } = load;
  const running = tr.runningTurnId !== null;
  const agent = session.agentId;
  const live = [...tr.entries].reverse().find((e) => e.role === "assistant" && e.state !== undefined);
  const status = live === undefined ? "" : live.state === "running" ? t("chat.status.running", { agent })
    : live.state === "completed" ? t("chat.status.completed") : live.error === "cancelled" ? t("chat.status.cancelled") : t("chat.status.failed");
  const incognito = session.memoryMode === "incognito";
  const notice = ctl.notice.value;
  const liveState = ctl.live.value;
  const lastSeq = Math.max(0, ...tr.entries.filter(entry => !entry.rewound).map(entry => entry.seq ?? 0));
  const activeRewind = ctl.rewinds.value.findLast(rewind => rewind.undoneAt === null);
  const proposal = ctl.rewindProposal.value;
  const older = ctl.older.value;
  // The button goes away with the last page; the keyboard then stays in the conversation.
  const loadOlder = async (): Promise<void> => {
    await ctl.loadOlder();
    if (ctl.older.value === "none") logEl.current?.focus({ preventScroll: true });
  };

  const submit = async (): Promise<void> => {
    const text = draft.replace(/\s+$/, "");
    if (text === "" || submitting.current) return;
    submitting.current = true;
    setDraft("");
    stick.current = true;
    let ok = false;
    try { ok = await ctl.send(text); } finally { submitting.current = false; }
    if (!ok) setDraft((d) => (d === "" ? text : d));
    box.current?.focus();
  };

  return h("div", { class: "chat-pane transcript" },
    h("div", { class: "chat-head" },
      h("h2", null, session.title || t("chat.untitled")),
      h(Badge, null, agent),
      incognito ? h(Badge, { tone: "info" }, t("chat.incognito")) : null,
      h(ModelSwitch, { key: ctl.sessionId, sessionId: ctl.sessionId, optionsVersion:ctl.modelOptionsVersion.value, running, onChanged: () => { void ctl.start(true); } }),
      h("details", { class: "chat-menu" }, h("summary", {}, t("chat.promotion.menu")), h("button", { class: "btn", disabled: running, onClick: () => setPromotionOpen(true) }, t("chat.promotion.title")))),
    promotionOpen ? h(PromotionDialog, { key: sessionId, sessionId, onClose: () => setPromotionOpen(false) }) : null,
    liveState === "unavailable" ? h("p", { class: "chat-note" }, t("chat.live.polling")) : null,
    liveState === "retrying" ? h("p", { class: "chat-note", role: "status" }, t("chat.live.reconnecting")) : null,
    activeRewind ? h("div", { class: "chat-note" },
      h("p", null, t("chat.rewind.retained")),
      h("button", { class: "btn", disabled: running || ctl.sending.value,
        onClick: () => { void ctl.rewind({ undo: activeRewind.id }); } }, t("chat.rewind.undo"))) : null,
    proposal ? h("div", { class: "chat-note", role: "status" },
      h("p", null, t("chat.rewind.proposal", { cycles: proposal.failedCycles })),
      h("button", { class: "btn", disabled: running || ctl.sending.value,
        onClick: () => { void ctl.rewind({ toSeq: proposal.parentSeq }); } }, t("chat.rewind.confirm"))) : null,
    h("div", {
      class: "chat-log", role: "log", "aria-live": older === "loading" ? "off" : "polite", "aria-relevant": "additions", "aria-busy": String(running),
      "aria-label": t("chat.transcript.label", { agent }), tabIndex: 0, ref: logEl,
      onScroll: () => {
        const el = logEl.current;
        if (!el) return;
        stick.current = el.scrollTop + el.clientHeight >= el.scrollHeight - 48;
        seen.current = { ...seen.current, height: el.scrollHeight, top: el.scrollTop };
      },
    },
      older === "none" ? null : h("div", { key: "older", class: "chat-older" },
        older === "failed" ? h("p", { class: "chat-notice", role: "alert" }, t("chat.older.failed")) : null,
        h("button", { type: "button", class: "btn", "aria-disabled": String(older === "loading"), onClick: () => { void loadOlder(); } }, t(older === "loading" ? "chat.older.loading" : "chat.older.load"))),
      tr.entries.length === 0 ? h("p", { class: "chat-empty" }, t("chat.transcript.empty")) : tr.entries.map((e) =>
        h(Message, { key: e.id, e, agent, busy: running || ctl.sending.value,
          ...(!e.rewound && !e.command && e.seq !== undefined && e.seq < lastSeq
            ? { onRewind: () => { void ctl.rewind({ toSeq: e.seq! }); } } : {}) }))),
    h("div", { class: "sr-only", role: "status" }, status),
    notice ? h("p", { class: "chat-notice", role: "alert" }, t(notice)) : null,
    h(Composer, {
      label: t("chat.compose.label", { agent }), placeholder: t("chat.compose.placeholder", { agent }), value: draft, onInput: setDraft,
      onSend: () => { void submit(); }, sendLabel: t("chat.send"), ready: !ctl.sending.value, running,
      onStop: () => { void ctl.cancel().then(() => { box.current?.focus(); }); }, box,
    }));
}
