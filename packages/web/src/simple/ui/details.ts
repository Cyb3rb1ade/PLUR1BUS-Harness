import { h, type ComponentChildren } from "preact";
import { useId, useState } from "preact/hooks";
import { t } from "../../i18n.ts";
import type { View } from "../../view.ts";

export type DetailItem = { label: string; value: string };
export type DetailsProps = {
  /** The technical facts, as label and value. */
  items?: readonly DetailItem[];
  /** Anything else that belongs behind the button. */
  children?: ComponentChildren;
  open?: boolean;
};

/** The place for everything technical: closed until the person asks for it ("Details zeigen"). Keys, commands and paths belong in here
 *  and nowhere else. `h(Details, { items: [{ label: t("simpleApprovals.command"), value: command }] })` */
export function Details({ items = [], children, open: startOpen = false }: DetailsProps): View {
  const id = useId();
  const [open, setOpen] = useState(startOpen);
  return h("div", { class: "s-details" },
    h("button", { type: "button", class: "s-details-toggle", "aria-expanded": open, "aria-controls": id, onClick: () => { setOpen(!open); } }, open ? t("simple.details.hide") : t("simple.details.show")),
    h("div", { id, class: "s-details-body", hidden: !open },
      open && items.length > 0 ? h("dl", null, items.map((i) => h("div", { key: i.label }, h("dt", null, i.label), h("dd", null, i.value)))) : null,
      open ? children : null));
}
