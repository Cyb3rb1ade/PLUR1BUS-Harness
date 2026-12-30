// What the person has typed and not sent, for every chat, as long as the app is open. It leaves the box only when the server has taken it, so
// it survives a send that fails, a look at another page and a sign-in in between. Nothing of it goes into the storage of the browser (a chat
// that is not to be remembered must not leave traces there); closing the tab asks first.
import { effect, signal } from "@preact/signals";
import type { Entry } from "../../pages/chat/model.ts";
import { registerDirtyGuard } from "../../router.ts";
import { sessionState } from "../../session.ts";

type Draft = {
  text: string;
  /** Under way to the server: what was sent and which messages of the person were in the chat before. */
  sent?: { text: string; known: ReadonlySet<string> };
};

const drafts = signal<ReadonlyMap<string, Draft>>(new Map());

/** Two people who use the same tab one after the other do not see each other's text. */
const keyOf = (chat: string): string => `${sessionState.value.status === "authenticated" ? sessionState.value.user.id : ""}/${chat}`;

function put(chat: string, d: Draft | undefined): void {
  const next = new Map(drafts.peek());
  if (d === undefined || (d.text === "" && d.sent === undefined)) next.delete(keyOf(chat)); else next.set(keyOf(chat), d);
  drafts.value = next;
}

export const draftOf = (chat: string): string => drafts.value.get(keyOf(chat))?.text ?? "";
export function setDraft(chat: string, text: string): void { put(chat, { ...drafts.peek().get(keyOf(chat)), text }); }

const mine = (entries: readonly Entry[]): Entry[] => entries.filter((e) => e.role === "user");

/** The text goes out now. It stays in the box until `taken` or `settle` says that it arrived. */
export function sending(chat: string, text: string, entries: readonly Entry[] = []): void {
  put(chat, { text: draftOf(chat), sent: { text, known: new Set(mine(entries).map((e) => e.id)) } });
}
/** The server has it. What was typed after it stays. */
export function taken(chat: string): void {
  const d = drafts.peek().get(keyOf(chat));
  if (d?.sent !== undefined) put(chat, { text: d.text.startsWith(d.sent.text) ? d.text.slice(d.sent.text.length).trimStart() : d.text });
}
/** The server does not have it, or it is not known. It stays in the box; what was not typed there (a suggestion, a question asked again) comes in. */
export function failed(chat: string): void {
  const d = drafts.peek().get(keyOf(chat));
  if (d?.sent !== undefined && d.text.trim() === "") put(chat, { ...d, text: d.sent.text });
}
/** The answer to a send can be lost on the way although the message arrived. Then it stands in the chat, and must not wait in the box to be sent
 *  a second time. True when that was so. */
export function settle(chat: string, entries: readonly Entry[]): boolean {
  const sent = drafts.peek().get(keyOf(chat))?.sent;
  if (sent === undefined || !mine(entries).some((e) => e.text === sent.text && !sent.known.has(e.id))) return false;
  taken(chat);
  return true;
}
/** The text goes along to another chat: a new one has got its address, or an old one is over. It joins what waits there. */
export function moveDraft(from: string, to: string): void {
  const text = [draftOf(to), draftOf(from)].filter((s) => s.trim() !== "").join("\n\n");
  put(from, undefined);
  put(to, { text });
}

let unguard: (() => void) | null = null;
effect(() => {
  const waiting = [...drafts.value.values()].some((d) => d.text.trim() !== "");
  if (waiting && unguard === null) unguard = registerDirtyGuard((to) => to === "", () => ""); // "": the tab closes; inside the app nothing is lost
  else if (!waiting && unguard !== null) { unguard(); unguard = null; }
});
