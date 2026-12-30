// Canvas S1Chat and S1Phone: the chats and one conversation, without model and usage figures. Addresses:
//   chat                        the chats; a wide window goes on to the newest one, or to a new one when there is none
//   chat/new[/<agent>[/quiet]]  a new chat; quiet: it is not to be remembered
//   chat/<id>                   a chat
//   chat/channel/<id>           a conversation held on Telegram or another channel, to read along
//   chat/archive                chats that were put away
import { h } from "preact";
import { useEffect, useLayoutEffect, useRef, useState } from "preact/hooks";
import { t } from "../../i18n.ts";
import { registerArea } from "../../i18n/index.ts";
import * as area from "../../i18n/simple-chat.ts";
import { compact } from "../../layout.ts";
import { parseSessionEvent } from "../../pages/chat/controller.ts";
import { list, refreshList } from "../../pages/chat/store.ts";
import { navigate, subSegments } from "../../router.ts";
import type { View } from "../../view.ts";
import { listen } from "../events.ts";
import { simplePath } from "../nav.ts";
import type { SimplePageProps } from "../registry.ts";
import { Empty, Waiting } from "../ui/index.ts";
import { ChannelTalk } from "./channel.ts";
import { Archive, newestChat, refreshChannelChats, shelved, Side } from "./list.ts";
import { mayWrite, refreshAgents } from "./people.ts";
import { Begin, Pick } from "./start.ts";
import { Bare, NEW, QUIET, Talk } from "./talk.ts";
import "./simple-chat.css";

registerArea("simpleChat", area);

/** Chats also go on elsewhere: on Telegram, in another window. The list follows, at most twice a second. True once it has been asked for in
 *  this visit; until then it may be the one of the last visit. */
function useCurrentList(): boolean {
  const [asked, setAsked] = useState(false);
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const again = (): void => { void refreshList(true); void refreshChannelChats(); };
    void refreshList(list.peek().status === "ready").then(() => { setAsked(true); });
    void refreshChannelChats();
    void refreshAgents();
    const stop = listen((e) => {
      const type = parseSessionEvent(e)?.type;
      if ((type === "turn.started" || type === "turn.completed") && timer === undefined) timer = setTimeout(() => { timer = undefined; again(); }, 500);
    }, () => { again(); void refreshAgents(); });
    return () => { clearTimeout(timer); stop(); };
  }, []);
  return asked;
}

export function ChatPage({ item, sub }: SimplePageProps): View {
  const asked = useCurrentList();
  const [first, second, third] = subSegments(sub);
  // Below 1024 px there is room for one of the two: the chats, or the conversation with a way back.
  const narrow = compact.value;
  const newest = first === undefined && !narrow && asked ? newestChat() : undefined;
  const root = useRef<HTMLDivElement>(null), arrived = useRef(false), passing = useRef(false);
  useLayoutEffect(() => {
    if (newest === undefined) return;
    passing.current = true;
    navigate(simplePath("chat", newest), { replace: true });
  }, [newest]);
  useLayoutEffect(() => {
    if (first !== undefined) {
      if (!passing.current) shelved.value = null;
      passing.current = false;
    }
    // The address says that something else is open now; the frame only moves the focus between pages.
    if (arrived.current && narrow) root.current?.querySelector<HTMLElement>("h1")?.focus();
    arrived.current = true;
  }, [sub]);

  const open = first === undefined && (!asked || newest !== undefined) ? h(Waiting, {})
    : first === undefined || first === NEW ? !mayWrite() ? h(Bare, { narrow }, h(Empty, { title: t("simpleChat.readOnly"), icon: "chat" }))
      : second === undefined ? h(Pick, { narrow }) : h(Begin, { key: second, agentId: second, quiet: third === QUIET, narrow })
    : first === "archive" ? h(Archive, { narrow })
      : first === "channel" && second !== undefined ? h(ChannelTalk, { key: second, item, sessionId: second, narrow })
        : h(Talk, { key: first, item, sessionId: first, narrow });
  const current = first === "channel" ? second ?? null : first ?? null;
  return h("div", { ref: root, class: "s-page chat-s-app", "data-narrow": narrow, ...(narrow && first !== undefined ? { "data-alone": "true" } : {}) },
    narrow && first !== undefined ? null : h(Side, { key: "side", item, current }),
    narrow && first === undefined ? null : h("div", { key: "open", class: "chat-s-open" }, open));
}
