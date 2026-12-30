// The chats of the person, newest first: the ones held here and, to read along, the ones held on Telegram and other channels.
import { signal } from "@preact/signals";
import { h } from "preact";
import { useEffect, useState } from "preact/hooks";
import { getApi } from "../../api/shared.ts";
import { lang, t } from "../../i18n.ts";
import { getChatApi } from "../../pages/chat/api.ts";
import type { SessionRecord } from "../../pages/chat/rpc-types.ts";
import { list, refreshList } from "../../pages/chat/store.ts";
import { failureOf, useLoad } from "../../pages/common/load.ts";
import type { View } from "../../view.ts";
import { simplePath, type SimpleItem } from "../nav.ts";
import { openQuestions } from "../questions.ts";
import { Avatar, Button, Empty, glyph, LanguageToggle, Waiting } from "../ui/index.ts";
import { Unloaded } from "./away.ts";
import { chatPath } from "./line.ts";
import { mayWrite, nameOf } from "./people.ts";

/** One conversation held on a channel, as GET /api/v1/channel-dms answers it: the person's own direct messages, never a group. */
export type ChannelChat = { id: string; agentId: string; title: string; channel: string; updatedAt: number };
export const CHANNELS_PATH = "/api/v1/channel-dms";

const channelChats = signal<{ chats: readonly ChannelChat[]; failed: boolean }>({ chats: [], failed: false });

export async function refreshChannelChats(): Promise<void> {
  try {
    const { sessions } = await getApi().get<{ sessions: ChannelChat[] }>(CHANNELS_PATH);
    channelChats.value = { chats: sessions, failed: false };
  } catch (e) {
    // Without channels, or without the right to see them, there is nothing to miss.
    channelChats.value = { chats: channelChats.value.chats, failed: failureOf(e).kind === "error" };
  }
}

const CHANNELS: Readonly<Record<string, string>> = { telegram: "Telegram", discord: "Discord", slack: "Slack", signal: "Signal", matrix: "Matrix", email: "E-Mail", buzz: "Buzz" };
export const channelName = (id: string): string => (Object.hasOwn(CHANNELS, id) ? CHANNELS[id]! : id);

const DAY = 86_400_000;
const midnight = (at: number): number => { const d = new Date(at); return new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime(); };

/** "gerade eben", "14:08", "gestern", "Montag", "12. Dez." */
export function whenWords(at: number, now: number): string {
  if (now - at < 60_000) return t("simpleChat.when.now");
  const days = Math.round((midnight(now) - midnight(at)) / DAY), d = new Date(at);
  const as = (o: Intl.DateTimeFormatOptions): string => new Intl.DateTimeFormat(lang.value, o).format(d);
  if (days <= 0) return as({ hour: "2-digit", minute: "2-digit" });
  if (days === 1) return t("simpleChat.when.yesterday");
  if (days < 7) return as({ weekday: "long" });
  return as({ day: "numeric", month: "short", ...(d.getFullYear() === new Date(now).getFullYear() ? {} : { year: "numeric" }) });
}

type Line = { id: string; href: string; agentId: string; title: string; at: number; quiet: boolean; channel?: string };
const own = (s: SessionRecord): Line => ({ id: s.id, href: simplePath("chat", s.id), agentId: s.agentId, title: s.title, at: s.lastTurnAt ?? s.updatedAt, quiet: s.memoryMode === "incognito" });
const read = (c: ChannelChat): Line => ({ id: c.id, href: simplePath("chat", "channel", c.id), agentId: c.agentId, title: c.title, at: c.updatedAt, quiet: false, channel: c.channel });

/** The chat a wide window opens beside the list: the newest one, but not one that is not to be remembered, nor the one that was just put away.
 *  Undefined: there is none. */
export function newestChat(): string | undefined {
  const own = list.value.status === "ready" ? list.value.sessions.filter((s) => s.memoryMode !== "incognito" && s.id !== shelved.value?.id) : [];
  return own.toSorted((a, b) => (b.lastTurnAt ?? b.updatedAt) - (a.lastTurnAt ?? a.updatedAt))[0]?.id;
}

/** The time words go on while the page stays open. */
function useNow(): number {
  const [, again] = useState(0);
  useEffect(() => { const id = setInterval(() => { again((n) => n + 1); }, 60_000); return () => { clearInterval(id); }; }, []);
  return Date.now();
}

