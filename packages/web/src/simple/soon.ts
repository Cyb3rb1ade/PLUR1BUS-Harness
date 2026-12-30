import { h } from "preact";
import { t } from "../i18n.ts";
import { expertPathOf } from "../ui-mode.ts";
import type { View } from "../view.ts";
import type { SimpleItem } from "./nav.ts";
import { Button, Empty, SimplePage } from "./ui/index.ts";

/** Stands in for a page that is not built yet: says so and leads to the same subject in expert mode, where everything works. */
export function Soon({ title, item, sub }: { title: string; item: SimpleItem; sub?: string }): View {
  return h(SimplePage, { title },
    h(Empty, { title: t("simple.soon.title"), text: t("simple.soon.text"), icon: "spark" },
      h(Button, { kind: "primary", href: expertPathOf(sub === undefined ? { kind: "simple", item } : { kind: "simple", item, sub }) }, t("simple.openExpert"))));
}
