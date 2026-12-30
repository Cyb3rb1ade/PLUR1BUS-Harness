import { h } from "preact";
import { t } from "../i18n.ts";
import type { View } from "../view.ts";
import { SIMPLE_LANDING } from "./nav.ts";
import { Button, SimplePage } from "./ui/index.ts";

export function NotFoundPage(): View {
  return h(SimplePage, { title: t("simple.notFound.title"), lead: t("simple.notFound.text") },
    h("div", { class: "s-actions" }, h(Button, { kind: "primary", href: SIMPLE_LANDING }, t("simple.backToToday"))));
}
