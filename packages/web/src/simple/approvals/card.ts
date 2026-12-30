// One question on screen: what is asked, what to know about it, and the answer. The sentence and the facts come from ../question-text.ts;
// everything technical and everything the agent wrote stands behind "Show details", the agent's words marked as its own.
import { h } from "preact";
import { useEffect, useId, useLayoutEffect, useRef, useState } from "preact/hooks";
import { formatDateTime, t } from "../../i18n.ts";
import { maskSecrets, publicPeerTrustSummary } from "../../pages/approvals/mask.ts";
import type { ApprovalRecord, GrantScopeName } from "../../pages/common/surfaces-rpc.ts";
import type { View } from "../../view.ts";
import { decideQuestion, type Decision } from "../question-decide.ts";
import { proofFor, questionText } from "../question-text.ts";
import { Avatar, Button, Choice, Details, glyph, type DetailItem } from "../ui/index.ts";
import { DeviceProof, PasskeyProof } from "./proof.ts";
import { forGoodInExpertMode, reachesOf, reachText } from "./reach.ts";

/** A question that has just taken the place of another one does not take an answer at once: a second tap meant for the one before must not
 *  answer it unread. */
const SETTLE_MS = 350;

const when = (iso: string): string => { const d = new Date(iso); return Number.isNaN(d.getTime()) ? "" : formatDateTime(d); };

function detailsOf(a: ApprovalRecord): { items: DetailItem[]; words: string | null; hidden: boolean } {
  const trust = publicPeerTrustSummary(a);
  const targets = (a.targets ?? []).join("\n"), summary = a.summary ?? "", words = a.agentReason ?? "";
  const items: DetailItem[] = [];
  const add = (label: string, value: string | undefined): void => { if (value !== undefined && value !== "") items.push({ label, value }); };
  add(t("simpleApprovals.details.targets"), maskSecrets(targets));
  add(t("simpleApprovals.details.summary"), trust ?? maskSecrets(summary));
  add(t("simpleApprovals.details.capability"), a.capability);
  add(t("simpleApprovals.details.tool"), a.tool);
  add(t("simpleApprovals.details.agent"), a.subject.id);
  add(t("simpleApprovals.details.risk"), t(`simpleApprovals.risk.${a.risk === "low" || a.risk === "medium" || a.risk === "high" || a.risk === "critical" ? a.risk : "unknown"}`));
  if (a.reversible !== undefined) add(t("simpleApprovals.details.final"), t(a.reversible ? "simpleApprovals.details.finalOpen" : "simpleApprovals.details.finalNo"));
  add(t("simpleApprovals.details.asked"), when(a.createdAt));
  add(t("simpleApprovals.details.until"), when(a.expiresAt));
  add(t("simpleApprovals.details.id"), a.id);
  const hidden = maskSecrets(targets) !== targets || (trust === undefined && maskSecrets(summary) !== summary) || maskSecrets(words) !== words;
  return { items, words: words === "" ? null : maskSecrets(words), hidden };
}

const REACH = { once: "simpleApprovals.reach.once", session: "simpleApprovals.reach.session", always: "simpleApprovals.reach.always" } as const;

export type QuestionCardProps = {
  a: ApprovalRecord;
  /** The name of the agent that asks. */
  name: string;
  canDecide: boolean;
  /** There are others, so this one can be put off. */
  more: boolean;
  /** This is a new version of a question that was on screen already. */
  changed: boolean;
  onAnswered: (decision: Decision) => void;
  /** The server says that it is not open any more. */
  onGone: () => void;
  onLater: () => void;
};

