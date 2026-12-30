// The agents that did not answer. Every view of the page says so: a list with a gap in it must not look complete, nor an empty one empty.
import { h } from "preact";
import { lang, t } from "../../i18n.ts";
import type { View } from "../../view.ts";
import { Button, Sentence } from "../ui/index.ts";
import type { Trouble } from "./model.ts";

/** One that the person may not read is not mentioned: nothing is missing that would be theirs to see. */
export const unanswered = (troubles: readonly Trouble[]): Trouble[] => troubles.filter((x) => x.failure.kind !== "forbidden");

/** `nothing`: the ones that did answer have nothing to show; the sentence then stands alone. */
export function Missing({ troubles, nothing = false, onRetry }: { troubles: readonly Trouble[]; nothing?: boolean; onRetry: () => void }): View | null {
  const gap = unanswered(troubles);
  if (gap.length === 0) return null;
  const who = new Intl.ListFormat(lang.value, { type: "conjunction" }).format(gap.map((x) => x.agent.name));
  return h(Sentence, {
    tone: "warn", live: true, text: t(gap.length === 1 ? "simpleMemories.missing.one" : "simpleMemories.missing.many", { who }),
    detail: t(nothing ? "simpleMemories.missing.nothing" : "simpleMemories.missing.gap"),
    // Asking again does not bring a function that is not there.
    ...(gap.some((x) => x.failure.kind === "error") ? { actions: h(Button, { size: "s", onClick: onRetry }, t("simple.retry")) } : {}),
  });
}
