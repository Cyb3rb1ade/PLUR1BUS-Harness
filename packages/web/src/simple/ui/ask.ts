import { h, type ComponentChildren } from "preact";
import { useEffect, useId, useRef, useState } from "preact/hooks";
import { t } from "../../i18n.ts";
import type { View } from "../../view.ts";
import { Button } from "./button.ts";

export type AskResult = { ok: true } | { ok: false; message: string };

export type AskProps = {
  /** "Wirklich vergessen?" */
  question: string;
  /** What follows from a yes, in one sentence. Say it when it cannot be undone. */
  detail?: ComponentChildren;
  yes: string;
  /** Default: "Abbrechen". */
  no?: string;
  /** The yes cannot be undone: red button, tinted box. */
  danger?: boolean;
  /** Resolve `{ ok: true }` when it is done (the caller then removes the question), `{ ok: false, message }` to stay and show the message. */
  onYes: () => Promise<AskResult>;
  /** The person changed their mind: remove the question. */
  onNo: () => void;
};

/** Asks again before something that matters, in the place where the button was pressed. Mount it while asking.
 *  The safe answer gets the focus, Escape means no, a second click while the action runs does nothing, and when the question is gone the
 *  focus returns to the button that raised it (or to the page heading when that button is gone too). */
export function Ask({ question, detail, yes, no, danger = false, onYes, onNo }: AskProps): View {
  const id = useId();
  const box = useRef<HTMLDivElement>(null);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState("");
  const lock = useRef(false);
  const alive = useRef(true);

  useEffect(() => {
    const opener = document.activeElement instanceof HTMLElement && document.activeElement !== document.body ? document.activeElement : null;
    box.current?.querySelector<HTMLElement>("button")?.focus();
    return () => {
      alive.current = false;
      // Only when the focus went away with the question; a person who has moved on keeps their place.
      requestAnimationFrame(() => {
        if (document.activeElement && document.activeElement !== document.body) return;
        if (opener?.isConnected) opener.focus();
        else document.querySelector<HTMLElement>("main h1")?.focus();
      });
    };
  }, []);

  const run = async (): Promise<void> => {
    if (lock.current) return;
    lock.current = true;
    setBusy(true); setMessage("");
    let r: AskResult;
    try { r = await onYes(); } catch { r = { ok: false, message: t("simple.failed.short") }; }
    lock.current = false;
    if (!alive.current) return;
    setBusy(false);
    if (!r.ok) setMessage(r.message);
  };
  const back = (): void => { if (!lock.current) onNo(); };

  return h("div", {
    ref: box, class: "s-ask", role: "group", "aria-labelledby": `${id}-q`, ...(detail === undefined ? {} : { "aria-describedby": `${id}-d` }), "data-danger": String(danger),
    onKeyDown: (e: KeyboardEvent) => { if (e.key === "Escape") { e.stopPropagation(); back(); } },
  },
    h("p", { class: "s-ask-text" }, h("strong", { id: `${id}-q` }, question), detail === undefined ? null : h("span", { id: `${id}-d` }, " ", detail)),
    h("div", { class: "s-actions" },
      h(Button, { size: "s", busy, onClick: back }, no ?? t("simple.cancel")),
      h(Button, { size: "s", kind: danger ? "danger" : "primary", busy, onClick: () => { void run(); } }, busy ? t("simple.working") : yes)),
    message === "" ? null : h("p", { class: "s-ask-error", role: "alert" }, message));
}