export function QuestionCard({ a, name, canDecide, more, changed, onAnswered, onGone, onLater }: QuestionCardProps): View {
  const id = useId();
  const box = useRef<HTMLElement>(null);
  const reaches = reachesOf(a);
  const [scope, setScope] = useState<GrantScopeName | undefined>(reaches[0]);
  const [stage, setStage] = useState<"ask" | "device" | "passkey" | "stuck">("ask");
  const [busy, setBusy] = useState(false);
  const [settled, setSettled] = useState(false);
  const [problem, setProblem] = useState("");
  // `busy` reaches the buttons with the next draw only; the lock is shut at once, and stays shut after an answer went through.
  const lock = useRef(false);
  const alive = useRef(true);
  const cameBack = useRef(false);
  const stuck = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const timer = setTimeout(() => { setSettled(true); }, SETTLE_MS);
    return () => { alive.current = false; clearTimeout(timer); };
  }, []);
  useLayoutEffect(() => {
    // The button that was pressed is gone; what stands in its place says why, and no answer gets the focus.
    if (stage === "stuck") { stuck.current?.focus({ preventScroll: true }); stuck.current?.scrollIntoView({ block: "nearest" }); return; }
    if (stage !== "ask" || !cameBack.current) return;
    cameBack.current = false;
    box.current?.querySelector<HTMLElement>("[data-answer] [data-kind=primary]")?.focus();
  }, [stage]);

  const q = questionText(a, name);
  const grave = ["passkey", "impossible"].includes(proofFor(a));
  const { items, words, hidden } = detailsOf(a);

  const send = async (decision: Decision, attest = false): Promise<void> => {
    if (lock.current) return;
    lock.current = true;
    setBusy(true); setProblem("");
    const r = await decideQuestion(a, decision, decision === "approve" ? { ...(scope === undefined ? {} : { scope }), attest } : {});
    if (!alive.current) return;
    if (r.ok) { onAnswered(decision); return; }
    if (r.why === "gone") { onGone(); return; }
    lock.current = false;
    setBusy(false);
    // The server wants a confirmation at the computer: ask the person first, it opens a dialog there.
    if (r.proof === "ask" && stage === "ask") { setStage("device"); return; }
    if (r.proof === "never") setStage("stuck");
    setProblem(r.message);
  };
  const allow = (): void => {
    const need = proofFor(a, scope);
    if (need === "none") void send("approve");
    else { setProblem(""); setStage(need === "impossible" ? "stuck" : need); }
  };
  const back = (): void => { cameBack.current = true; setProblem(""); setStage("ask"); };
  const wait = busy || !settled;

  const deny = h(Button, { key: "no", size: "l", busy: wait, onClick: () => { void send("deny"); } }, t("simpleApprovals.deny"));
  const later = h(Button, { key: "later", kind: "quiet", busy: wait, onClick: onLater }, t("simpleApprovals.later"));

  const answer = (): View => {
    if (!canDecide) {
      return h("div", { class: "approvals-note" }, h("p", null, t("simpleApprovals.noRight")), h(Button, { size: "l", busy: wait, onClick: onLater }, t("simpleApprovals.next")));
    }
    if (stage === "stuck" || proofFor(a) === "impossible") {
      const until = when(a.expiresAt);
      const why = [...(problem === "" ? [t("simpleApprovals.stuck.grave")] : []), ...(until === "" ? [] : [t("simpleApprovals.stuck.until", { when: until })])].join(" ");
      return h("div", { ref: stuck, class: "approvals-proof", role: "group", tabIndex: -1, "aria-labelledby": `${id}-stuck` },
        h("h2", { id: `${id}-stuck`, class: "approvals-proof-title" }, t("simpleApprovals.stuck.title")),
        why === "" ? null : h("p", { class: "approvals-proof-text" }, why),
        h("div", { class: "approvals-answer", "data-stuck": "true" }, deny, h(Button, { key: "later", size: "l", busy: wait, onClick: onLater }, t("simpleApprovals.later"))));
    }
    if (stage === "device") return h(DeviceProof, { busy, onBack: back, onYes: () => { void send("approve", true); } });
    if (stage === "passkey") return h(PasskeyProof, { busy, onBack: back, onYes: () => { void send("approve"); } });
    const reach = scope === undefined ? null : reachText(a, scope, name);
    return h("div", { class: "approvals-choose" },
      reaches.length > 1 && scope !== undefined ? h("div", { class: "approvals-reach" },
        h("p", { class: "approvals-reach-title", "aria-hidden": "true" }, t("simpleApprovals.reach.title")),
        h(Choice<GrantScopeName>, {
          label: t("simpleApprovals.reach.title"), value: scope, onChange: setScope,
          options: reaches.map((s) => ({ value: s, text: t(REACH[s as keyof typeof REACH]) })),
        }),
        h("p", { class: reach === null ? "sr-only" : "approvals-reach-text", role: "status" }, reach ?? "",
          reach !== null && forGoodInExpertMode(a) ? [" ", h("a", { key: "expert", href: "#/approvals" }, t("simpleApprovals.reach.expert"))] : null)) : null,
      h("div", { class: "approvals-answer", "data-answer": "true" }, deny,
        h(Button, { key: "yes", size: "l", kind: "primary", busy: wait, onClick: allow }, t("simpleApprovals.allow"))),
      more ? later : null);
  };

  return h("article", { ref: box, class: "approvals-card", "data-grave": String(grave), "data-settled": String(settled), "aria-labelledby": `${id}-q` },
    h("div", { class: "approvals-ask" },
      grave ? h("p", { class: "approvals-grave" }, glyph("warn", 18, 2.2), t("simpleApprovals.grave")) : null,
      h(Avatar, { id: a.subject.id, name, size: "m" }),
      h("h1", { id: `${id}-q`, class: "approvals-question", tabIndex: -1, ...(q.facts.length > 0 ? { "aria-describedby": `${id}-f` } : {}) }, q.sentence),
      changed ? h("p", { class: "approvals-changed", role: "status" }, t("simpleApprovals.changed")) : null,
      q.facts.length > 0 ? h("ul", { id: `${id}-f`, class: "approvals-facts" },
        q.facts.filter((f) => !(grave && f.id === "critical")).map((f) => h("li", { key: f.id, "data-tone": f.tone }, glyph(f.icon, 21, 2.2), f.text))) : null,
      h("div", { class: "approvals-details" }, h(Details, { items },
        hidden ? h("p", { class: "approvals-hidden" }, t("simpleApprovals.details.hidden")) : null,
        words === null ? null : h("figure", { class: "approvals-words" },
          h("figcaption", null, t("simpleApprovals.details.words", { name })), h("blockquote", null, words))))),
    // One region that is always there: a region that appears together with its text is not reliably announced.
    h("p", { class: problem === "" ? "sr-only" : "approvals-problem", role: "alert" }, problem),
    answer());
}
