import { h, type ComponentChildren } from "preact";
import type { View } from "../../view.ts";

export type ButtonProps = {
  /** "primary" is the one thing to do here, "plain" the other choice, "danger" cannot be undone, "quiet" is a text button. */
  kind?: "primary" | "plain" | "danger" | "quiet";
  /** Height as on the canvas: s 44, m 50 (default), l 60 px. */
  size?: "s" | "m" | "l";
  /** An address of the app (`/simple/chat`): the button is a link then. */
  href?: string;
  onClick?: () => void;
  /** The action runs: the button keeps the focus and ignores further clicks. */
  busy?: boolean;
  disabled?: boolean;
  /** Replaces the visible text for assistive technology; needed only when the text alone says too little ("Ändern"). It must contain that text. */
  label?: string;
  submit?: boolean;
  children?: ComponentChildren;
};

/** The round button of the simple view. `h(Button, { kind: "primary", onClick: allow }, t("simple.allow"))` */
export function Button({ kind = "plain", size = "m", href, onClick, busy = false, disabled = false, label, submit = false, children }: ButtonProps): View {
  const common = { class: "s-btn", "data-kind": kind, "data-size": size, ...(label === undefined ? {} : { "aria-label": label }) };
  if (href !== undefined) return h("a", { ...common, href: `#${href}`, ...(onClick ? { onClick } : {}) }, children);
  return h("button", {
    ...common, type: submit ? "submit" : "button", ...(disabled ? { disabled: true } : {}), ...(busy ? { "aria-disabled": true } : {}),
    onClick: (e: Event) => { if (busy) { e.preventDefault(); return; } onClick?.(); },
  }, children);
}
