// The box to write in, and the line that says why something was not sent. What the box holds lives in ./drafts.ts.
import { h, type RefObject } from "preact";
import { useId } from "preact/hooks";
import { isApiError } from "../../api/index.ts";
import { t } from "../../i18n.ts";
import type { View } from "../../view.ts";
import { simplePath } from "../nav.ts";
import { glyph } from "../ui/index.ts";
import { draftOf, setDraft } from "./drafts.ts";

/** Longest message the server takes (docs/rpc.md, chat.submit). A longer text is not cut: it stays in the box and the person is told. */
const LONGEST = 64_000;

/** With a finger there is no Shift+Enter, so Enter makes a new line there and only the button sends. */
const byFinger = (): boolean => globalThis.matchMedia?.("(pointer: coarse)").matches ?? false;

export type WriteProps = {
  /** Whose draft this is (./drafts.ts). */
  chat: string;
  name: string;
  box: RefObject<HTMLTextAreaElement>;
  /** A message is on its way: no second one until it has arrived. The box stays open, what is typed meanwhile is kept. */
  busy: boolean;
  /** An answer is being written: the button stops it instead. */
  running?: boolean;
  onSend: (text: string) => void;
  onStop?: () => void;
};

export function Write({ chat, name, box, busy, running = false, onSend, onStop }: WriteProps): View {
  const id = useId();
  const draft = draftOf(chat), text = draft.trimEnd();
  const ready = !busy && !running && text !== "";
  const send = (): void => { if (ready && text.length <= LONGEST) onSend(text); else box.current?.focus(); };
  return h("form", { class: "chat-s-write", onSubmit: (e: Event) => { e.preventDefault(); send(); } },
    text.length > LONGEST ? h("p", { class: "chat-s-problem", role: "alert" }, t("simpleChat.problem.long")) : null,
    h("div", { class: "chat-s-box" },
      h("label", { class: "sr-only", for: id }, t("simpleChat.write.label", { name })),
      h("textarea", {
        id, ref: box, rows: 1, dir: "auto", value: draft, placeholder: t("simpleChat.write.placeholder", { name }), "aria-describedby": `${id}-hint`,
        onInput: (e: Event) => { setDraft(chat, (e.target as HTMLTextAreaElement).value); },
        onKeyDown: (e: KeyboardEvent) => {
          // 229: Safari has ended the composition of a character before it reports the Enter that confirmed it.
          if (e.key !== "Enter" || e.shiftKey || e.isComposing || e.keyCode === 229) return;
          if (byFinger() && !e.ctrlKey && !e.metaKey) return;
          e.preventDefault();
          send();
        },
      }),
      h("p", { class: "sr-only", id: `${id}-hint` }, byFinger() ? t("simpleChat.write.hintFinger") : t("simpleChat.write.hint")),
      running
        ? h("button", { type: "button", class: "chat-s-stop", onClick: onStop }, t("simpleChat.stop"))
        : h("button", { type: "submit", class: "chat-s-send", "aria-label": t("simpleChat.send"), ...(busy ? { "aria-disabled": true } : {}) }, glyph("send", 22, 2.4))));
}

/** Why something was not sent or not stopped, in one sentence. The words of the server never reach the page. */
export function Problem({ error, name, stopping = false }: { error: unknown; name: string; stopping?: boolean }): View {
  const say = (text: string, more?: View): View => h("p", { class: "chat-s-problem", role: "alert" }, text, more ? [" ", more] : null);
  if (stopping) return say(t("simpleChat.problem.stop"));
  if (!isApiError(error)) return say(t("simpleChat.problem.other"));
  const reason = "reason" in error ? error.reason : undefined;
  if (reason === "no-provider") return say(t("simpleChat.problem.mind", { name }), h("a", { href: `#${simplePath("settings")}` }, t("simpleChat.problem.mindLink")));
  if (reason === "turn-running" || reason === "turn-in-progress") return say(t("simpleChat.problem.busy", { name }));
  if (reason === "paused" || ("errorCode" in error && error.errorCode === "E_AGENT_UNKNOWN")) return say(t("simpleChat.problem.away", { name }));
  if (error.kind === "forbidden") return say(t("simpleChat.problem.forbidden", { name }));
  if (error.kind === "unavailable") return say(t("simpleChat.problem.connection"));
  if (error.kind === "http" && error.status === 429) return say(t("simpleChat.problem.often"));
  return say(t("simpleChat.problem.other"));
}
