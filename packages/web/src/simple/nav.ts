// The addresses of the simple view (owner decision D143, 2026-12-24). They live under their own prefix, so none of them can ever shadow an
// address of the expert UI: every old link keeps opening what it always opened. This file is part of the start-up bundle (the router needs
// it); the pages themselves are lazy chunks, see ./registry.ts.
import type { Key } from "../i18n.ts";
import { GALLERY_ENABLED } from "../nav.ts";

export type SimplePageId = "today" | "approvals" | "chat" | "agents" | "memories" | "settings" | "more" | "setup";

export type SimpleItem = {
  id: SimplePageId | "gallery";
  path: string;
  /** Name of the page: sidebar, loading frame and document title. A key of the eager `core` catalogue. */
  label: Key;
  /** The page of the expert UI about the same subject: where "Expert mode" leads from here, and back. */
  expert: string;
  /** The rest of the address means the same in both worlds (`/simple/chat/<id>` and `/chat/<id>`), so it is carried along. */
  sameSub?: true;
  /** Drawn without the navigation, and open before sign-in (the first-run setup). */
  bare?: true;
};

const page = (id: SimpleItem["id"], label: Key, expert: string, more: Pick<SimpleItem, "sameSub" | "bare"> = {}): SimpleItem => ({ id, path: `/simple/${id}`, label, expert, ...more });

/** One line per page. */
export const SIMPLE_ITEMS: readonly SimpleItem[] = [
  page("today", "nav.today", "/home"),
  page("approvals", "nav.approvals", "/approvals"),
  page("chat", "nav.chat", "/chat", { sameSub: true }),
  page("agents", "nav.agents", "/agents", { sameSub: true }),
  page("memories", "nav.memoriesShort", "/memories"),
  page("settings", "nav.settings", "/settings"),
  page("more", "app.more", "/home"),
  page("setup", "nav.setup", "/setup", { bare: true }),
];

export const SIMPLE_LANDING = "/simple/today";

/** The building blocks on one page (`#/simple/gallery`), to look at and to test; like the pattern gallery only in gallery builds (../nav.ts). */
const GALLERY: SimpleItem = page("gallery", "nav.gallery", "/gallery");

export function simpleItem(id: string): SimpleItem | undefined {
  return SIMPLE_ITEMS.find((i) => i.id === id) ?? (GALLERY_ENABLED && id === GALLERY.id ? GALLERY : undefined);
}

/** The page of `id`; for code that names a fixed one. */
export function simplePath(id: SimplePageId, ...sub: readonly string[]): string {
  return [`/simple/${id}`, ...sub.map(encodeURIComponent)].join("/");
}

/** Pages of the expert UI that the simple sidebar lists as they are, because there is no simple version of them. In the simple view they
 * keep its frame; their addresses and contents are the same in both. */
export const BORROWED: readonly string[] = ["projects", "library"];
