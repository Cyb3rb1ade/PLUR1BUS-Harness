// The view "To sort out": what the agents are not sure about (`memory.curation.list`), one question at a time. The API answers with one
// statement per question and takes "keep" or "drop"; two statements to choose from, as on the board, it does not have.
import { h } from "preact";
import { useEffect, useMemo, useRef, useState } from "preact/hooks";
import { t } from "../../i18n.ts";
import { useLoad, type Failure } from "../../pages/common/load.ts";
import type { View } from "../../view.ts";
import { AllDone, Avatar, Button, Empty, Failed, Waiting } from "../ui/index.ts";
import { Missing, unanswered } from "./missing.ts";
import { answer, loadQuestions, mayReview, type Agent, type Question, type Questions, type Trouble } from "./model.ts";
import { short } from "./say.ts";
import { reasonFor } from "./state.ts";

const keyOf = (q: Question): string => `${q.agent.id}\0${q.id}`;

export type ReviewState = {
  /** The view exists for this person: somebody whose role has no questions, or whom every agent refuses, does not see a tab that only says no. */
  there: boolean;
  loading: boolean;
  failure: Failure | null;
  /** The agents that did not answer while others did. */
  troubles: readonly Trouble[];
  /** Everything that is still open, the skipped ones included. */
  open: readonly Question[];
  /** More are waiting than one answer holds. */
  more: boolean;
  current: Question | undefined;
  settle: (q: Question) => void;
  skip: (q: Question) => void;
  /** Start over with what was skipped. */
  again: () => void;
  reload: () => void;
};

export function useReview(agents: readonly Agent[], role: string | undefined): ReviewState {
  const asks = mayReview(role);
  const { state, reload } = useLoad<Questions>(async (signal) => (asks ? loadQuestions(agents, signal) : { items: [], more: false, troubles: [] }), [agents, asks]);
  const [settled, setSettled] = useState<ReadonlySet<string>>(new Set());
  const [skipped, setSkipped] = useState<ReadonlySet<string>>(new Set());
  const q = state.status === "ok" ? state.data : null;
  const open = useMemo(() => (q?.items ?? []).filter((x) => !settled.has(keyOf(x))), [q, settled]);
  const current = open.find((x) => !skipped.has(keyOf(x)));
  const silent = q !== null && q.troubles.length === agents.length;
  // One answer holds 100 questions; when these are settled the next ones are asked for.
  const next = q !== null && q.more && open.length === 0;
  useEffect(() => { if (next) reload(); }, [next]);
  return {
    // A Member may have the right for some agents only; the tab appears once one of them has answered.
    there: asks && !(silent && q.troubles.every((x) => x.failure.kind === "forbidden" || x.failure.kind === "unavailable")) && (role !== "member" || q !== null),
    loading: state.status === "loading" || next, failure: state.status === "fail" ? state.failure : silent ? reasonFor(q.troubles) : null,
    troubles: q?.troubles ?? [], open, more: q?.more ?? false, current,
    settle: (x) => { setSettled((s) => new Set([...s, keyOf(x)])); },
    skip: (x) => { setSkipped((s) => new Set([...s, keyOf(x)])); },
    again: () => { setSkipped(new Set()); },
    reload,
  };
}

export function ReviewView({ s }: { s: ReviewState }): View {
  // What became of the question before, and whether there was one: then the focus follows to the next.
  const [note, setNote] = useState("");
  const moved = useRef(false);
  const end = useRef<HTMLDivElement>(null);
  const over = s.current === undefined;
  useEffect(() => { if (over && moved.current) end.current?.focus(); }, [over]);
  if (s.loading && s.current === undefined) return h(Waiting, {});
  if (s.failure !== null) return h(Failed, { failure: s.failure, onRetry: s.reload });
  const past = note === "" ? null : h("p", { class: "memories-past", role: "status" }, note);
  const gap = h(Missing, { troubles: s.troubles, nothing: s.open.length === 0, onRetry: s.reload });
  if (s.current === undefined) {
    const n = s.open.length;
    return h("div", { ref: end, class: "memories-review", tabIndex: -1 }, gap,
      n === 0 ? unanswered(s.troubles).length > 0 ? null : h(AllDone, { title: t("simpleMemories.review.clear"), text: t("simpleMemories.review.clearText") })
        : h(Empty, { title: t("simpleMemories.review.paused"), text: t(n === 1 ? "simpleMemories.review.pausedOne" : "simpleMemories.review.pausedMany", { n }), icon: "check" },
          h(Button, { onClick: () => { setNote(""); s.again(); } }, t("simpleMemories.review.again"))),
      past);
  }
  const q = s.current;
  return h("div", { class: "memories-review" }, gap,
    h(OneQuestion, {
      key: keyOf(q), q, focus: moved.current,
      onDone: (what) => { moved.current = true; setNote(t(`simpleMemories.review.${what}`, { text: short(q.text, 80) })); s.settle(q); },
      onSkip: () => { moved.current = true; setNote(""); s.skip(q); },
    }), past);
}

const PROBLEM = { denied: "simpleMemories.review.denied", "still-open": "simpleMemories.review.stillOpen", unclear: "simpleMemories.review.unclear" } as const;

function OneQuestion({ q, focus, onDone, onSkip }: { q: Question; focus: boolean; onDone: (what: "kept" | "dropped" | "already") => void; onSkip: () => void }): View {
  const head = useRef<HTMLHeadingElement>(null);
  const [busy, setBusy] = useState<"keep" | "drop" | null>(null);
  const [message, setMessage] = useState("");
  const alive = useRef(true);
  const lock = useRef(false);
  useEffect(() => { if (focus) head.current?.focus(); return () => { alive.current = false; }; }, []);
  const who = q.agent.name;
  const say = async (action: "keep" | "drop"): Promise<void> => {
    if (lock.current) return; // a double click answers once
    lock.current = true;
    setBusy(action); setMessage("");
    const r = await answer(q, action);
    lock.current = false;
    if (r === "done") onDone(action === "keep" ? "kept" : "dropped"); else if (r === "already") onDone("already"); else if (alive.current) { setBusy(null); setMessage(t(PROBLEM[r])); }
  };
  const button = (action: "keep" | "drop", kind: "primary" | "plain"): View =>
    h(Button, { key: action, kind, size: "l", busy: busy !== null, onClick: () => { void say(action); } }, busy === action ? t("simple.working") : t(`simpleMemories.review.${q.kind}.${action === "keep" ? "yes" : "no"}`));
  return h("section", { class: "memories-question" },
    h("h2", { ref: head, tabIndex: -1 }, t(`simpleMemories.review.${q.kind}`, { who })),
    h("p", { class: "memories-why" }, t(`simpleMemories.review.${q.kind}.why`, { who })),
    h("div", { class: "memories-statement" }, h("p", { class: "memories-statement-text", "data-long": String(q.text.length > 160) }, q.text), h("p", { class: "memories-statement-from" }, h(Avatar, { id: q.agent.id, name: who, size: "xs" }), t("simpleMemories.from.agent", { who }))),
    h("div", { class: "s-actions memories-answers" }, button("drop", "plain"), button("keep", "primary")),
    message === "" ? null : h("p", { class: "memories-problem", role: "alert" }, message),
    h(Button, { kind: "quiet", busy: busy !== null, onClick: onSkip }, t("simpleMemories.review.skip")));
}
