// Canvas S1Agents: a card per agent; character, rights in everyday words, pause and archive.
import { h } from "preact";
import { t } from "../../i18n.ts";
import { registerArea } from "../../i18n/index.ts";
import * as area from "../../i18n/simple-agents.ts";
import type { View } from "../../view.ts";
import type { SimplePageProps } from "../registry.ts";
import { Soon } from "../soon.ts";
import "./simple-agents.css";

registerArea("simpleAgents", area);

export function AgentsPage({ item, sub }: SimplePageProps): View {
  return h(Soon, { title: t("simpleAgents.title"), item, ...(sub === undefined ? {} : { sub }) });
}
