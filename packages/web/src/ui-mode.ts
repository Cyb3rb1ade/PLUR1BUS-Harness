// The two presentations of the web UI (owner decision D143, 2026-12-24): "simple" is what a person gets first, "expert" is the UI as it was.
// Both share the sign-in, the session, the API client, the theme and the language.
//
// What the choice decides, and what it does not:
//  - where the app starts (`landing`), and the frame of the few pages both worlds show (BORROWED in simple/nav.ts, "not found");
//  - it never changes what an address opens. `/simple/...` is always the simple page, every other address is always the expert page with
//    the expert frame. So old links, bookmarks and links from messages keep working in both modes.
import { computed, signal } from "@preact/signals";
import { LANDING } from "./nav.ts";
import { getPref, setPref } from "./prefs.ts";
import type { Route } from "./router.ts";
import { sessionState } from "./session.ts";
import { BORROWED, SIMPLE_ITEMS, SIMPLE_LANDING } from "./simple/nav.ts";

export type UiMode = "simple" | "expert";

/** Kept per person, not per browser: two people who share a computer keep their own choice. */
export const modeKey = (userId: string): string => `mode.${userId}`;

const changes = signal(0);

function signedInId(): string | null {
  const s = sessionState.value;
  return s.status === "authenticated" ? s.user.id : null;
}

/** The signed-in person's choice; simple until they choose otherwise, and while nobody is signed in. */
export const uiMode = computed<UiMode>(() => {
  void changes.value;
  const id = signedInId();
  return id !== null && getPref(modeKey(id)) === "expert" ? "expert" : "simple";
});

export function setUiMode(mode: UiMode): void {
  const id = signedInId();
  if (id === null) return;
  setPref(modeKey(id), mode);
  changes.value++;
}

/** The first screen of the current mode. */
export const landing = (): string => (uiMode.value === "simple" ? SIMPLE_LANDING : LANDING);

/** Which frame a signed-in route is drawn in. */
export function frameFor(r: Route, mode: UiMode): UiMode {
  if (r.kind === "simple") return "simple";
  if (r.kind === "not-found") return mode;
  if (r.kind === "page" && BORROWED.includes(r.item.id)) return mode;
  return "expert";
}

/** The same subject in expert mode. */
export function expertPathOf(r: Route): string {
  if (r.kind === "simple") return r.item.sameSub && r.sub !== undefined ? `${r.item.expert}/${r.sub}` : r.item.expert;
  if (r.kind === "page") return r.sub === undefined ? r.item.path : `${r.item.path}/${r.sub}`;
  return LANDING;
}

/** The same subject in the simple view; Today when the simple view has nothing about it. */
export function simplePathOf(r: Route): string {
  if (r.kind !== "page") return SIMPLE_LANDING;
  if (BORROWED.includes(r.item.id)) return expertPathOf(r);
  const own = SIMPLE_ITEMS.find((i) => i.expert === r.item.path);
  if (own === undefined) return SIMPLE_LANDING;
  return own.sameSub && r.sub !== undefined ? `${own.path}/${r.sub}` : own.path;
}
