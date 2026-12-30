// Canvas S1Approvals and S1Phone: one question after the other, each in one sentence; everything technical behind "Show details".
//
// The question on screen stays until the person has answered it, put it off, or read what became of it. The list behind it follows the
// events (./queue.ts): a question that was answered elsewhere, ran out or changed says so in its place instead of vanishing. What the person
// answers is sent through ../question-decide.ts, once. `#/simple/approvals/<id>` starts with that question.
import { h, type ComponentChildren } from "preact";
import { useEffect, useLayoutEffect, useRef, useState } from "preact/hooks";
import { t, type Key } from "../../i18n.ts";
import { registerArea } from "../../i18n/index.ts";
import * as area from "../../i18n/simple-approvals.ts";
import { currentRole, roleIn } from "../../pages/common/load.ts";
import type { ApprovalRecord } from "../../pages/common/surfaces-rpc.ts";
import { subSegments } from "../../router.ts";
import type { View } from "../../view.ts";
import { SIMPLE_LANDING } from "../nav.ts";
import type { Decision } from "../question-decide.ts";
import { questionText } from "../question-text.ts";
import type { SimplePageProps } from "../registry.ts";
import { AllDone, Button, Empty, Failed, SimplePage, Waiting } from "../ui/index.ts";
import { QuestionCard } from "./card.ts";
import { contentOf, fateOf, useAgentNames, useExpiry, useOpenQuestions, type Fate } from "./queue.ts";
import "./simple-approvals.css";

registerArea("simpleApprovals", area);

/** So long the agent waits for an answer (docs/approvals.md §3.3); after that it goes on without one, and a yes reaches it only when it tries again. */
const AGENT_WAITS_MS = 10 * 60_000;
/** More dots than this say less than the number. */
const MAX_DOTS = 9;

/** The question on screen. pinned: the server says it is open although the list does not have it. */
type Shown = { a: ApprovalRecord; changed: boolean; pinned?: true };
/** One sentence about what just happened, kept as a key: the language can change while it is on screen. */
type Said = { key: Key; name: string };

/** Where in the row the question on screen is; at the end the dots alone, all of them done. */
function Where({ past, later, total }: { past: number; later: number; total: number }): View | null {
  if (total < 2) return null;
  const at = past + later;
  const dots = total <= MAX_DOTS;
  return h("p", { class: "approvals-where", "data-dots": String(dots) },
    at < total ? h("span", { class: "approvals-where-text" }, t("simpleApprovals.where", { n: at + 1, total })) : null,
    dots ? h("span", { class: "approvals-dots", "aria-hidden": "true" },
      Array.from({ length: total }, (_, i) => h("i", { key: i, "data-at": i < past ? "past" : i === at ? "now" : "next" }))) : null);
}

/** What became of a question that was on screen, or that a link led to, and is not open any more. */
function Gone({ id, last, nameOf, onNext, onStillOpen }: { id: string; last: ApprovalRecord | undefined; nameOf: (id: string) => string; onNext: () => void; onStillOpen: (a: ApprovalRecord) => void }): View {
  const [known, setKnown] = useState<{ fate: Fate; record?: ApprovalRecord } | null>(null);
  useEffect(() => {
    let live = true;
    void fateOf(id).then((k) => {
      if (!live) return;
      if (k.fate === "pending" && k.record !== undefined) onStillOpen(k.record);
      else setKnown(k);
    });
    return () => { live = false; };
  }, [id]);
  const a = last ?? known?.record;
  return h("article", { class: "approvals-card", "data-gone": "true" },
    h("div", { class: "approvals-ask" },
      h("h1", { class: "approvals-question", tabIndex: -1 }, t("simpleApprovals.gone.title")),
      a === undefined ? null : h("p", { class: "approvals-gone-question" }, questionText(a, nameOf(a.subject.id)).sentence),
      h("p", { class: "approvals-gone-fate", role: "status" }, known === null ? t("simple.loading") : t(`simpleApprovals.gone.${known.fate === "pending" ? "unsure" : known.fate}`))),
    h("div", { class: "approvals-answer", "data-single": "true" }, h(Button, { size: "l", kind: "primary", onClick: onNext }, t("simpleApprovals.next"))));
}

