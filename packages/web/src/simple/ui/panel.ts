import { h, type ComponentChildren } from "preact";
import { useId } from "preact/hooks";
import type { View } from "../../view.ts";

export type PanelProps = {
  title?: string;
  /** Heading level of the title; 2 under the page heading (default). */
  level?: 2 | 3;
  /** Rows (`Row`) that run from edge to edge with a line between them, instead of padded content. */
  rows?: boolean;
  children?: ComponentChildren;
};

/** The white card of the simple view. `h(Panel, { title: t("simpleAgents.may"), rows: true }, h(Row, …), h(Row, …))` */
export function Panel({ title, level = 2, rows = false, children }: PanelProps): View {
  const id = useId();
  return h("section", { class: "s-panel", ...(rows ? { "data-rows": "true" } : {}), ...(title === undefined ? {} : { "aria-labelledby": id }) },
    title === undefined ? null : h(`h${level}`, { id, class: "s-panel-title" }, title),
    children);
}

export type RowProps = {
  /** What it is, in a few words. */
  title: ComponentChildren;
  /** One short sentence about it. */
  detail?: ComponentChildren;
  /** A face or an icon in front. */
  lead?: ComponentChildren;
  /** The control at the end: a Switch, a Choice, a Button. */
  children?: ComponentChildren;
};

/** One line of a Panel with `rows`: words on the left, one control on the right; on a phone the control moves below when it needs the room. */
export function Row({ title, detail, lead, children }: RowProps): View {
  return h("div", { class: "s-row" },
    lead ?? null,
    h("div", { class: "s-row-text" }, h("span", { class: "s-row-title" }, title), detail === undefined ? null : h("span", { class: "s-row-detail" }, detail)),
    children === undefined ? null : h("div", { class: "s-row-end" }, children));
}
