// The view "Dreams": a dream as a text to read. The diary is not open to a browser (docs/dreams.md), but both engines keep every dream as a
// memory as well, with `origin` "dream" and the narrative as its text (dream_memory.rs); those come with the list.
import { h } from "preact";
import { useEffect, useRef, useState } from "preact/hooks";
import { lang, t } from "../../i18n.ts";
import type { MemoryCard } from "../../pages/memory/rpc-types.ts";
import type { View } from "../../view.ts";
import { Button, Empty, Failed, Waiting } from "../ui/index.ts";
import { Missing, unanswered } from "./missing.ts";
import { nightHeading, sentenceOf, short } from "./say.ts";
import { reasonFor, type FeedState } from "./state.ts";

/** Dreams to have before the page stops going back by itself; it asks for the largest parts, because dreams are few among the memories. */
const ENOUGH = 5;
const PART = 100;
const HEADLINE = 120;

/** A dream is one text, and its short form is the first sentence of it. That sentence becomes the heading and the text goes on from there. */
export function taleOf(card: MemoryCard): { title: string; text: string } {
  const text = card.text.trim(), first = sentenceOf(card);
  const splits = first !== "" && [...first].length <= HEADLINE && /[.!?…]$/.test(first) && text.startsWith(first) && text.length > first.length;
  return splits ? { title: first.replace(/\.$/, ""), text: text.slice(first.length).trim() } : { title: t("simpleMemories.dreams.untitled"), text };
}

export function DreamsView({ state }: { state: FeedState }): View {
  const { feed, busy, load, looked } = state;
  const [picked, setPicked] = useState<string | null>(null);
  const head = useRef<HTMLHeadingElement>(null);
  const turn = useRef(false);
  const dreams = state.shown(feed.dreams).filter((k) => k.card.id !== state.last?.k.card.id);
  const back = (): void => { const n = feed.dreams.length; void load(() => feed.dreams.length > n, PART); };
  useEffect(() => {
    if (state.refresh() || busy || looked) return;
    state.look();
    if (feed.more && feed.dreams.length < ENOUGH) void load(() => feed.dreams.length >= ENOUGH, PART);
  }, [busy]);
  // Another dream was picked: reading goes on at its heading, which on a phone stands above the list.
  useEffect(() => { if (turn.current) { turn.current = false; head.current?.focus(); } }, [picked]);

  const again = (): void => { void load(() => true); };
  const older = feed.more ? h(Button, { busy, onClick: back }, busy ? t("simple.loading") : t("simpleMemories.dreams.older")) : null;
  const dream = dreams.find((k) => k.card.id === picked) ?? dreams[0];
  if (dream === undefined) {
    if (busy || !looked) return h(Waiting, {});
    if (feed.allFailed) return h(Failed, { failure: reasonFor(feed.troubles), onRetry: again });
    if (!feed.more && unanswered(feed.troubles).length > 0) return h(Missing, { troubles: feed.troubles, nothing: true, onRetry: again });
    const date = feed.back === null ? null : new Intl.DateTimeFormat(lang.value, { day: "numeric", month: "long", year: "numeric" }).format(new Date(feed.back));
    return date === null ? h(Empty, { title: t("simpleMemories.dreams.none"), text: t("simpleMemories.dreams.noneText"), icon: "spark" })
      : h(Empty, { title: t("simpleMemories.dreams.notFound"), text: t("simpleMemories.dreams.noneSince", { date }), icon: "spark" }, older);
  }
  const tale = taleOf(dream.card);
  // Whose dream it was is part of the list only when more than one agent dreams.
  const several = new Set(dreams.map((k) => k.agent.id)).size > 1;
  return h("div", { class: "memories-dreams" }, h(Missing, { troubles: feed.troubles, onRetry: again }), h("section", { class: "memories-stage", "data-single": String(dreams.length === 1 && older === null) },
    h("article", { class: "memories-dream" },
      h("p", { class: "memories-night" }, t("simpleMemories.dreams.by", { day: nightHeading(dream.card.createdAt), who: dream.agent.name })),
      h("h2", { ref: head, tabIndex: -1 }, tale.title),
      tale.text.split(/\n{2,}/).map((p, i) => h("p", { key: i, class: "memories-tale" }, p)),
      h("p", { class: "memories-dream-note" }, t("simpleMemories.dreams.note"))),
    dreams.length === 1 && older === null ? null : h("div", { class: "memories-nights" },
      h("h3", null, t("simpleMemories.dreams.all")),
      h("ul", null, dreams.map((k) => h("li", { key: k.card.id }, h("button", {
        type: "button", class: "memories-pick", "aria-pressed": k === dream, onClick: () => { if (k !== dream) { turn.current = true; setPicked(k.card.id); } },
      }, h("span", { class: "memories-pick-day" }, several ? `${nightHeading(k.card.createdAt)}, ${k.agent.name}` : nightHeading(k.card.createdAt)), h("span", { class: "memories-pick-title" }, short(sentenceOf(k.card), 60)))))),
      older)));
}
