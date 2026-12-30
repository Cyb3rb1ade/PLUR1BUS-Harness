// Canvas S1Memories: search and sentences, things to sort out one at a time, dreams as text to read.
import { h } from "preact";
import { t } from "../../i18n.ts";
import { registerArea } from "../../i18n/index.ts";
import * as area from "../../i18n/simple-memories.ts";
import type { View } from "../../view.ts";
import type { SimplePageProps } from "../registry.ts";
import { Soon } from "../soon.ts";
import "./simple-memories.css";

registerArea("simpleMemories", area);

export function MemoriesPage({ item, sub }: SimplePageProps): View {
  return h(Soon, { title: t("simpleMemories.title"), item, ...(sub === undefined ? {} : { sub }) });
}
