// What came of forgetting, in the place where the memory was: exactly what the answer said, and where the same is still written.
import { h } from "preact";
import { useEffect, useMemo, useRef, useState } from "preact/hooks";
import { t } from "../../i18n.ts";
import type { View } from "../../view.ts";
import { Ask, Sentence, type AskResult } from "../ui/index.ts";
import { forget, type Agent, type Forgotten, type Known, type Rights } from "./model.ts";
import { FORGET_FAILED, QUOTE } from "./row.ts";
import { fromWhom, nameOf, short } from "./say.ts";

export type ForgottenProps = {
  k: Known;
  r: Extract<Forgotten, { ok: true }>;
  agents: readonly Agent[];
  rights: Rights;
  /** Another memory that said the same is forgotten as well. */
  onAlso: (id: string) => void;
};

export function ForgottenNote({ k, r, agents, rights, onAlso }: ForgottenProps): View {
  const box = useRef<HTMLDivElement>(null);
  const [at, setAt] = useState(0);
  const [gone, setGone] = useState(0);
  // Decided once: a refusal further down must not move the rest around.
  const [askable, locked] = useMemo(() => [r.rest.filter((x) => rights.through(x) !== null), r.rest.filter((x) => rights.through(x) === null)], [r]);
  // The button that was pressed is gone with the memory; the focus stays here instead of jumping to the top of the page.
  useEffect(() => { box.current?.focus(); }, []);

  const next = askable[at];
  const through = next === undefined ? null : rights.through(next);
  const said = r.confirmed ? t(r.already ? "simpleMemories.forget.already" : "simpleMemories.forget.done") : t("simpleMemories.forget.unconfirmed");
  const detail = [
    r.copy ? t("simpleMemories.forget.copy", { who: nameOf(k.card.sharedBy ?? k.agent.id, agents) }) : null,
    r.archived ? t("simpleMemories.forget.archive") : null,
    r.checked ? null : t("simpleMemories.rest.unchecked"),
  ].filter((s) => s !== null).join(" ");
  const quote = (x: Known): string => t("simpleMemories.rest.detail", { text: short(x.card.text, QUOTE), from: fromWhom(x, agents) });

  return h("li", { class: "memories-item" }, h("div", { ref: box, class: "memories-forgotten", tabIndex: -1 },
    h(Sentence, { tone: r.confirmed ? "good" : "warn", text: said, ...(detail === "" ? {} : { detail }) }),
    r.rest.length === 0 ? null : h("p", { class: "memories-same" }, r.rest.length === 1 ? t("simpleMemories.rest.one") : t("simpleMemories.rest.many", { n: r.rest.length })),
    next === undefined ? null : h(Ask, {
      key: next.card.id, question: t("simpleMemories.rest.question"), detail: quote(next), yes: t("simpleMemories.rest.yes"), no: t("simpleMemories.forget.keep"), danger: true,
      onNo: () => { setAt(at + 1); },
      onYes: async (): Promise<AskResult> => {
        if (through === null) return { ok: false, message: t("simpleMemories.forget.denied") };
        const also = await forget(next, through, []);
        if (also.ok) { onAlso(next.card.id); setGone(gone + 1); setAt(at + 1); return { ok: true }; }
        if (also.why === "denied") rights.refuse(through);
        return { ok: false, message: t(FORGET_FAILED[also.why]) };
      },
    }),
    askable.length > 0 && next === undefined ? h("p", { class: "memories-same", role: "status" }, t("simpleMemories.rest.gone", { gone, kept: askable.length - gone })) : null,
    locked.length === 0 ? null : h("div", { class: "memories-locked" }, h("p", null, t("simpleMemories.rest.locked")), h("ul", null, locked.map((x) => h("li", { key: x.card.id }, quote(x)))))));
}
