// One memory in a list: a sentence, whose it is and since when. Opened, it shows everything that is known about it and can be forgotten.
import { h } from "preact";
import { useId, useLayoutEffect, useRef, useState } from "preact/hooks";
import { t } from "../../i18n.ts";
import type { View } from "../../view.ts";
import { simplePath } from "../nav.ts";
import { Ask, Avatar, Button, glyph, type AskResult } from "../ui/index.ts";
import { forget, isDream, type Agent, type Forgotten, type Known, type Rights } from "./model.ts";
import { clock, fromWhom, nameOf, sentenceOf, short, when } from "./say.ts";

/** Characters: of the sentence in the list, of the sentence in a question, and from when on a text is shown in part first. */
const SENTENCE = 240;
export const QUOTE = 180;
const LONG = 900;

/** What did not work, for the question that is still open. */
export const FORGET_FAILED = { denied: "simpleMemories.forget.denied", "still-there": "simpleMemories.forget.still", unclear: "simpleMemories.forget.unclear" } as const;

export type RowProps = {
  k: Known;
  agents: readonly Agent[];
  rights: Rights;
  /** Under the heading of a day the row says the time, elsewhere it says the day. */
  timed: boolean;
  open: boolean;
  onToggle: () => void;
  onForgotten: (r: Extract<Forgotten, { ok: true }>) => void;
};

export function MemoryRow({ k, agents, rights, timed, open, onToggle, onForgotten }: RowProps): View {
  const id = useId();
  const item = useRef<HTMLLIElement>(null);
  const row = useRef<HTMLButtonElement>(null);
  // At the lower edge of the screen it would open out of sight, on a phone behind the bar.
  useLayoutEffect(() => { if (open) item.current?.scrollIntoView({ block: "nearest" }); }, [open]);
  const { card } = k;
  const owner = card.sharedBy ?? k.agent.id;
  const from = fromWhom(k, agents);
  return h("li", { ref: item, class: "memories-item" },
    h("button", { ref: row, type: "button", class: "memories-row", "aria-expanded": open, "aria-controls": id, onClick: onToggle },
      h(Avatar, { id: owner, name: nameOf(owner, agents), size: "xs" }),
      h("span", { class: "memories-words" },
        h("span", { class: "memories-text" }, short(sentenceOf(card), SENTENCE)),
        h("span", { class: "memories-from" }, card.createdAt === null ? from : `${from}, ${timed ? clock(card.createdAt) : when(card.createdAt)}`)),
      card.scope === "user" ? h("span", { class: "memories-lock" }, glyph("lock", 17, 2), t("simpleMemories.onlyYou")) : null),
    h("div", { id, class: "memories-more", hidden: !open }, open ? h(More, { k, agents, rights, onForgotten, back: () => { row.current?.focus(); } }) : null));
}

function More({ k, agents, rights, onForgotten, back }: Pick<RowProps, "k" | "agents" | "rights" | "onForgotten"> & { back: () => void }): View[] {
  const { card } = k;
  const [all, setAll] = useState(false);
  /** The question is open, and through this agent the memory would be forgotten. */
  const [asking, setAsking] = useState<Agent | null>(null);
  const acts = useRef<HTMLDivElement>(null);
  const asked = useRef(false);
  // The question was closed without a yes: the focus returns to the button that raised it, or to the memory when a refusal took the button away.
  useLayoutEffect(() => {
    if (asked.current && asking === null) { const b = acts.current?.querySelector("button"); if (b) b.focus(); else back(); }
    asked.current = asking !== null;
  }, [asking]);
  const text = card.text.trim();
  const sentence = short(sentenceOf(card), SENTENCE);
  const long = text.length > LONG && !all;
  const through = rights.through(k);
  const about = [
    card.createdAt === null ? null : t("simpleMemories.since", { when: when(card.createdAt), time: clock(card.createdAt) }),
    isDream(k) ? t("simpleMemories.known.dream") : card.scope === "user" ? t("simpleMemories.known.user") : card.scope === "workspace" ? t("simpleMemories.known.workspace") : null,
    through === null ? t("simpleMemories.readOnly") : null,
  ].filter((s) => s !== null).join(" ");
  return [
    ...(text.replace(/\s+/g, " ") === sentence ? [] : [h("p", { key: "text", class: "memories-full", "data-cut": String(long) }, text)]),
    ...(long ? [h("div", { key: "all" }, h(Button, { kind: "quiet", onClick: () => { setAll(true); } }, t("simpleMemories.readAll")))] : []),
    ...(about === "" ? [] : [h("p", { key: "about", class: "memories-about" }, about)]),
    ...(asking !== null ? [h(Ask, {
      key: "ask", question: t("simpleMemories.forget.question"), detail: t("simpleMemories.forget.detail", { text: short(sentence, QUOTE) }),
      yes: t("simpleMemories.forget"), no: t("simpleMemories.forget.keep"), danger: true,
      onNo: () => { setAsking(null); },
      onYes: async (): Promise<AskResult> => {
        const r = await forget(k, asking, agents);
        if (r.ok) { onForgotten(r); return { ok: true }; }
        if (r.why === "denied") rights.refuse(asking);
        return { ok: false, message: t(FORGET_FAILED[r.why]) };
      },
    })] : []),
    ...(through === null ? [] : [
      h("div", { key: "do", ref: acts, class: "s-actions", hidden: asking !== null }, h(Button, { size: "s", onClick: () => { setAsking(through); } }, t("simpleMemories.forget"))),
      h("p", { key: "wrong", class: "memories-about", hidden: asking !== null || isDream(k) }, t("simpleMemories.wrong", { who: through.name }), " ", h("a", { href: `#${simplePath("chat")}` }, t("simpleMemories.wrong.go"))),
    ]),
  ];
}
