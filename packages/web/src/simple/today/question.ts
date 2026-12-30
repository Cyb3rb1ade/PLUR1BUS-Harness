// The question that waits longest, to answer right here (canvas S1Today; on a phone S1Phone: one tap leads to the page that asks one after the
// other). The sentence and its facts come from the checked data of the action, never from the agent's own words (../question-text.ts).
// A yes that needs more than a tap is not given here: that page asks for the rest. A no always works.
import { h } from "preact";
import { useEffect, useRef, useState } from "preact/hooks";
import { t } from "../../i18n.ts";
import type { ApprovalRecord } from "../../pages/common/surfaces-rpc.ts";
import type { View } from "../../view.ts";
import { simplePath } from "../nav.ts";
import { decideQuestion } from "../question-decide.ts";
import { questionText } from "../question-text.ts";
import { Avatar, Button, glyph, Sentence } from "../ui/index.ts";

export type Answer = "allowed" | "denied" | "gone";

/** A question that has just appeared does not take an answer yet: it may stand where the last one stood, under a finger that is already moving. */
const READ_FIRST_MS = 450;

export function QuestionRow({ approval, name, onAnswered }: { approval: ApprovalRecord; name: string; onAnswered: (a: Answer) => void }): View {
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState("");
  const [ready, setReady] = useState(false);
  const [refused, setRefused] = useState(false);
  const lock = useRef(false);
  useEffect(() => { const timer = setTimeout(() => { setReady(true); }, READ_FIRST_MS); return () => { clearTimeout(timer); }; }, []);
  const { sentence, facts, needsProof } = questionText(approval, name);
  const page = simplePath("approvals", approval.id);

  const answer = async (decision: "approve" | "deny"): Promise<void> => {
    if (lock.current) return;
    lock.current = true;
    setBusy(true); setMessage("");
    const r = await decideQuestion(approval, decision);
    if (r.ok) { onAnswered(decision === "approve" ? "allowed" : "denied"); return; }
    if (r.why === "gone") { onAnswered("gone"); return; }
    lock.current = false;
    setBusy(false); setMessage(r.message); setRefused(r.why === "proof");
  };

  const face = (size: "s"): View => h(Avatar, { id: approval.subject.id, name, size });
  return h("div", { class: "today-ask" },
    h("div", { class: "today-ask-wide" },
      h(Sentence, {
        label: t("simpleToday.ask.region", { name }), lead: face("s"), text: sentence,
        detail: [facts.map((f) => f.text).join(". "), facts.length > 0 ? ". " : "", h("a", { key: "more", href: `#${page}` }, t("simpleToday.ask.more"))],
        actions: [
          h(Button, { key: "deny", busy: busy || !ready, onClick: () => { void answer("deny"); } }, t("simpleToday.ask.deny")),
          needsProof || refused
            ? h(Button, { key: "look", kind: "primary", href: page }, t("simpleToday.look"))
            : h(Button, { key: "allow", kind: "primary", busy: busy || !ready, onClick: () => { void answer("approve"); } }, t("simpleToday.ask.allow")),
        ],
      }),
      message === "" ? null : h("p", { class: "today-ask-error", role: "alert" }, message)),
    h("a", { class: "today-ask-tap", href: `#${page}` }, face("s"),
      h("span", { class: "today-ask-words" }, h("span", { class: "today-ask-sentence" }, sentence), h("span", { class: "today-ask-hint" }, t("simpleToday.ask.tap"))),
      glyph("next", 20, 2.2)));
}
