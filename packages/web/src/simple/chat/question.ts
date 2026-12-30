// A question of the agent, asked in the conversation it belongs to. The sentence, what a yes needs and the way to answer are the ones of the
// whole simple view (../question-text.ts, ../question-decide.ts); only the place is new. A yes that needs more than a tap is not given here
// but on the questions page; a no always works.
import { h } from "preact";
import { useEffect, useRef, useState } from "preact/hooks";
import { t } from "../../i18n.ts";
import { maskSecrets, publicPeerTrustSummary } from "../../pages/approvals/mask.ts";
import { currentRole, roleIn } from "../../pages/common/load.ts";
import type { ApprovalRecord } from "../../pages/common/surfaces-rpc.ts";
import type { View } from "../../view.ts";
import { simplePath } from "../nav.ts";
import { decideQuestion, type Decision } from "../question-decide.ts";
import { questionText } from "../question-text.ts";
import { Avatar, Button, Details, glyph, type DetailItem } from "../ui/index.ts";

/** A question that has just appeared does not take an answer at once: a tap meant for what was there before must not answer it unread. */
const SETTLE_MS = 350;

/** Two versions of a question are two questions. Use it as the key: a changed one starts over instead of changing under the finger. */
export const versionOf = (a: ApprovalRecord): string => JSON.stringify(a);

/** `onAnswered` gets the sentence that says what became of the question; the question itself is gone by then. */
export function Question({ a, name, onAnswered }: { a: ApprovalRecord; name: string; onAnswered: (said: string) => void }): View {
  const [busy, setBusy] = useState(false);
  const [settled, setSettled] = useState(false);
  const [problem, setProblem] = useState("");
  /** The server wants more than a tap although the request did not say so. */
  const [more, setMore] = useState(false);
  const lock = useRef(false);
  useEffect(() => { const id = setTimeout(() => { setSettled(true); }, SETTLE_MS); return () => { clearTimeout(id); }; }, []);

  const { sentence, facts, needsProof } = questionText(a, name);
  const decide = async (decision: Decision): Promise<void> => {
    if (lock.current) return;
    lock.current = true;
    setBusy(true); setProblem("");
    const r = await decideQuestion(a, decision);
    if (r.ok) { onAnswered(t(decision === "approve" ? "simpleChat.ask.allowed" : "simpleChat.ask.declined")); return; }
    if (r.why === "gone") { onAnswered(r.message); return; }
    lock.current = false;
    setBusy(false);
    setMore(r.why === "proof");
    setProblem(r.message);
  };

  const wait = busy || !settled;
  const elsewhere = needsProof || more, mayDecide = roleIn(currentRole(), ["owner", "admin"]);
  const items = ([
    ["simpleChat.ask.targets", maskSecrets((a.targets ?? []).join("\n"))],
    ["simpleChat.ask.summary", publicPeerTrustSummary(a) ?? maskSecrets(a.summary ?? "")],
    ["simpleChat.ask.right", a.capability],
    ["simpleChat.ask.tool", a.tool ?? ""],
  ] as const).flatMap(([key, value]): DetailItem[] => (value === "" ? [] : [{ label: t(key), value }]));

  return h("section", { class: "chat-s-ask", "aria-label": t("simpleChat.ask.label", { name }) },
    h("div", { class: "chat-s-ask-top" },
      h(Avatar, { id: a.subject.id, name, waiting: true }),
      h("div", { class: "chat-s-ask-text" },
        h("p", { class: "chat-s-ask-sentence" }, sentence),
        facts.length === 0 ? null : h("ul", null, facts.map((f) => h("li", { key: f.id, "data-tone": f.tone }, glyph(f.icon, 19, 2.1), f.text))),
        !mayDecide ? h("p", null, t("simpleChat.ask.notYou")) : elsewhere && problem === "" ? h("p", null, t("simpleChat.ask.more")) : null),
      mayDecide ? h("div", { class: "s-actions" },
        h(Button, { busy: wait, onClick: () => { void decide("deny"); } }, t("simpleChat.ask.no")),
        elsewhere ? h(Button, { kind: "primary", href: simplePath("approvals", a.id) }, t("simpleChat.ask.open"))
          : h(Button, { kind: "primary", busy: wait, onClick: () => { void decide("approve"); } }, t("simpleChat.ask.yes"))) : null),
    h("p", { class: problem === "" ? "sr-only" : "chat-s-ask-problem", role: "alert" }, problem),
    h(Details, { items }, a.agentReason ? h("p", { class: "chat-s-ask-words" }, h("span", null, t("simpleChat.ask.words", { name })), h("q", { dir: "auto" }, maskSecrets(a.agentReason))) : null));
}
