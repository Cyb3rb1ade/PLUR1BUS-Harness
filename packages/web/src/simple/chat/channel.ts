// A conversation the person holds on Telegram or another channel, to read along. It is written there and nowhere else, so there is no box here.
import { h } from "preact";
import { useEffect, useRef, useState } from "preact/hooks";
import { getApi } from "../../api/shared.ts";
import { t } from "../../i18n.ts";
import { parseSessionEvent } from "../../pages/chat/controller.ts";
import { useLoad } from "../../pages/common/load.ts";
import type { View } from "../../view.ts";
import { listen } from "../events.ts";
import type { SimpleItem } from "../nav.ts";
import { Empty, Waiting } from "../ui/index.ts";
import { Unloaded } from "./away.ts";
import { Flow } from "./flow.ts";
import { Head } from "./head.ts";
import { isGone } from "./line.ts";
import { channelName, CHANNELS_PATH, type ChannelChat } from "./list.ts";
import { nameOf } from "./people.ts";
import { backToList, Bare, useHeadingFocus } from "./talk.ts";
import type { Row } from "./turns.ts";

type Answer = { session: ChannelChat; messages: { role: "system" | "user" | "assistant" | "tool"; text: string; createdAt: number }[] } | null;
/** The server hands out the newest messages only, and says nothing about earlier ones. */
const NEWEST = 200;

export function ChannelTalk({ item, sessionId, narrow }: { item: SimpleItem; sessionId: string; narrow: boolean }): View {
  const [version, setVersion] = useState(0);
  const log = useRef<HTMLDivElement>(null);
  const { state, reload } = useLoad(async (signal): Promise<Answer> => {
    try { return await getApi().get<Answer>(`${CHANNELS_PATH}/${encodeURIComponent(sessionId)}`, { signal }); } catch (e) { if (isGone(e)) return null; throw e; }
  }, [sessionId], version);
  useEffect(() => {
    const again = (): void => { setVersion((n) => n + 1); };
    return listen((e) => { const ev = parseSessionEvent(e); if (ev?.sessionId === sessionId && ev.type.startsWith("turn.")) again(); }, again);
  }, [sessionId]);
  useHeadingFocus(narrow, state.status === "ok");

  if (state.status === "loading") return h(Bare, { narrow }, h(Waiting, {}));
  if (state.status === "fail") return h(Bare, { narrow }, h(Unloaded, { failure: state.failure, again: reload }));
  if (state.data === null) return h(Bare, { narrow }, h(Empty, { title: t("simpleChat.gone.title"), text: t("simpleChat.gone.channel"), icon: "chat" }));

  const { session, messages } = state.data;
  const name = nameOf(session.agentId), channel = channelName(session.channel);
  const rows = messages.flatMap((m, i): Row[] => {
    const key = `${m.createdAt}:${i}`;
    return m.role === "user" ? [{ kind: "mine", key, text: m.text }] : m.role === "assistant" ? [{ kind: "answer", key, text: m.text, state: "done", error: null, memories: [] }] : [];
  });
  return h("div", { class: "chat-s-talk" },
    h(Head, { agentId: session.agentId, name, about: t("simpleChat.channel.on", { channel }), ...(narrow ? { back: backToList() } : {}), menu: () => h("a", { href: `#${item.expert}/channel/${encodeURIComponent(sessionId)}` }, t("simple.openExpert")) }),
    h(Flow, { name, rows, log, toEnd: rows.length }),
    h("div", { class: "chat-s-foot" }, h("p", null, t("simpleChat.channel.read", { channel }), messages.length < NEWEST ? null : ` ${t("simpleChat.channel.newest", { channel })}`)));
}
