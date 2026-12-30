import { h, type ComponentChildren } from "preact";
import type { View } from "../../view.ts";

export type SentenceProps = {
  /** The sentence itself. Plain words, made from data the API answered, never from an agent's own text. */
  text: ComponentChildren;
  /** A second, smaller line; may hold a link. */
  detail?: ComponentChildren;
  /** plain: a white card (default). good, warn, bad: a tinted one. dark: the preview of a change. */
  tone?: "plain" | "good" | "warn" | "bad" | "dark";
  /** A face in front. */
  lead?: ComponentChildren;
  /** Buttons, the main one last. */
  actions?: ComponentChildren;
  /** Name of the region for assistive technology ("Question from Forge"). */
  label?: string;
  /** Announce it when it appears: the result of something the person just did. */
  live?: boolean;
};

/** One sentence and what can be done about it: a question, a result, a hint.
 *  h(Sentence, { text: t("simpleToday.ask", { name }), lead: h(Avatar, …), actions: [h(Button, …), h(Button, …)] }) */
export function Sentence({ text, detail, tone = "plain", lead, actions, label, live = false }: SentenceProps): View {
  return h(label === undefined ? "div" : "section", { class: "s-sentence", "data-tone": tone, ...(label === undefined ? {} : { "aria-label": label }), ...(live ? { role: "status" } : {}) },
    lead ?? null,
    h("div", { class: "s-sentence-text" }, h("p", { class: "s-sentence-main" }, text), detail === undefined ? null : h("p", { class: "s-sentence-detail" }, detail)),
    actions === undefined ? null : h("div", { class: "s-actions" }, actions));
}