function Lines({ lines, current }: { lines: readonly Line[]; current: string | null }): View {
  const now = useNow();
  const waiting = new Set(openQuestions.value?.map((q) => q.sessionId));
  return h("ul", { class: "chat-s-rows" }, lines.map((l) => {
    const name = nameOf(l.agentId), when = whenWords(l.at, now), asks = waiting.has(l.id);
    return h("li", { key: l.id }, h("a", { class: "chat-s-row", href: `#${l.href}`, ...(l.id === current ? { "aria-current": "page" } : {}) },
      h(Avatar, { id: l.agentId, name, size: "xs" }),
      h("span", { class: "chat-s-row-text" },
        h("span", { class: "chat-s-row-title", dir: "auto" }, l.title || t("simpleChat.untitled")),
        h("span", { class: "chat-s-row-when", ...(asks ? { "data-asks": "true" } : {}) },
          asks ? t("simpleChat.row.asks", { name }) : l.channel === undefined ? t("simpleChat.row", { name, when }) : t("simpleChat.row.channel", { name, when, channel: channelName(l.channel) }))),
      l.quiet ? h("span", { class: "chat-s-row-quiet" }, glyph("lock", 17, 2), h("span", { class: "sr-only" }, t("simpleChat.quiet"))) : null));
  }));
}

/** The left side of the page; on a phone the whole page as long as no chat is open. */
export function Side({ item, current }: { item: SimpleItem; current: string | null }): View {
  const direct = list.value, channels = channelChats.value;
  const lines = direct.status !== "ready" ? [] : [...direct.sessions.map(own), ...channels.chats.map(read)].sort((a, b) => b.at - a.at);
  return h("section", { class: "chat-s-side", "aria-label": t("simpleChat.list") },
    h("div", { class: "chat-s-top" },
      h("h1", { tabIndex: -1 }, t("simpleChat.title")),
      mayWrite() ? h("div", { class: "chat-s-new" }, h(Button, { kind: "primary", href: simplePath("chat", "new") }, glyph("plus", 20, 2.2), h("span", { class: "chat-s-new-text" }, t("simpleChat.new")))) : null),
    h(Shelved, {}),
    h("div", { class: "chat-s-list" },
      direct.status === "loading" ? h(Waiting, {})
        : direct.status === "error" ? h(Unloaded, { failure: failureOf(direct.error), again: () => { void refreshList(true); void refreshChannelChats(); }, onRetry: () => { void refreshList(false); void refreshChannelChats(); } })
          : lines.length === 0 ? h(Empty, { title: t("simpleChat.none.title"), icon: "chat", ...(mayWrite() ? { text: t("simpleChat.none.text") } : {}) })
            : h(Lines, { lines, current }),
      direct.status === "ready" && direct.truncated ? h("p", { class: "chat-s-note" }, t("simpleChat.newest", { n: direct.sessions.length })) : null,
      channels.failed ? h("p", { class: "chat-s-note", role: "status" }, t("simpleChat.channels.failed")) : null),
    h("div", { class: "chat-s-ways" },
      direct.status === "ready" ? h("a", { href: `#${simplePath("chat", "archive")}` }, t("simpleChat.archive.link")) : null,
      h("a", { href: `#${item.expert}` }, t("simple.expertAbout", { about: t("nav.chat") }))));
}

// Putting a chat away and taking it out again.

export const archiveChat = (id: string): Promise<unknown> => getApi().post(chatPath(id, "/archive"), {});
export const restoreChat = (id: string): Promise<unknown> => getApi().post(chatPath(id, "/restore"), {});

/** The chat that was put away last, until the person goes on. */
export const shelved = signal<{ id: string; title: string } | null>(null);

function Shelved(): View {
  const s = shelved.value;
  const [failed, setFailed] = useState(false);
  const back = async (id: string): Promise<void> => {
    setFailed(false);
    try { await restoreChat(id); shelved.value = null; void refreshList(true); } catch { setFailed(true); }
  };
  // The region is always there: one that appears together with its text is not reliably announced.
  return h("div", { class: "chat-s-shelved", role: "status" }, s === null ? null : [
    h("p", { key: "text" }, failed ? t("simple.failed.short") : t("simpleChat.archive.done", { title: s.title || t("simpleChat.untitled") })),
    h(Button, { key: "back", kind: "quiet", size: "s", onClick: () => { void back(s.id); } }, t("simpleChat.archive.back"))]);
}

export function Archive({ narrow }: { narrow: boolean }): View {
  const { state, reload } = useLoad((signal) => getChatApi().rpc("session.list", { kind: "direct", archived: "only", limit: 100 }, { write: false, signal }), []);
  return h("div", { class: "chat-s-talk" },
    h("header", { class: "chat-s-head" },
      narrow ? h("a", { class: "chat-s-back", href: `#${simplePath("chat")}`, "aria-label": t("simpleChat.back") }, glyph("back", 24, 2.2)) : null,
      h("div", { class: "chat-s-who" }, h(narrow ? "h1" : "h2", { tabIndex: -1 }, t("simpleChat.archive.link"))),
      h(LanguageToggle, {})),
    h("div", { class: "chat-s-archive" }, state.status === "loading" ? h(Waiting, {})
      : state.status === "fail" ? h(Unloaded, { failure: state.failure, again: reload })
        : state.data.sessions.length === 0 ? h(Empty, { title: t("simpleChat.archive.none"), icon: "chat" })
          : h(Lines, { lines: state.data.sessions.map(own), current: null })));
}