function Questions({ first, canDecide, frame }: { first: string | undefined; canDecide: boolean; frame: (body: ComponentChildren, title?: string) => View }): View {
  const { list, failure, reload } = useOpenQuestions();
  const nameOf = useAgentNames();
  /** Answered here, or seen to be gone. */
  const [past, setPast] = useState<readonly string[]>([]);
  /** Put off during this visit. */
  const [later, setLater] = useState<readonly string[]>([]);
  const [shown, setShown] = useState<Shown | null>(null);
  const [gone, setGone] = useState<{ id: string; last?: ApprovalRecord } | null>(null);
  const [said, setSaid] = useState<Said | null>(null);
  useExpiry(list, reload);

  // A link to one question puts it first, also when the page is open already.
  const wanted = useRef<string | undefined>(undefined);
  const lastFirst = useRef<string | undefined>(undefined);
  if (first !== lastFirst.current) { lastFirst.current = first; wanted.current = first; }
  useLayoutEffect(() => { if (first !== undefined) { setShown(null); setGone(null); } }, [first]);

  const open = list === null ? null : list.filter((a) => !past.includes(a.id));
  const next = open?.filter((a) => !later.includes(a.id)) ?? [];

  /** The ids of the last list, to notice what left it. */
  const listed = useRef<ReadonlySet<string>>(new Set());
  useLayoutEffect(() => {
    if (list === null) return;
    const now = new Set(list.map((a) => a.id));
    const own = [...past, shown?.a.id, gone?.id];
    if ([...listed.current].some((id) => !now.has(id) && !own.includes(id))) setSaid({ key: "simpleApprovals.said.other", name: "" });
    listed.current = now;
  }, [list]);

  // Which question is on screen, and whether it still is what it was.
  useLayoutEffect(() => {
    if (open === null || gone !== null) return;
    if (shown === null) {
      const id = wanted.current;
      wanted.current = undefined;
      const a = (id === undefined ? undefined : open.find((x) => x.id === id)) ?? (id === undefined || past.includes(id) ? next[0] : undefined);
      if (a !== undefined) setShown({ a, changed: false });
      else if (id !== undefined && !past.includes(id)) setGone({ id });
      return;
    }
    const live = open.find((a) => a.id === shown.a.id);
    if (live === undefined) { if (shown.pinned !== true) setGone({ id: shown.a.id, last: shown.a }); }
    else if (live !== shown.a) setShown({ a: live, changed: shown.changed || contentOf(live) !== contentOf(shown.a) });
  }, [list, shown, gone, past, later]);

  // The focus follows to the new heading: always after the person did something here, otherwise only when it was in the part that went away.
  const box = useRef<HTMLDivElement>(null);
  const inside = useRef(false);
  const acted = useRef(false);
  const view = gone !== null ? `gone ${gone.id}` : shown !== null ? `question ${contentOf(shown.a)}` : failure !== null ? "failed" : list === null ? "loading" : next.length > 0 ? "between" : "end";
  useEffect(() => { inside.current = box.current?.contains(document.activeElement) === true; });
  useLayoutEffect(() => {
    if (view === "between" || (!acted.current && !(inside.current && box.current?.contains(document.activeElement) !== true))) return;
    if (acted.current) window.scrollTo(0, 0);
    acted.current = false;
    box.current?.querySelector<HTMLElement>("h1")?.focus({ preventScroll: true });
  }, [view]);

  const move = (change: () => void, words: Said | null = null): void => { acted.current = true; change(); setShown(null); setGone(null); setSaid(words); };
  const pass = (id: string): void => { setPast((p) => (p.includes(id) ? p : [...p, id])); };
  const answered = (a: ApprovalRecord, decision: Decision): void => {
    const waited = Date.now() - Date.parse(a.createdAt);
    const key = decision === "deny" ? "simpleApprovals.said.denied" : waited > AGENT_WAITS_MS ? "simpleApprovals.said.allowedLate" : "simpleApprovals.said.allowed";
    move(() => { pass(a.id); }, { key, name: nameOf(a.subject.id) });
  };

  const inPlace = (body: ComponentChildren): View => frame(h("div", { ref: box, class: "approvals-queue" }, body, h("p", { class: said === null ? "sr-only" : "approvals-said", role: "status" }, said === null ? "" : t(said.key, { name: said.name }))));
  const total = past.length + (open?.length ?? 0) + (gone !== null && open?.some((a) => a.id === gone.id) !== true && !past.includes(gone.id) ? 1 : 0);
  const where = h(Where, { past: past.length, later: later.filter((id) => open?.some((a) => a.id === id)).length, total });

  if (gone !== null) {
    return inPlace([where, h("div", { key: view, class: "approvals-stack" }, h(Gone, {
      id: gone.id, last: gone.last, nameOf, onNext: () => { move(() => { pass(gone.id); }); }, onStillOpen: (a) => { setGone(null); setShown({ a, changed: false, pinned: true }); },
    }))]);
  }
  if (shown !== null) {
    const { a, changed } = shown;
    return inPlace([where, h("div", { key: view, class: "approvals-stack", "data-more": String(next.some((x) => x.id !== a.id)) }, h(QuestionCard, {
      a, name: nameOf(a.subject.id), canDecide, more: open?.some((x) => x.id !== a.id) === true, changed,
      onAnswered: (d) => { answered(a, d); }, onGone: () => { setGone({ id: a.id, last: a }); }, onLater: () => { move(() => { setLater((l) => [...l.filter((x) => x !== a.id), a.id]); }); },
    }))]);
  }
  if (failure !== null) return frame(h(Failed, { failure, onRetry: reload }), t("simpleApprovals.title"));
  if (open === null || next.length > 0) return frame(h(Waiting, {}), t("simpleApprovals.title"));

  const today = h(Button, { key: "today", kind: open.length > 0 ? "plain" : "primary", href: SIMPLE_LANDING }, t("simple.backToToday"));
  const heading = h("h1", { key: "h", class: "sr-only", tabIndex: -1 }, t("simpleApprovals.title"));
  if (open.length > 0) {
    return inPlace([heading, h(Empty, { key: "rest", icon: "today", title: t("simpleApprovals.rest.title"), text: canDecide ? t(open.length === 1 ? "simpleApprovals.rest.one" : "simpleApprovals.rest.many", { n: open.length }) : t("simpleApprovals.noRight") },
      h(Button, { key: "again", kind: "primary", onClick: () => { move(() => { setLater([]); }); } }, t("simpleApprovals.rest.again")), today)]);
  }
  if (past.length === 0) return frame(h(Empty, { icon: "check", title: t("simpleApprovals.none.title"), text: t("simpleApprovals.none.text") }, today), t("simpleApprovals.title"));
  return inPlace([heading, h(Where, { key: "where", past: past.length, later: 0, total: past.length }), h(AllDone, { key: "done", title: t("simpleApprovals.done.title"), text: t("simpleApprovals.done.text") }, today)]);
}

export function ApprovalsPage({ item, sub }: SimplePageProps): View {
  const role = currentRole();
  const frame = (body: ComponentChildren, title?: string): View => h(SimplePage, {
    ...(title === undefined ? {} : { title }), alone: true, back: { href: SIMPLE_LANDING, label: t("nav.today") }, expert: { href: item.expert, about: t("nav.approvals") },
  }, body);
  // Who may see and who may answer: docs/approvals.md §6. The server checks it again.
  if (!roleIn(role, ["owner", "admin", "operator"])) return frame(h(Failed, { failure: { kind: "forbidden", message: "" } }), t("simpleApprovals.title"));
  return h(Questions, { first: subSegments(sub)[0], canDecide: roleIn(role, ["owner", "admin"]), frame });
}
