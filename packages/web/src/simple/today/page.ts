// Canvas S1Today: one sentence about the situation, the open question to answer right here, the live map, three pieces of news.
import { h } from "preact";
import { t } from "../../i18n.ts";
import { registerArea } from "../../i18n/index.ts";
import * as area from "../../i18n/simple-today.ts";
import type { View } from "../../view.ts";
import type { SimplePageProps } from "../registry.ts";
import { Soon } from "../soon.ts";
import "./simple-today.css";

registerArea("simpleToday", area);

export function TodayPage({ item, sub }: SimplePageProps): View {
  return h(Soon, { title: t("simpleToday.title"), item, ...(sub === undefined ? {} : { sub }) });
}
