// Canvas S1Chat: the list of chats and one conversation, without model and usage figures.
import { h } from "preact";
import { t } from "../../i18n.ts";
import { registerArea } from "../../i18n/index.ts";
import * as area from "../../i18n/simple-chat.ts";
import type { View } from "../../view.ts";
import type { SimplePageProps } from "../registry.ts";
import { Soon } from "../soon.ts";
import "./simple-chat.css";

registerArea("simpleChat", area);

export function ChatPage({ item, sub }: SimplePageProps): View {
  return h(Soon, { title: t("simpleChat.title"), item, ...(sub === undefined ? {} : { sub }) });
}
