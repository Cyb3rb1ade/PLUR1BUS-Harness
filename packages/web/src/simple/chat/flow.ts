// The conversation itself: what was said, from top to bottom. Used for the chats held here and for the ones held on a channel.
import { Fragment, h, type ComponentChildren, type RefObject } from "preact";
import { useEffect, useId, useLayoutEffect, useRef, useState } from "preact/hooks";
import { lang, t } from "../../i18n.ts";
import { useLoad } from "../../pages/common/load.ts";
import { imageUrl, rpc } from "../../pages/surfaces/data.ts";
import type { View } from "../../view.ts";
import { simplePath } from "../nav.ts";
import { Button, Details, glyph } from "../ui/index.ts";
import type { Memory, Row } from "./turns.ts";
import { Words } from "./words.ts";

export type FlowProps = {
  name: string;
  rows: readonly Row[];
  /** An answer is being written: assistive technology waits for the end instead of reading every piece. */
  busy?: boolean;
  /** Loads what was said before; none: this is all there is. */
  onEarlier?: (() => Promise<void>) | undefined;
  /** Asks the last question again, when its answer broke off. */
  onAgain?: ((text: string) => void) | undefined;
  /** The frame that scrolls. It stays at the end as long as the reader is there; counting `toEnd` up goes there. */
  log: RefObject<HTMLDivElement>;
  toEnd?: number;
  /** What comes after the last word: a question of the agent, "Bernd schreibt". */
  children?: ComponentChildren;
};

export function Flow({ name, rows, busy = false, onEarlier, onAgain, log, toEnd = 0, children }: FlowProps): View {
  const inner = useRef<HTMLDivElement>(null);
  const atEnd = useRef(true);
  /** How far the reader is from the end while earlier messages are put in front. */
  const fromEnd = useRef<number | null>(null);
  const [loading, setLoading] = useState(false), [failed, setFailed] = useState(false);

  useEffect(() => {
    const frame = log.current, content = inner.current;
    if (!frame || !content) return undefined;
    // Also pictures that arrive, opened memories and the keyboard of a phone change the height.
    const watch = new ResizeObserver(() => { if (atEnd.current) frame.scrollTop = frame.scrollHeight; });
    watch.observe(content);
    watch.observe(frame);
    return () => { watch.disconnect(); };
  }, []);
  useLayoutEffect(() => {
    atEnd.current = true;
    if (log.current) log.current.scrollTop = log.current.scrollHeight;
  }, [toEnd]);
  const firstKey = rows[0]?.key;
  useLayoutEffect(() => {
    if (fromEnd.current !== null && log.current) log.current.scrollTop = log.current.scrollHeight - fromEnd.current;
    fromEnd.current = null;
  }, [firstKey]);

  const earlier = async (): Promise<void> => {
    if (loading) return;
    setLoading(true); setFailed(false);
    if (log.current) fromEnd.current = log.current.scrollHeight - log.current.scrollTop;
    try { await onEarlier!(); } catch { fromEnd.current = null; setFailed(true); }
    setLoading(false);
  };
  const lastMine = rows.findLast((r) => r.kind === "mine");

  return h("div", {
    class: "chat-s-log", role: "log", "aria-label": t("simpleChat.log", { name }), "aria-relevant": "additions", "aria-busy": busy, tabIndex: 0, ref: log,
    onScroll: () => { const f = log.current; if (f) atEnd.current = f.scrollTop + f.clientHeight >= f.scrollHeight - 48; },
  }, h("div", { class: "chat-s-flow", ref: inner },
    onEarlier === undefined ? null : h("div", { class: "chat-s-earlier" },
      h(Button, { kind: "quiet", size: "s", busy: loading, onClick: () => { void earlier(); } }, loading ? t("simple.working") : t("simpleChat.earlier")),
      failed ? h("p", { class: "chat-s-note", role: "alert" }, t("simpleChat.earlier.failed")) : null),
    // `dir` on the word for assistive technology too: otherwise that one, and not the message, would decide the direction.
    rows.map((r, i) => (r.kind === "mine" ? h("p", { key: r.key, class: "chat-s-mine", dir: "auto" }, h("span", { class: "sr-only", dir: "auto" }, `${t("simpleChat.you")}: `), r.text)
      : r.kind === "picture" ? h(Picture, { key: r.key, id: r.id, name })
        : h(Answer, { key: r.key, row: r, name, ...(i === rows.length - 1 && onAgain && lastMine ? { onAgain: () => { onAgain(lastMine.text); } } : {}) }))),
    children));
}

