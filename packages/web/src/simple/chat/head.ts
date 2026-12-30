// The top of a conversation: who it is with and what it is about; on the right what can be done with it.
import { h, type ComponentChildren } from "preact";
import { useId, useLayoutEffect, useRef, useState } from "preact/hooks";
import { t } from "../../i18n.ts";
import type { View } from "../../view.ts";
import { Avatar, glyph, LanguageToggle } from "../ui/index.ts";

export type HeadProps = {
  agentId: string;
  name: string;
  /** What the conversation is about, or where it is held. */
  about: string;
  /** The conversation fills the page (narrow window): its name is the heading of the page, and there is a way back. */
  back?: { href: string; label: string };
  /** Nothing of this chat is remembered. */
  quiet?: boolean;
  /** The entries of the menu; none: no menu. */
  menu?: (close: () => void) => ComponentChildren;
};

export function Head({ agentId, name, about, back, quiet = false, menu }: HeadProps): View {
  return h("header", { class: "chat-s-head" },
    back === undefined ? null : h("a", { class: "chat-s-back", href: `#${back.href}`, "aria-label": back.label }, glyph("back", 24, 2.2)),
    h(Avatar, { id: agentId, name }),
    h("div", { class: "chat-s-who" },
      h(back === undefined ? "h2" : "h1", { tabIndex: -1 }, name),
      h("p", { dir: "auto" }, about)),
    quiet ? h("span", { class: "chat-s-quiet" }, glyph("lock", 17, 2), t("simpleChat.quiet")) : null,
    h(LanguageToggle, {}),
    menu === undefined ? null : h(Menu, { entries: menu }));
}

function Menu({ entries }: { entries: (close: () => void) => ComponentChildren }): View {
  const id = useId();
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null), button = useRef<HTMLButtonElement>(null);
  // Back to the button first: whatever an entry opens finds its way back there when it is done.
  const close = (): void => { button.current?.focus(); setOpen(false); };
  useLayoutEffect(() => {
    if (!open) return undefined;
    const away = (e: Event): void => { if (e.target instanceof Node && !root.current?.contains(e.target)) setOpen(false); };
    document.addEventListener("pointerdown", away);
    document.addEventListener("focusin", away);
    return () => { document.removeEventListener("pointerdown", away); document.removeEventListener("focusin", away); };
  }, [open]);
  return h("div", { class: "chat-s-more", ref: root, onKeyDown: (e: KeyboardEvent) => { if (open && e.key === "Escape") { e.stopPropagation(); close(); } } },
    h("button", { type: "button", ref: button, class: "chat-s-round", "aria-label": t("simpleChat.menu"), "aria-expanded": open, "aria-controls": id, onClick: () => { setOpen(!open); } }, glyph("more", 24, 3.4)),
    h("div", { id, class: "chat-s-menu", hidden: !open }, open ? entries(close) : null));
}