/** Codes such as `rate-limited`, never sentences of a server or a provider. */
const CODE = /^[\w.:-]{1,80}$/;

function Answer({ row, name, onAgain }: { row: Extract<Row, { kind: "answer" }>; name: string; onAgain?: () => void }): View | null {
  const { state, text, error } = row;
  const broke = state === "restarted" || state === "broken" || state === "silent";
  const stopped = state === "stopped" ? h("p", { class: "chat-s-note" }, t("simpleChat.answer.stopped")) : null;
  if (text === "" && row.memories.length === 0 && state !== "done" && !broke) return stopped;
  return h(Fragment, null, h("div", { class: "chat-s-answer", "data-state": state },
    h("span", { class: "sr-only" }, `${name}: `),
    text === "" ? null : h(Words, { text }),
    row.memories.length === 0 ? null : h(Memories, { list: row.memories }),
    state === "done" && text === "" ? h("p", { class: "chat-s-note" }, t("simpleChat.answer.wordless", { name })) : null,
    broke ? h("div", { class: "chat-s-broke" },
      h("p", null, glyph("warn", 20, 2), t(`simpleChat.answer.${state}`)),
      onAgain === undefined ? null : h(Button, { size: "s", onClick: onAgain }, t("simpleChat.again")),
      state === "broken" && error !== null && CODE.test(error) ? h(Details, { items: [{ label: t("simpleChat.answer.reason"), value: error }] }) : null) : null),
    stopped);
}

function Memories({ list }: { list: readonly Memory[] }): View {
  const id = useId();
  const [open, setOpen] = useState(false);
  const day = (at: number): string => new Intl.DateTimeFormat(lang.value, { dateStyle: "long" }).format(new Date(at));
  return h("div", { class: "chat-s-memories" },
    h("button", { type: "button", class: "chat-s-chip", "aria-expanded": open, "aria-controls": id, onClick: () => { setOpen(!open); } },
      t(list.length === 1 ? "simpleChat.memories.one" : "simpleChat.memories.many", { n: list.length })),
    h("div", { id, class: "chat-s-cards", hidden: !open }, open ? [
      h("ul", { key: "list" }, list.map((m) => h("li", { key: m.id }, h("span", { dir: "auto" }, m.text),
        m.outdated ? h("small", null, t("simpleChat.memories.outdated")) : m.at === null ? null : h("small", null, t("simpleChat.memories.since", { day: day(m.at) }))))),
      h("a", { key: "all", href: `#${simplePath("memories")}` }, t("simpleChat.memories.all"))] : null));
}

/** A picture the agent made, from the library of the server. */
function Picture({ id, name }: { id: string; name: string }): View | null {
  const { state } = useLoad((signal) => rpc<{ data?: string; mimeType?: string }>("media.output.get", { id, file: 0 }, signal), [id]);
  if (state.status === "loading") return null;
  const src = state.status === "ok" ? imageUrl(state.data) : null;
  if (src === null) return h("p", { class: "chat-s-note" }, t("simpleChat.picture.failed"));
  return h("figure", { class: "chat-s-picture" },
    h("img", { src, alt: t("simpleChat.picture", { name }) }),
    h("a", { class: "s-btn", "data-size": "s", href: src, download: `${t("simpleChat.picture.file")}.${/^data:image\/(\w+)/.exec(src)![1]!}` }, t("simpleChat.picture.save")));
}
